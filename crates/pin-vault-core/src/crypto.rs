use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rand::rngs::OsRng;
use rand::RngCore;
use zeroize::{Zeroize, Zeroizing};

use crate::error::CoreError;
use crate::memory::{
    validate_receivers, DecryptedRecord, DerivedKey, PinBuffer, ReceiverSpec, SecretBytes,
    MAX_RECEIVERS, MAX_SECRET_BYTES,
};
use crate::meta::{validate_entry_name, EntryFormat};

pub const ENVELOPE_MAGIC: &[u8; 4] = b"PVLT";
pub const ENVELOPE_VERSION_V4: u8 = 4;
pub const KDF_ID_ARGON2ID: u8 = 1;
pub const AEAD_ID_XCHACHA20_POLY1305: u8 = 1;

pub const HEADER_LEN: usize = 59;
pub const TAG_LEN: usize = 16;
pub const MIN_ENVELOPE_LEN: usize = HEADER_LEN + TAG_LEN;
pub const MAX_ENVELOPE_LEN: usize = 1_048_576;

pub const PROD_M_COST_KIB: u32 = 65_536;
pub const PROD_T_COST: u32 = 3;
pub const PROD_P_COST: u32 = 1;

#[cfg(feature = "test-seams")]
pub const MIN_M_COST_KIB: u32 = 1_024;
#[cfg(not(feature = "test-seams"))]
pub const MIN_M_COST_KIB: u32 = 65_536;

pub const MAX_M_COST_KIB: u32 = 1_048_576;
pub const MIN_T_COST: u32 = 1;
pub const MAX_T_COST: u32 = 64;
pub const MIN_P_COST: u32 = 1;
pub const MAX_P_COST: u32 = 16;

pub const PAYLOAD_VERSION_1: u8 = 1;
pub const PAYLOAD_VERSION_2: u8 = 2;

/// Argon2id parameters stored in the `pin-vault4` header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KdfParams {
    pub m_cost_kib: u32,
    pub t_cost: u32,
    pub p_cost: u32,
}

impl KdfParams {
    /// Production Argon2id parameters (64 MiB, t=3, p=1).
    pub const fn production() -> Self {
        Self {
            m_cost_kib: PROD_M_COST_KIB,
            t_cost: PROD_T_COST,
            p_cost: PROD_P_COST,
        }
    }

    /// Resolve active Argon2id parameters, honoring `test-seams` env overrides when compiled.
    pub fn active() -> Self {
        #[cfg(feature = "test-seams")]
        {
            let iter_env = std::env::var("PIN_VAULT_TEST_ITER").ok();
            let kdf_env = std::env::var("PIN_VAULT_TEST_KDF").ok();
            Self::from_overrides(iter_env.as_deref(), kdf_env.as_deref())
        }
        #[cfg(not(feature = "test-seams"))]
        {
            Self::production()
        }
    }

    #[cfg(feature = "test-seams")]
    pub(crate) fn from_overrides(test_iter: Option<&str>, test_kdf: Option<&str>) -> Self {
        if let Some(raw_iter) = test_iter {
            if !raw_iter.is_empty() && raw_iter.bytes().all(|b| b.is_ascii_digit()) {
                if let Ok(iter) = raw_iter.parse::<u32>() {
                    if (1000..600_000).contains(&iter) {
                        return Self {
                            m_cost_kib: 1_024,
                            t_cost: 1,
                            p_cost: 1,
                        };
                    }
                }
            }
        }
        if test_kdf == Some("fast") {
            return Self {
                m_cost_kib: 1_024,
                t_cost: 1,
                p_cost: 1,
            };
        }
        Self::production()
    }

    /// Validate parameters against strict pre-KDF bounds.
    pub fn validate(self) -> Result<(), CoreError> {
        if !(MIN_M_COST_KIB..=MAX_M_COST_KIB).contains(&self.m_cost_kib) {
            return Err(CoreError::AuthFailed(
                "invalid Argon2id memory parameter in envelope".into(),
            ));
        }
        if !(MIN_T_COST..=MAX_T_COST).contains(&self.t_cost) {
            return Err(CoreError::AuthFailed(
                "invalid Argon2id time parameter in envelope".into(),
            ));
        }
        if !(MIN_P_COST..=MAX_P_COST).contains(&self.p_cost) {
            return Err(CoreError::AuthFailed(
                "invalid Argon2id parallelism parameter in envelope".into(),
            ));
        }
        Ok(())
    }
}

