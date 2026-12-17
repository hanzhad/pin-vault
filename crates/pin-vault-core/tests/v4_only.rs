use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use pin_vault_core::{
    decrypt_entry, encrypt_and_store_entry, verify_pin_any, CoreError, EntryFormat, EntryMetadata,
    MetaStore, OuterLayer, PinBuffer, SecretBytes,
};
use zeroize::Zeroizing;

struct PassThroughOuter;

impl OuterLayer for PassThroughOuter {
    fn wrap(&self, data: &[u8]) -> Result<Vec<u8>, CoreError> {
        Ok(data.to_vec())
    }

    fn unwrap(&self, data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
        Ok(Zeroizing::new(data.to_vec()))
    }

    fn layer_name(&self) -> &'static str {
        "passthrough"
    }
}

fn temp_vault(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "pv-v4-only-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn v4_only_format_parse_rejects_prior_versions() {
    assert_eq!(EntryFormat::parse("pin-vault4"), Some(EntryFormat::PinVault4));
    for ver in [1u8, 2, 3] {
        let label = format!("pin-vault{ver}");
        assert_eq!(EntryFormat::parse(&label), None);
    }
}

#[test]
fn v4_only_decrypt_and_verify_reject_non_v4_blobs_and_accept_v4() {
    let dir = temp_vault("decrypt");
    let outer = PassThroughOuter;
    let pin = PinBuffer::from_string("test-pin-1234".to_string());

    let mut salted_blob = Vec::from(&b"Salted__12345678"[..]);
    salted_blob.extend_from_slice(&[0x42u8; 32]);
    fs::write(dir.join("salted-old.bin"), &salted_blob).unwrap();

    let raw_old = format!("pin-vault{}\n/bin/cat\nc2VjcmV0\n\n0000\n", 3);
    fs::write(dir.join("raw-old.bin"), raw_old.as_bytes()).unwrap();

    assert!(matches!(
        decrypt_entry(&dir, "salted-old", &pin, &outer),
        Err(CoreError::AuthFailed(_))
    ));
    assert!(matches!(
        decrypt_entry(&dir, "raw-old", &pin, &outer),
        Err(CoreError::AuthFailed(_))
    ));
    assert!(matches!(
        verify_pin_any(
            &dir,
            &["salted-old".to_string(), "raw-old".to_string()],
            &pin,
            &outer
        ),
        Err(CoreError::AuthFailed(_))
    ));

    let meta = EntryMetadata::new_v2(false, Some("token".into()), None, vec![], None, None).unwrap();
    let secret = SecretBytes::new(b"v4-only-secret".to_vec()).unwrap();
    encrypt_and_store_entry(&dir, "v4-entry", &pin, &[], &secret, "v4 note", &meta, &outer)
        .unwrap();

    let rec = decrypt_entry(&dir, "v4-entry", &pin, &outer).unwrap();
    assert_eq!(rec.format, EntryFormat::PinVault4);
    assert_eq!(rec.secret.as_bytes(), b"v4-only-secret");
    assert_eq!(rec.note.as_str(), "v4 note");

    let (matched_name, matched_rec) = verify_pin_any(
        &dir,
        &["salted-old".to_string(), "v4-entry".to_string()],
        &pin,
        &outer,
    )
    .unwrap();
    assert_eq!(matched_name, "v4-entry");
    assert_eq!(matched_rec.format, EntryFormat::PinVault4);

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn v4_only_meta_rejects_ini_sidecar_and_list_remains_safe() {
    let ini_bytes = format!("receiver_present=1\nformat=pin-vault{}\n", 3);
    assert!(EntryMetadata::parse_bytes(ini_bytes.as_bytes()).is_none());

    let dir = temp_vault("meta");
    fs::write(dir.join("ini-entry.bin"), b"opaque").unwrap();
    fs::write(dir.join("ini-entry.meta"), ini_bytes.as_bytes()).unwrap();
    fs::write(dir.join("no-meta.bin"), b"opaque").unwrap();

    let entries = MetaStore::list_entries(&dir).unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].name, "ini-entry");
    assert_eq!(entries[0].format, None);
    assert_eq!(entries[0].receiver_present, None);
    assert_eq!(entries[1].name, "no-meta");
    assert_eq!(entries[1].format, None);
    assert_eq!(entries[1].receiver_present, None);

    let _ = fs::remove_dir_all(dir);
}
