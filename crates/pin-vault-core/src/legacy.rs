use aes::Aes256;
use base64::engine::general_purpose::STANDARD as B64_STANDARD;
use base64::Engine;
use cbc::cipher::block_padding::Pkcs7;
use cbc::cipher::{BlockDecryptMut, BlockEncryptMut, KeyIvInit};
use pbkdf2::pbkdf2_hmac;
use rand::rngs::OsRng;
use rand::RngCore;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::crypto::validate_note;
use crate::error::CoreError;
use crate::memory::{
    constant_time_eq, decode_base64_zeroizing, DecryptedRecord, PinBuffer, SecretBytes,
};
use crate::meta::EntryFormat;

pub const OPENSSL_SALTED_MAGIC: &[u8; 8] = b"Salted__";
pub const PROD_PBKDF2_ITER: u32 = 600_000;

type Aes256CbcDec = cbc::Decryptor<Aes256>;
type Aes256CbcEnc = cbc::Encryptor<Aes256>;

/// Return active PBKDF2 iteration count, honoring `PIN_VAULT_TEST_ITER` under `test-seams`.
pub fn active_legacy_iterations() -> u32 {
    #[cfg(feature = "test-seams")]
    {
        let raw = std::env::var("PIN_VAULT_TEST_ITER").ok();
        legacy_iterations_from_override(raw.as_deref())
    }
    #[cfg(not(feature = "test-seams"))]
    {
        PROD_PBKDF2_ITER
    }
}

#[cfg(feature = "test-seams")]
pub(crate) fn legacy_iterations_from_override(raw_opt: Option<&str>) -> u32 {
    if let Some(raw) = raw_opt {
        if !raw.is_empty() && raw.bytes().all(|b| b.is_ascii_digit()) {
            if let Ok(iter) = raw.parse::<u32>() {
                if (1000..600_000).contains(&iter) {
                    return iter;
                }
            }
        }
    }
    PROD_PBKDF2_ITER
}

/// Encrypt bytes in OpenSSL `Salted__` + AES-256-CBC + PBKDF2-HMAC-SHA256 format.
pub fn encrypt_openssl_aes256_cbc_pbkdf2(
    plaintext: &[u8],
    password: &[u8],
    iterations: u32,
) -> Result<Vec<u8>, CoreError> {
    let mut salt = [0u8; 8];
    OsRng.fill_bytes(&mut salt);

    let mut key_iv = Zeroizing::new([0u8; 48]);
    pbkdf2_hmac::<Sha256>(password, &salt, iterations, key_iv.as_mut());

    let enc = Aes256CbcEnc::new_from_slices(&key_iv[0..32], &key_iv[32..48])
        .map_err(|_| CoreError::Io("invalid AES-256-CBC key/IV".into()))?;
    let padded_len = plaintext.len() + (16 - (plaintext.len() % 16));
    let mut out = Vec::with_capacity(16 + padded_len);
    out.extend_from_slice(OPENSSL_SALTED_MAGIC);
    out.extend_from_slice(&salt);
    out.resize(16 + padded_len, 0);
    out[16..16 + plaintext.len()].copy_from_slice(plaintext);

    let ct_slice = enc
        .encrypt_padded_mut::<Pkcs7>(&mut out[16..], plaintext.len())
        .map_err(|_| CoreError::Io("AES-256-CBC encryption failed".into()))?;
    let total_ct_len = ct_slice.len();
    out.truncate(16 + total_ct_len);
    Ok(out)
}