/// Parsed 59-byte `pin-vault4` header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvelopeHeader {
    pub params: KdfParams,
    pub salt: [u8; 16],
    pub nonce: [u8; 24],
}

/// Validate the 59-byte `pin-vault4` header and envelope size bounds before KDF.
pub fn validate_envelope_header(envelope: &[u8]) -> Result<EnvelopeHeader, CoreError> {
    if envelope.len() < MIN_ENVELOPE_LEN || envelope.len() > MAX_ENVELOPE_LEN {
        return Err(CoreError::AuthFailed("invalid envelope size".into()));
    }
    if &envelope[0..4] != ENVELOPE_MAGIC {
        return Err(CoreError::AuthFailed("invalid envelope magic".into()));
    }
    if envelope[4] != ENVELOPE_VERSION_V4 {
        return Err(CoreError::AuthFailed("unsupported envelope version".into()));
    }
    if envelope[5] != KDF_ID_ARGON2ID {
        return Err(CoreError::AuthFailed("unsupported KDF identifier".into()));
    }

    let m_cost_kib = u32::from_le_bytes(envelope[6..10].try_into().unwrap());
    let t_cost = u32::from_le_bytes(envelope[10..14].try_into().unwrap());
    let p_cost = u32::from_le_bytes(envelope[14..18].try_into().unwrap());
    let params = KdfParams {
        m_cost_kib,
        t_cost,
        p_cost,
    };
    params.validate()?;

    if envelope[34] != AEAD_ID_XCHACHA20_POLY1305 {
        return Err(CoreError::AuthFailed("unsupported AEAD identifier".into()));
    }

    let mut salt = [0u8; 16];
    salt.copy_from_slice(&envelope[18..34]);
    let mut nonce = [0u8; 24];
    nonce.copy_from_slice(&envelope[35..59]);

    Ok(EnvelopeHeader {
        params,
        salt,
        nonce,
    })
}

/// Construct AEAD associated data: `header[0..59] || u16_le(name.len()) || name.as_bytes()`.
pub fn build_aad(header: &[u8], entry_name: &str) -> Result<Vec<u8>, CoreError> {
    if header.len() != HEADER_LEN {
        return Err(CoreError::InvalidInput("invalid header length".into()));
    }
    validate_entry_name(entry_name)?;
    let name_len = u16::try_from(entry_name.len())
        .map_err(|_| CoreError::InvalidInput("entry name exceeds u16 length".into()))?;
    let mut aad = Vec::with_capacity(HEADER_LEN + 2 + entry_name.len());
    aad.extend_from_slice(header);
    aad.extend_from_slice(&name_len.to_le_bytes());
    aad.extend_from_slice(entry_name.as_bytes());
    Ok(aad)
}

/// Derive a 32-byte key with Argon2id v0x13.
pub fn derive_key_v4(
    pin: &PinBuffer,
    salt: &[u8; 16],
    params: KdfParams,
) -> Result<DerivedKey, CoreError> {
    params.validate()?;
    let argon_params = Params::new(params.m_cost_kib, params.t_cost, params.p_cost, Some(32))
        .map_err(|_| CoreError::AuthFailed("invalid Argon2id parameters".into()))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, argon_params);
    let mut out = DerivedKey::zeroed();
    argon2
        .hash_password_into(pin.as_bytes(), salt, out.as_mut_bytes())
        .map_err(|_| CoreError::AuthFailed("Argon2id key derivation failed".into()))?;
    Ok(out)
}

/// Validate a single-line note (no `\n`).
pub fn validate_note(note: &str) -> Result<(), CoreError> {
    if note.contains('\n') {
        return Err(CoreError::InvalidInput(
            "note must be a single line without newlines".into(),
        ));
    }
    Ok(())
}

