use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Once;
use std::time::{SystemTime, UNIX_EPOCH};

use pin_vault_core::error::{CoreError, ExitCode};
use pin_vault_core::memory::{PinBuffer, SecretBytes};
use pin_vault_core::meta::{
    EntryFormat, EntryMetadata, SecretMetadata, ATTR_LOGIN, ATTR_SERVICE, DEFAULT_SECRET_KEY,
};
use pin_vault_core::model::{DecryptedRecord, SecretItem};
use pin_vault_core::outer::OuterLayer;
use pin_vault_core::storage::{
    encrypt_and_store_record, ensure_vault_dir, remove_entry, verify_pin_any,
};
use zeroize::Zeroizing;

static INIT_FAST_KDF: Once = Once::new();
static NEXT_VAULT_ID: AtomicU64 = AtomicU64::new(1);

struct PassThroughOuter;

impl OuterLayer for PassThroughOuter {
    fn wrap(&self, data: &[u8]) -> Result<Vec<u8>, CoreError> {
        Ok(data.to_vec())
    }

    fn unwrap(&self, data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
        Ok(Zeroizing::new(data.to_vec()))
    }

    fn layer_name(&self) -> &'static str {
        "pass-through"
    }
}

struct TempVault {
    dir: PathBuf,
}

impl TempVault {
    fn new(label: &str) -> Self {
        ensure_fast_kdf();
        let id = NEXT_VAULT_ID.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "pv-v3-stor-{label}-{}-{id}-{nanos}",
            std::process::id()
        ));
        ensure_vault_dir(&dir).unwrap();
        Self { dir }
    }

    fn path(&self) -> &Path {
        &self.dir
    }
}

impl Drop for TempVault {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn ensure_fast_kdf() {
    INIT_FAST_KDF.call_once(|| {
        std::env::set_var("PIN_VAULT_TEST_KDF", "fast");
    });
}

fn store_v3_login_entry(dir: &Path, name: &str, pin: &str, password: &[u8]) {
    let pin_buf = PinBuffer::from_string(pin.to_string());
    let record = DecryptedRecord {
        format: EntryFormat::PinVault4,
        secrets: vec![SecretItem {
            key: DEFAULT_SECRET_KEY.to_owned(),
            value: SecretBytes::new(password.to_vec()).unwrap(),
            note: Zeroizing::new(String::new()),
        }],
        receivers: Vec::new(),
        note: Zeroizing::new("login-entry-note".to_string()),
    };

    let mut attributes = BTreeMap::new();
    attributes.insert(ATTR_LOGIN.to_owned(), "alice-account".to_owned());
    attributes.insert(ATTR_SERVICE.to_owned(), "portal.example.invalid".to_owned());

    let meta = EntryMetadata {
        schema: 3,
        format: Some(EntryFormat::PinVault4.as_str().to_owned()),
        receiver_present: Some(false),
        receiver_command: None,
        kind: Some("password".to_owned()),
        description: Some("Portal login".to_owned()),
        tags: vec!["login".to_owned()],
        expects: None,
        receiver_target: None,
        secrets: vec![SecretMetadata {
            key: DEFAULT_SECRET_KEY.to_owned(),
            kind: None,
            description: None,
            tags: Vec::new(),
            expects: None,
            attributes: BTreeMap::new(),
        }],
        attributes,
        receivers: Vec::new(),
    };

    encrypt_and_store_record(dir, name, &pin_buf, &record, &meta, &PassThroughOuter).unwrap();
}

#[test]
fn verify_pin_any_succeeds_for_v3_login_entry_and_rejects_wrong_pin() {
    let vault = TempVault::new("verify-pin-v3-login");
    let entry_name = "portal-login";
    let good_pin = "correct-pin-42";
    let bad_pin = "wrong-pin-99";
    let password = b"v3-login-password-771";

    store_v3_login_entry(vault.path(), entry_name, good_pin, password);

    let names = vec![entry_name.to_owned()];
    let (matched_name, record) = verify_pin_any(
        vault.path(),
        &names,
        &PinBuffer::from_string(good_pin.to_owned()),
        &PassThroughOuter,
    )
    .expect("verify_pin_any must accept valid PIN for a v3 Login entry");
    assert_eq!(matched_name, entry_name);
    assert_eq!(record.secret.as_bytes(), password);
    assert!(record.receivers.is_empty());

    let err = verify_pin_any(
        vault.path(),
        &names,
        &PinBuffer::from_string(bad_pin.to_owned()),
        &PassThroughOuter,
    )
    .expect_err("verify_pin_any must reject wrong PIN for a v3 Login entry");
    assert!(matches!(err, CoreError::AuthFailed(_)));
    assert_eq!(err.exit_code(), ExitCode::AuthFailed);
}

#[test]
fn remove_entry_deletes_v3_login_entry_and_keeps_files_on_wrong_pin() {
    let vault = TempVault::new("remove-v3-login");
    let entry_name = "portal-login";
    let good_pin = "correct-pin-42";
    let bad_pin = "wrong-pin-99";

    store_v3_login_entry(vault.path(), entry_name, good_pin, b"v3-login-password-882");

    let bin_path = vault.path().join(format!("{entry_name}.bin"));
    let meta_path = vault.path().join(format!("{entry_name}.meta"));
    assert!(bin_path.is_file());
    assert!(meta_path.is_file());

    let err = remove_entry(
        vault.path(),
        entry_name,
        &PinBuffer::from_string(bad_pin.to_owned()),
        &PassThroughOuter,
    )
    .expect_err("remove_entry must reject wrong PIN for a v3 Login entry");
    assert!(matches!(err, CoreError::AuthFailed(_)));
    assert!(bin_path.is_file(), ".bin must remain after wrong PIN");
    assert!(meta_path.is_file(), ".meta must remain after wrong PIN");

    remove_entry(
        vault.path(),
        entry_name,
        &PinBuffer::from_string(good_pin.to_owned()),
        &PassThroughOuter,
    )
    .expect("remove_entry must succeed with valid PIN for a v3 Login entry");
    assert!(!bin_path.exists(), ".bin must be deleted after remove_entry");
    assert!(!meta_path.exists(), ".meta must be deleted after remove_entry");
}