/// Decrypt an OpenSSL `Salted__` + AES-256-CBC + PBKDF2-HMAC-SHA256 blob.
pub fn decrypt_openssl_aes256_cbc_pbkdf2(
    blob: &[u8],
    password: &[u8],
    iterations: u32,
) -> Result<Zeroizing<Vec<u8>>, CoreError> {
    if blob.len() < 32 {
        return Err(CoreError::AuthFailed("legacy blob too short".into()));
    }
    if &blob[0..8] != OPENSSL_SALTED_MAGIC {
        return Err(CoreError::AuthFailed("missing OpenSSL Salted__ header".into()));
    }
    let salt = &blob[8..16];
    let ciphertext = &blob[16..];
    if ciphertext.is_empty() || ciphertext.len() % 16 != 0 {
        return Err(CoreError::AuthFailed(
            "invalid AES-256-CBC ciphertext length".into(),
        ));
    }

    let mut key_iv = Zeroizing::new([0u8; 48]);
    pbkdf2_hmac::<Sha256>(password, salt, iterations, key_iv.as_mut());

    let dec = Aes256CbcDec::new_from_slices(&key_iv[0..32], &key_iv[32..48])
        .map_err(|_| CoreError::AuthFailed("invalid AES-256-CBC key/IV".into()))?;
    let mut buf = Zeroizing::new(ciphertext.to_vec());
    let plain_len = dec
        .decrypt_padded_mut::<Pkcs7>(&mut buf)
        .map_err(|_| CoreError::AuthFailed("wrong PIN or corrupted legacy entry".into()))?
        .len();
    buf.truncate(plain_len);
    Ok(buf)
}

fn sha256_lines_hex(lines: &[&[u8]]) -> [u8; 64] {
    let mut hasher = Sha256::new();
    for line in lines {
        hasher.update(line);
        hasher.update(b"\n");
    }
    let digest = hasher.finalize();
    let mut hex = [0u8; 64];
    const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";
    for (i, &b) in digest.iter().enumerate() {
        hex[i * 2] = HEX_DIGITS[(b >> 4) as usize];
        hex[i * 2 + 1] = HEX_DIGITS[(b & 0x0f) as usize];
    }
    hex
}

/// Split plaintext lines preserving empty interior lines and rejecting extra trailing lines.
fn split_record_lines(plaintext: &[u8]) -> Result<Vec<&[u8]>, CoreError> {
    let trimmed = plaintext.strip_suffix(b"\n").unwrap_or(plaintext);
    Ok(trimmed.split(|&b| b == b'\n').collect())
}

/// Parse and verify a decrypted `pin-vault1`, `pin-vault2`, or `pin-vault3` record.
pub fn parse_legacy_record(plaintext: &[u8]) -> Result<DecryptedRecord, CoreError> {
    let lines = split_record_lines(plaintext)?;
    if lines.len() < 4 {
        return Err(CoreError::AuthFailed("truncated legacy record".into()));
    }

    let magic = std::str::from_utf8(lines[0])
        .map_err(|_| CoreError::AuthFailed("invalid legacy format header".into()))?;
    let format = match magic {
        "pin-vault1" => EntryFormat::PinVault1,
        "pin-vault2" => EntryFormat::PinVault2,
        "pin-vault3" => EntryFormat::PinVault3,
        _ => return Err(CoreError::AuthFailed("unknown legacy record format".into())),
    };

    let receiver_str = std::str::from_utf8(lines[1])
        .map_err(|_| CoreError::AuthFailed("legacy receiver is not valid UTF-8".into()))?;
    let receiver_argv: Vec<String> = receiver_str
        .split_ascii_whitespace()
        .map(str::to_string)
        .collect();

    match format {
        EntryFormat::PinVault1 | EntryFormat::PinVault2 => {
            if lines.len() != 4 {
                return Err(CoreError::AuthFailed("unexpected line count in legacy record".into()));
            }
            let expected_hex = sha256_lines_hex(&[lines[0], lines[1], lines[2]]);
            if !constant_time_eq(lines[3], &expected_hex) {
                return Err(CoreError::AuthFailed("legacy SHA-256 checksum mismatch".into()));
            }
            let secret = match format {
                EntryFormat::PinVault1 => {
                    let mut raw = Zeroizing::new(Vec::with_capacity(lines[2].len()));
                    raw.extend_from_slice(lines[2]);
                    SecretBytes::from_zeroizing(raw)?
                }
                EntryFormat::PinVault2 => {
                    let decoded = decode_base64_zeroizing(lines[2])?;
                    SecretBytes::from_zeroizing(decoded)?
                }
                _ => unreachable!(),
            };
            Ok(DecryptedRecord::new(
                format,
                receiver_argv,
                secret,
                Zeroizing::new(String::new()),
            ))
        }
        EntryFormat::PinVault3 => {
            if lines.len() != 5 {
                return Err(CoreError::AuthFailed("unexpected line count in pin-vault3 record".into()));
            }
            let expected_hex = sha256_lines_hex(&[lines[0], lines[1], lines[2], lines[3]]);
            if !constant_time_eq(lines[4], &expected_hex) {
                return Err(CoreError::AuthFailed("legacy SHA-256 checksum mismatch".into()));
            }
            let decoded_secret = decode_base64_zeroizing(lines[2])?;
            let secret = SecretBytes::from_zeroizing(decoded_secret)?;
            let note = if lines[3].is_empty() {
                Zeroizing::new(String::new())
            } else {
                let decoded_note = decode_base64_zeroizing(lines[3])?;
                let note_str = std::str::from_utf8(&decoded_note).map_err(|_| {
                    CoreError::AuthFailed("legacy note is not valid UTF-8".into())
                })?;
                validate_note(note_str)?;
                let mut out = Zeroizing::new(String::with_capacity(note_str.len()));
                out.push_str(note_str);
                out
            };
            Ok(DecryptedRecord::new(format, receiver_argv, secret, note))
        }
        EntryFormat::PinVault4 => unreachable!(),
    }
}