/// Serialize canonical v2 inner payload inside a `Zeroizing<Vec<u8>>`.
pub fn encode_inner_payload(
    receiver_argv: &[String],
    secret: &SecretBytes,
    note: &str,
) -> Result<Zeroizing<Vec<u8>>, CoreError> {
    validate_note(note)?;
    let argv_count = u16::try_from(receiver_argv.len())
        .map_err(|_| CoreError::InvalidInput("too many receiver arguments".into()))?;
    let secret_len = u32::try_from(secret.len())
        .map_err(|_| CoreError::InvalidInput("secret length overflow".into()))?;
    if secret_len == 0 || secret_len as usize > MAX_SECRET_BYTES {
        return Err(CoreError::InvalidInput(format!(
            "secret length must be 1..={MAX_SECRET_BYTES} bytes"
        )));
    }
    let note_len = u32::try_from(note.len())
        .map_err(|_| CoreError::InvalidInput("note length overflow".into()))?;

    let mut total_size = 1 + 2 + 4 + secret.len() + 4 + note.len();
    for arg in receiver_argv {
        total_size = total_size
            .checked_add(4 + arg.len())
            .ok_or_else(|| CoreError::InvalidInput("payload size overflow".into()))?;
    }

    let mut out = Zeroizing::new(Vec::with_capacity(total_size));
    out.push(PAYLOAD_VERSION_1);
    out.extend_from_slice(&argv_count.to_le_bytes());
    for arg in receiver_argv {
        let len = u32::try_from(arg.len())
            .map_err(|_| CoreError::InvalidInput("receiver argument too long".into()))?;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(arg.as_bytes());
    }
    out.extend_from_slice(&secret_len.to_le_bytes());
    out.extend_from_slice(secret.as_bytes());
    out.extend_from_slice(&note_len.to_le_bytes());
    out.extend_from_slice(note.as_bytes());
    Ok(out)
}

fn push_len_str(out: &mut Vec<u8>, s: &str, label: &str) -> Result<(), CoreError> {
    let len = u32::try_from(s.len())
        .map_err(|_| CoreError::InvalidInput(format!("{label} too long")))?;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(s.as_bytes());
    Ok(())
}

fn push_str_list(out: &mut Vec<u8>, items: &[String], label: &str) -> Result<(), CoreError> {
    let count = u16::try_from(items.len())
        .map_err(|_| CoreError::InvalidInput(format!("too many {label}s")))?;
    out.extend_from_slice(&count.to_le_bytes());
    for item in items {
        push_len_str(out, item, label)?;
    }
    Ok(())
}

/// Serialize canonical v2 inner payload with multiple receivers inside a `Zeroizing<Vec<u8>>`.
pub fn encode_inner_payload_v2(
    receivers: &[ReceiverSpec],
    secret: &SecretBytes,
    note: &str,
) -> Result<Zeroizing<Vec<u8>>, CoreError> {
    validate_receivers(receivers)?;
    validate_note(note)?;
    let recv_count = u16::try_from(receivers.len())
        .map_err(|_| CoreError::InvalidInput("too many receivers".into()))?;
    let secret_len = u32::try_from(secret.len())
        .map_err(|_| CoreError::InvalidInput("secret length overflow".into()))?;
    if secret_len == 0 || secret_len as usize > MAX_SECRET_BYTES {
        return Err(CoreError::InvalidInput(format!(
            "secret length must be 1..={MAX_SECRET_BYTES} bytes"
        )));
    }
    let note_len = u32::try_from(note.len())
        .map_err(|_| CoreError::InvalidInput("note length overflow".into()))?;

    let mut out = Zeroizing::new(Vec::with_capacity(
        1 + 2 + 4 + secret.len() + 4 + note.len(),
    ));
    out.push(PAYLOAD_VERSION_2);
    out.extend_from_slice(&recv_count.to_le_bytes());
    for recv in receivers {
        push_len_str(&mut out, &recv.target, "receiver target")?;
        push_str_list(&mut out, &recv.argv, "receiver argument")?;
        push_str_list(&mut out, &recv.tags, "receiver tag")?;
    }
    out.extend_from_slice(&secret_len.to_le_bytes());
    out.extend_from_slice(secret.as_bytes());
    out.extend_from_slice(&note_len.to_le_bytes());
    out.extend_from_slice(note.as_bytes());
    Ok(out)
}

fn take_slice<'a>(cursor: &mut &'a [u8], len: usize) -> Result<&'a [u8], CoreError> {
    if cursor.len() < len {
        return Err(CoreError::AuthFailed("truncated inner payload".into()));
    }
    let (head, tail) = cursor.split_at(len);
    *cursor = tail;
    Ok(head)
}

fn take_u8(cursor: &mut &[u8]) -> Result<u8, CoreError> {
    Ok(take_slice(cursor, 1)?[0])
}

fn take_u16_le(cursor: &mut &[u8]) -> Result<u16, CoreError> {
    let bytes = take_slice(cursor, 2)?;
    Ok(u16::from_le_bytes(bytes.try_into().unwrap()))
}

fn take_u32_le(cursor: &mut &[u8]) -> Result<u32, CoreError> {
    let bytes = take_slice(cursor, 4)?;
    Ok(u32::from_le_bytes(bytes.try_into().unwrap()))
}

struct ZeroizingArgv(Vec<String>);

impl Drop for ZeroizingArgv {
    fn drop(&mut self) {
        for arg in &mut self.0 {
            arg.zeroize();
        }
    }
}

fn take_str_list(cursor: &mut &[u8], label: &str) -> Result<ZeroizingArgv, CoreError> {
    let count = take_u16_le(cursor)? as usize;
    if count.saturating_mul(4) > cursor.len() {
        return Err(CoreError::AuthFailed(format!("invalid {label} count")));
    }
    let mut items = ZeroizingArgv(Vec::with_capacity(count));
    for _ in 0..count {
        let len = take_u32_le(cursor)? as usize;
        let bytes = take_slice(cursor, len)?;
        let s = std::str::from_utf8(bytes)
            .map_err(|_| CoreError::AuthFailed(format!("{label} is not valid UTF-8")))?;
        items.0.push(s.to_string());
    }
    Ok(items)
}

fn parse_v2_receivers(cursor: &mut &[u8]) -> Result<Vec<ReceiverSpec>, CoreError> {
    let count = take_u16_le(cursor)? as usize;
    if count > MAX_RECEIVERS || count.saturating_mul(8) > cursor.len() {
        return Err(CoreError::AuthFailed("invalid receiver count".into()));
    }
    let mut receivers = Vec::with_capacity(count);
    for _ in 0..count {
        let tlen = take_u32_le(cursor)? as usize;
        let target = std::str::from_utf8(take_slice(cursor, tlen)?)
            .map_err(|_| CoreError::AuthFailed("receiver target is not valid UTF-8".into()))?
            .to_string();
        let mut argv = take_str_list(cursor, "receiver argument")?;
        let mut tags = take_str_list(cursor, "receiver tag")?;
        let spec = ReceiverSpec::new(
            target,
            std::mem::take(&mut argv.0),
            std::mem::take(&mut tags.0),
        )
        .map_err(|_| CoreError::AuthFailed("invalid receiver specification".into()))?;
        receivers.push(spec);
    }
    validate_receivers(&receivers)
        .map_err(|_| CoreError::AuthFailed("invalid receiver list".into()))?;
    Ok(receivers)
}