/// Decrypt and verify a legacy `pin-vault1`/`2`/`3` blob under `pin`.
pub fn decrypt_legacy(blob: &[u8], pin: &PinBuffer) -> Result<DecryptedRecord, CoreError> {
    let iter = active_legacy_iterations();
    let plaintext = decrypt_openssl_aes256_cbc_pbkdf2(blob, pin.as_bytes(), iter)?;
    parse_legacy_record(&plaintext)
}

/// Encode a `pin-vault3` record blob for testing or compatibility checks.
pub fn encode_legacy_v3(
    pin: &PinBuffer,
    receiver: &str,
    secret: &[u8],
    note: &str,
    iterations: u32,
) -> Result<Vec<u8>, CoreError> {
    let enc_val = B64_STANDARD.encode(secret);
    let enc_note = if note.is_empty() {
        String::new()
    } else {
        B64_STANDARD.encode(note.as_bytes())
    };
    let hex = sha256_lines_hex(&[
        b"pin-vault3",
        receiver.as_bytes(),
        enc_val.as_bytes(),
        enc_note.as_bytes(),
    ]);
    let hex_str = std::str::from_utf8(&hex).unwrap();
    let record = Zeroizing::new(format!(
        "pin-vault3\n{receiver}\n{enc_val}\n{enc_note}\n{hex_str}\n"
    ));
    encrypt_openssl_aes256_cbc_pbkdf2(record.as_bytes(), pin.as_bytes(), iterations)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ExitCode;

    fn test_iter() -> u32 {
        #[cfg(feature = "test-seams")]
        {
            1000
        }
        #[cfg(not(feature = "test-seams"))]
        {
            PROD_PBKDF2_ITER
        }
    }

    #[test]
    fn parse_v1_v2_v3_records_and_reject_tamper() {
        // v1
        let d1 = sha256_lines_hex(&[b"pin-vault1", b"/bin/cat -u", b"raw-token-1"]);
        let d1s = std::str::from_utf8(&d1).unwrap();
        let rec1 = format!("pin-vault1\n/bin/cat -u\nraw-token-1\n{d1s}\n");
        let parsed1 = parse_legacy_record(rec1.as_bytes()).unwrap();
        assert_eq!(parsed1.format, EntryFormat::PinVault1);
        assert_eq!(parsed1.receiver_argv, vec!["/bin/cat", "-u"]);
        assert_eq!(parsed1.secret.as_bytes(), b"raw-token-1");
        assert_eq!(parsed1.note.as_str(), "");

        // v2
        let val_b64 = B64_STANDARD.encode(b"multi\nline\nsecret");
        let d2 = sha256_lines_hex(&[b"pin-vault2", b"", val_b64.as_bytes()]);
        let d2s = std::str::from_utf8(&d2).unwrap();
        let rec2 = format!("pin-vault2\n\n{val_b64}\n{d2s}\n");
        let parsed2 = parse_legacy_record(rec2.as_bytes()).unwrap();
        assert_eq!(parsed2.format, EntryFormat::PinVault2);
        assert!(parsed2.receiver_argv.is_empty());
        assert_eq!(parsed2.secret.as_bytes(), b"multi\nline\nsecret");

        // v3 without note (empty line 4 included in digest)
        let d3_empty = sha256_lines_hex(&[b"pin-vault3", b"docker login", val_b64.as_bytes(), b""]);
        let d3_empty_s = std::str::from_utf8(&d3_empty).unwrap();
        let rec3_empty = format!("pin-vault3\ndocker login\n{val_b64}\n\n{d3_empty_s}\n");
        let parsed3_empty = parse_legacy_record(rec3_empty.as_bytes()).unwrap();
        assert_eq!(parsed3_empty.format, EntryFormat::PinVault3);
        assert_eq!(parsed3_empty.receiver_argv, vec!["docker", "login"]);
        assert_eq!(parsed3_empty.note.as_str(), "");

        // v3 with note
        let note_b64 = B64_STANDARD.encode(b"rotate quarterly");
        let d3_note = sha256_lines_hex(&[
            b"pin-vault3",
            b"/usr/bin/env cat",
            val_b64.as_bytes(),
            note_b64.as_bytes(),
        ]);
        let d3_note_s = std::str::from_utf8(&d3_note).unwrap();
        let rec3_note = format!(
            "pin-vault3\n/usr/bin/env cat\n{val_b64}\n{note_b64}\n{d3_note_s}\n"
        );
        let parsed3_note = parse_legacy_record(rec3_note.as_bytes()).unwrap();
        assert_eq!(parsed3_note.note.as_str(), "rotate quarterly");

        // Extra trailing empty line must be rejected.
        let extra = format!("{rec3_note}\n");
        assert_eq!(
            parse_legacy_record(extra.as_bytes())
                .unwrap_err()
                .exit_code(),
            ExitCode::AuthFailed
        );

        // Digest mismatch must be rejected.
        let bad_digest = rec3_note.replace(d3_note_s, &"0".repeat(64));
        assert_eq!(
            parse_legacy_record(bad_digest.as_bytes())
                .unwrap_err()
                .exit_code(),
            ExitCode::AuthFailed
        );
    }

    #[test]
    fn openssl_salted_cbc_roundtrip() {
        let pin = PinBuffer::from_string("legacy-pin-123".to_string());
        let iter = test_iter();
        let blob = encode_legacy_v3(&pin, "/bin/cat", b"secret-v3\nline2", "my note", iter).unwrap();
        assert_eq!(&blob[0..8], OPENSSL_SALTED_MAGIC);

        let plain = decrypt_openssl_aes256_cbc_pbkdf2(&blob, pin.as_bytes(), iter).unwrap();
        let rec = parse_legacy_record(&plain).unwrap();
        assert_eq!(rec.secret.as_bytes(), b"secret-v3\nline2");
        assert_eq!(rec.note.as_str(), "my note");
        assert_eq!(rec.receiver_argv, vec!["/bin/cat"]);

        // Wrong PIN fails
        assert!(decrypt_openssl_aes256_cbc_pbkdf2(&blob, b"bad-pin", iter).is_err());
    }

    #[test]
    fn rejects_newline_in_pin_vault3_note() {
        let val_b64 = B64_STANDARD.encode(b"token-val");
        let note_b64 = B64_STANDARD.encode(b"line1\nline2");
        let d = sha256_lines_hex(&[
            b"pin-vault3",
            b"/bin/cat",
            val_b64.as_bytes(),
            note_b64.as_bytes(),
        ]);
        let d_str = std::str::from_utf8(&d).unwrap();
        let rec = format!("pin-vault3\n/bin/cat\n{val_b64}\n{note_b64}\n{d_str}\n");
        let err = parse_legacy_record(rec.as_bytes()).unwrap_err();
        assert_eq!(err.exit_code(), ExitCode::Usage);
    }

    #[cfg(feature = "test-seams")]
    #[test]
    fn test_seams_legacy_iterations_bounds() {
        for bad in ["", "abc", "0", "-5", "999", "600000", "900000"] {
            assert_eq!(legacy_iterations_from_override(Some(bad)), PROD_PBKDF2_ITER);
        }
        assert_eq!(legacy_iterations_from_override(None), PROD_PBKDF2_ITER);
        assert_eq!(legacy_iterations_from_override(Some("1000")), 1000);
        assert_eq!(legacy_iterations_from_override(Some("599999")), 599_999);
    }
}