/// Parse canonical v1 or v2 inner payload with bounds checks before allocations.
pub fn parse_inner_payload(plaintext: &[u8]) -> Result<DecryptedRecord, CoreError> {
    let mut cursor = plaintext;
    let version = take_u8(&mut cursor)?;
    let (mut receiver_argv, receivers) = match version {
        PAYLOAD_VERSION_1 => (take_str_list(&mut cursor, "receiver argument")?, None),
        PAYLOAD_VERSION_2 => (ZeroizingArgv(Vec::new()), Some(parse_v2_receivers(&mut cursor)?)),
        _ => return Err(CoreError::AuthFailed("unsupported inner payload version".into())),
    };

    let secret_len = take_u32_le(&mut cursor)? as usize;
    if secret_len == 0 || secret_len > MAX_SECRET_BYTES {
        return Err(CoreError::AuthFailed(format!(
            "secret length must be 1..={MAX_SECRET_BYTES} bytes"
        )));
    }
    let secret_slice = take_slice(&mut cursor, secret_len)?;
    let mut secret_buf = Zeroizing::new(Vec::with_capacity(secret_len));
    secret_buf.extend_from_slice(secret_slice);
    let secret = SecretBytes::from_zeroizing(secret_buf)
        .map_err(|_| CoreError::AuthFailed("invalid secret payload".into()))?;

    let note_len = take_u32_le(&mut cursor)? as usize;
    let note_slice = take_slice(&mut cursor, note_len)?;
    let note_str = std::str::from_utf8(note_slice)
        .map_err(|_| CoreError::AuthFailed("note is not valid UTF-8".into()))?;
    validate_note(note_str)
        .map_err(|_| CoreError::AuthFailed("note must be a single line without newlines".into()))?;
    let mut note = Zeroizing::new(String::with_capacity(note_len));
    note.push_str(note_str);

    if !cursor.is_empty() {
        return Err(CoreError::AuthFailed(
            "unexpected trailing bytes in inner payload".into(),
        ));
    }

    Ok(match receivers {
        Some(list) => DecryptedRecord::with_receivers(EntryFormat::PinVault4, list, secret, note),
        None => DecryptedRecord::new(
            EntryFormat::PinVault4,
            std::mem::take(&mut receiver_argv.0),
            secret,
            note,
        ),
    })
}

fn encrypt_v4_payload(
    entry_name: &str,
    pin: &PinBuffer,
    payload: &[u8],
    params: KdfParams,
) -> Result<Vec<u8>, CoreError> {
    validate_entry_name(entry_name)?;
    params.validate()?;

    let mut salt = [0u8; 16];
    let mut nonce = [0u8; 24];
    OsRng.fill_bytes(&mut salt);
    OsRng.fill_bytes(&mut nonce);

    let mut header = [0u8; HEADER_LEN];
    header[0..4].copy_from_slice(ENVELOPE_MAGIC);
    header[4] = ENVELOPE_VERSION_V4;
    header[5] = KDF_ID_ARGON2ID;
    header[6..10].copy_from_slice(&params.m_cost_kib.to_le_bytes());
    header[10..14].copy_from_slice(&params.t_cost.to_le_bytes());
    header[14..18].copy_from_slice(&params.p_cost.to_le_bytes());
    header[18..34].copy_from_slice(&salt);
    header[34] = AEAD_ID_XCHACHA20_POLY1305;
    header[35..59].copy_from_slice(&nonce);

    let aad = build_aad(&header, entry_name)?;
    let key = derive_key_v4(pin, &salt, params)?;

    let cipher = XChaCha20Poly1305::new(key.as_bytes().into());
    let ciphertext = cipher
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: payload,
                aad: &aad,
            },
        )
        .map_err(|_| CoreError::Io("XChaCha20-Poly1305 encryption failed".into()))?;

    let total_len = HEADER_LEN + ciphertext.len();
    if total_len > MAX_ENVELOPE_LEN {
        return Err(CoreError::InvalidInput(
            "encrypted envelope exceeds 1 MiB limit".into(),
        ));
    }
    let mut out = Vec::with_capacity(total_len);
    out.extend_from_slice(&header);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

/// Encrypt an entry into a `pin-vault4` inner envelope using explicit KDF parameters.
pub fn encrypt_v4_with_params(
    entry_name: &str,
    pin: &PinBuffer,
    receiver_argv: &[String],
    secret: &SecretBytes,
    note: &str,
    params: KdfParams,
) -> Result<Vec<u8>, CoreError> {
    let payload = encode_inner_payload(receiver_argv, secret, note)?;
    encrypt_v4_payload(entry_name, pin, payload.as_slice(), params)
}

/// Encrypt a multi-receiver entry into a `pin-vault4` v2 envelope using explicit KDF parameters.
pub fn encrypt_v4_receivers_with_params(
    entry_name: &str,
    pin: &PinBuffer,
    receivers: &[ReceiverSpec],
    secret: &SecretBytes,
    note: &str,
    params: KdfParams,
) -> Result<Vec<u8>, CoreError> {
    let payload = encode_inner_payload_v2(receivers, secret, note)?;
    encrypt_v4_payload(entry_name, pin, payload.as_slice(), params)
}

/// Encrypt an entry into a `pin-vault4` inner envelope using active KDF parameters.
pub fn encrypt_v4(
    entry_name: &str,
    pin: &PinBuffer,
    receiver_argv: &[String],
    secret: &SecretBytes,
    note: &str,
) -> Result<Vec<u8>, CoreError> {
    encrypt_v4_with_params(
        entry_name,
        pin,
        receiver_argv,
        secret,
        note,
        KdfParams::active(),
    )
}

/// Encrypt a multi-receiver entry into a `pin-vault4` v2 envelope using active KDF parameters.
pub fn encrypt_v4_receivers(
    entry_name: &str,
    pin: &PinBuffer,
    receivers: &[ReceiverSpec],
    secret: &SecretBytes,
    note: &str,
) -> Result<Vec<u8>, CoreError> {
    encrypt_v4_receivers_with_params(
        entry_name,
        pin,
        receivers,
        secret,
        note,
        KdfParams::active(),
    )
}

/// Decrypt and authenticate a `pin-vault4` inner envelope.
pub fn decrypt_v4(
    envelope: &[u8],
    entry_name: &str,
    pin: &PinBuffer,
) -> Result<DecryptedRecord, CoreError> {
    validate_entry_name(entry_name)?;
    let header = validate_envelope_header(envelope)?;
    let aad = build_aad(&envelope[..HEADER_LEN], entry_name)?;
    let key = derive_key_v4(pin, &header.salt, header.params)?;

    let cipher = XChaCha20Poly1305::new(key.as_bytes().into());
    let plaintext = Zeroizing::new(
        cipher
            .decrypt(
                XNonce::from_slice(&header.nonce),
                Payload {
                    msg: &envelope[HEADER_LEN..],
                    aad: &aad,
                },
            )
            .map_err(|_| CoreError::AuthFailed("wrong PIN or corrupted entry".into()))?,
    );

    parse_inner_payload(&plaintext)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ExitCode;

    fn test_params() -> KdfParams {
        #[cfg(feature = "test-seams")]
        {
            KdfParams {
                m_cost_kib: 1_024,
                t_cost: 1,
                p_cost: 1,
            }
        }
        #[cfg(not(feature = "test-seams"))]
        {
            KdfParams::production()
        }
    }

    #[test]
    fn roundtrip_v4_and_reject_tamper_and_wrong_pin() {
        let pin = PinBuffer::from_string("correct-horse-pin".to_string());
        let wrong = PinBuffer::from_string("wrong-pin-value".to_string());
        let secret = SecretBytes::new(b"line1\nline2\x00binary".to_vec()).unwrap();
        let recv = vec!["/usr/bin/env".to_string(), "cat".to_string()];

        let env = encrypt_v4_with_params(
            "demo",
            &pin,
            &recv,
            &secret,
            "single line note",
            test_params(),
        )
        .unwrap();

        let rec = decrypt_v4(&env, "demo", &pin).unwrap();
        assert_eq!(rec.format, EntryFormat::PinVault4);
        assert_eq!(rec.receiver_argv, recv);
        assert_eq!(rec.secret.as_bytes(), secret.as_bytes());
        assert_eq!(rec.note.as_str(), "single line note");

        // Wrong PIN fails with AuthFailed (77).
        assert_eq!(
            decrypt_v4(&env, "demo", &wrong).unwrap_err().exit_code(),
            ExitCode::AuthFailed
        );

        // Wrong entry name fails AAD check (77).
        assert_eq!(
            decrypt_v4(&env, "other", &pin).unwrap_err().exit_code(),
            ExitCode::AuthFailed
        );

        // Flipped byte in ciphertext/tag fails AEAD.
        let mut tampered = env.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0x01;
        assert_eq!(
            decrypt_v4(&tampered, "demo", &pin)
                .unwrap_err()
                .exit_code(),
            ExitCode::AuthFailed
        );

        // Flipped byte in header m_cost or nonce fails pre-KDF or AAD.
        let mut bad_header = env;
        bad_header[35] ^= 0x80;
        assert_eq!(
            decrypt_v4(&bad_header, "demo", &pin)
                .unwrap_err()
                .exit_code(),
            ExitCode::AuthFailed
        );
    }

    #[test]
    fn pre_kdf_header_validation_rejects_bad_bounds() {
        assert!(validate_envelope_header(&[0u8; 74]).is_err());
        assert!(validate_envelope_header(&vec![0u8; MAX_ENVELOPE_LEN + 1]).is_err());

        let mut hdr = vec![0u8; MIN_ENVELOPE_LEN];
        hdr[0..4].copy_from_slice(ENVELOPE_MAGIC);
        hdr[4] = ENVELOPE_VERSION_V4;
        hdr[5] = KDF_ID_ARGON2ID;
        hdr[6..10].copy_from_slice(&65_536u32.to_le_bytes());
        hdr[10..14].copy_from_slice(&3u32.to_le_bytes());
        hdr[14..18].copy_from_slice(&1u32.to_le_bytes());
        hdr[34] = AEAD_ID_XCHACHA20_POLY1305;
        assert!(validate_envelope_header(&hdr).is_ok());

        // Bad magic
        let mut bad = hdr.clone();
        bad[0] = b'X';
        assert!(validate_envelope_header(&bad).is_err());

        // Bad version
        let mut bad = hdr.clone();
        bad[4] = 3;
        assert!(validate_envelope_header(&bad).is_err());

        // t_cost out of range (65)
        let mut bad = hdr.clone();
        bad[10..14].copy_from_slice(&65u32.to_le_bytes());
        assert!(validate_envelope_header(&bad).is_err());

        // p_cost out of range (0)
        let mut bad = hdr.clone();
        bad[14..18].copy_from_slice(&0u32.to_le_bytes());
        assert!(validate_envelope_header(&bad).is_err());

        // m_cost_kib below minimum (512 KiB is invalid in both prod and test-seams)
        let mut bad = hdr.clone();
        bad[6..10].copy_from_slice(&512u32.to_le_bytes());
        assert!(validate_envelope_header(&bad).is_err());

        // m_cost_kib = 1024 must be rejected when test-seams is off, accepted when on.
        let mut seam_m = hdr;
        seam_m[6..10].copy_from_slice(&1024u32.to_le_bytes());
        #[cfg(not(feature = "test-seams"))]
        assert!(validate_envelope_header(&seam_m).is_err());
        #[cfg(feature = "test-seams")]
        assert!(validate_envelope_header(&seam_m).is_ok());
    }

    #[test]
    fn inner_payload_rejects_trailing_bytes_and_newlines_in_note() {
        let secret = SecretBytes::new(b"abc".to_vec()).unwrap();
        assert_eq!(
            encode_inner_payload(&[], &secret, "line1\nline2")
                .unwrap_err()
                .exit_code(),
            ExitCode::Usage
        );

        let mut raw = encode_inner_payload(&["/bin/true".into()], &secret, "ok").unwrap();
        raw.push(0x99);
        assert_eq!(
            parse_inner_payload(&raw).unwrap_err().exit_code(),
            ExitCode::AuthFailed
        );

        // Forged huge argv_count rejected before allocation.
        let forged = [1u8, 0xff, 0xff, 0, 0, 0, 0];
        assert!(parse_inner_payload(&forged).is_err());
    }

    #[cfg(not(feature = "test-seams"))]
    #[test]
    fn production_build_ignores_test_env_overrides() {
        assert_eq!(KdfParams::active(), KdfParams::production());
    }

    #[cfg(feature = "test-seams")]
    #[test]
    fn test_seams_kdf_env_validation() {
        // Invalid overrides must fall back to production parameters.
        for bad in ["", "abc", "0", "-10", "999", "600000"] {
            assert_eq!(
                KdfParams::from_overrides(Some(bad), None),
                KdfParams::production()
            );
        }

        assert_eq!(
            KdfParams::from_overrides(Some("1000"), None),
            KdfParams {
                m_cost_kib: 1_024,
                t_cost: 1,
                p_cost: 1
            }
        );

        assert_eq!(
            KdfParams::from_overrides(None, Some("fast")),
            KdfParams {
                m_cost_kib: 1_024,
                t_cost: 1,
                p_cost: 1
            }
        );
    }
}
