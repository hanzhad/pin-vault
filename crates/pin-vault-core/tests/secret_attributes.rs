use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Once;
use std::time::{SystemTime, UNIX_EPOCH};

use pin_vault_core::error::CoreError;
use pin_vault_core::memory::{PinBuffer, SecretBytes};
use pin_vault_core::meta::{
    EntryFormat, EntryMetadata, MetaStore, SecretMetadata, ATTR_LOGIN, ATTR_SERVICE,
    DEFAULT_SECRET_KEY, MAX_ATTRIBUTES, MAX_ATTRIBUTE_VALUE_BYTES,
};
use pin_vault_core::model::{DecryptedRecord, DeleteSecretPolicy, SecretItem};
use pin_vault_core::outer::OuterLayer;
use pin_vault_core::storage::{
    delete_secret, encrypt_and_store_record, ensure_vault_dir, rename_secret, repin_all,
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
            "pv-sec-attr-{label}-{}-{id}-{nanos}",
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

fn attrs(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

fn secret_item(key: &str, value: &[u8]) -> SecretItem {
    SecretItem {
        key: key.to_owned(),
        value: SecretBytes::new(value.to_vec()).unwrap(),
        note: Zeroizing::new(String::new()),
    }
}

fn secret_meta(key: &str, attributes: BTreeMap<String, String>) -> SecretMetadata {
    SecretMetadata {
        key: key.to_owned(),
        kind: Some("password".to_owned()),
        description: None,
        tags: Vec::new(),
        expects: None,
        attributes,
    }
}

fn base_schema3_meta(
    entry_attributes: BTreeMap<String, String>,
    secrets: Vec<SecretMetadata>,
) -> EntryMetadata {
    EntryMetadata {
        schema: 3,
        format: Some(EntryFormat::PinVault4.as_str().to_owned()),
        receiver_present: Some(false),
        receiver_command: None,
        kind: Some("login".to_owned()),
        description: Some("Account group".to_owned()),
        tags: vec!["accounts".to_owned()],
        expects: None,
        receiver_target: None,
        secrets,
        attributes: entry_attributes,
        receivers: Vec::new(),
    }
}

#[test]
fn secret_metadata_attributes_round_trip_and_skip_when_empty() {
    let empty_secret = secret_meta("empty", BTreeMap::new());
    let empty_json: serde_json::Value = serde_json::to_value(&empty_secret).unwrap();
    assert!(
        empty_json.get("attributes").is_none(),
        "empty SecretMetadata.attributes must be omitted from JSON"
    );

    let populated_attrs = attrs(&[
        (ATTR_SERVICE, "portal.example.invalid"),
        (ATTR_LOGIN, "alice"),
        ("env", "prod"),
    ]);
    let populated_secret = secret_meta("primary", populated_attrs.clone());
    let populated_json = serde_json::to_vec(&populated_secret).unwrap();
    let decoded: SecretMetadata = serde_json::from_slice(&populated_json).unwrap();
    assert_eq!(decoded.attributes, populated_attrs);

    let meta = base_schema3_meta(BTreeMap::new(), vec![empty_secret, populated_secret]);
    let bytes = meta.to_json_bytes().unwrap();
    let parsed = EntryMetadata::parse_bytes(&bytes).unwrap();
    assert_eq!(parsed.schema, 3);
    assert_eq!(parsed.secrets.len(), 2);
    assert!(parsed.secrets[0].attributes.is_empty());
    assert_eq!(parsed.secrets[1].attributes, populated_attrs);
}

#[test]
fn parse_bytes_accepts_schema3_with_and_without_secret_attributes() {
    let raw = br#"{
        "schema": 3,
        "format": "pin-vault4",
        "receiver_present": false,
        "kind": "login",
        "description": "Mixed secrets",
        "tags": [],
        "expects": null,
        "receiver_target": null,
        "secrets": [
            {
                "key": "with_attrs",
                "kind": "password",
                "description": null,
                "tags": [],
                "expects": null,
                "attributes": {
                    "service": "alpha.example.invalid",
                    "login": "alice"
                }
            },
            {
                "key": "without_attrs",
                "kind": "password",
                "description": null,
                "tags": [],
                "expects": null
            }
        ]
    }"#;

    let parsed = EntryMetadata::parse_bytes(raw).unwrap();
    assert_eq!(parsed.secrets.len(), 2);
    assert_eq!(
        parsed.secrets[0].attributes,
        attrs(&[
            (ATTR_SERVICE, "alpha.example.invalid"),
            (ATTR_LOGIN, "alice")
        ])
    );
    assert!(parsed.secrets[1].attributes.is_empty());
}

#[test]
fn parse_bytes_schema2_synthesizes_default_secret_attributes_from_entry() {
    let with_attrs = br#"{
        "schema": 2,
        "format": "pin-vault4",
        "receiver_present": false,
        "kind": "password",
        "description": "Legacy login",
        "tags": ["legacy"],
        "expects": null,
        "receiver_target": null,
        "attributes": {
            "service": "legacy.example.invalid",
            "login": "legacy-user",
            "region": "eu"
        }
    }"#;

    let parsed = EntryMetadata::parse_bytes(with_attrs).unwrap();
    assert_eq!(parsed.secrets.len(), 1);
    assert_eq!(parsed.secrets[0].key, DEFAULT_SECRET_KEY);
    assert_eq!(parsed.secrets[0].attributes, parsed.attributes);

    let without_attrs = br#"{
        "schema": 2,
        "format": "pin-vault4",
        "receiver_present": false,
        "kind": "token",
        "description": "Legacy token",
        "tags": [],
        "expects": null,
        "receiver_target": null
    }"#;

    let parsed_empty = EntryMetadata::parse_bytes(without_attrs).unwrap();
    assert_eq!(parsed_empty.secrets.len(), 1);
    assert_eq!(parsed_empty.secrets[0].key, DEFAULT_SECRET_KEY);
    assert!(parsed_empty.secrets[0].attributes.is_empty());
}

#[test]
fn parse_bytes_rejects_oversized_secret_attributes() {
    let max_attrs: BTreeMap<String, String> = (0..MAX_ATTRIBUTES)
        .map(|i| (format!("k{i}"), format!("v{i}")))
        .collect();
    let ok_json = serde_json::json!({
        "schema": 3,
        "format": "pin-vault4",
        "receiver_present": false,
        "kind": "login",
        "description": null,
        "tags": [],
        "expects": null,
        "receiver_target": null,
        "secrets": [{
            "key": "primary",
            "kind": "password",
            "description": null,
            "tags": [],
            "expects": null,
            "attributes": max_attrs
        }]
    });
    assert!(EntryMetadata::parse_bytes(&serde_json::to_vec(&ok_json).unwrap()).is_some());

    let mut too_many = max_attrs;
    too_many.insert("overflow".to_owned(), "val".to_owned());
    let bad_json = serde_json::json!({
        "schema": 3,
        "format": "pin-vault4",
        "receiver_present": false,
        "kind": "login",
        "description": null,
        "tags": [],
        "expects": null,
        "receiver_target": null,
        "secrets": [{
            "key": "primary",
            "kind": "password",
            "description": null,
            "tags": [],
            "expects": null,
            "attributes": too_many
        }]
    });
    assert!(EntryMetadata::parse_bytes(&serde_json::to_vec(&bad_json).unwrap()).is_none());
}

#[test]
fn parse_bytes_rejects_invalid_secret_attribute_keys_and_values() {
    let invalid_keys = ["Login", "bad/key", "", "bad key"];
    for key in invalid_keys {
        let mut bad_attrs = serde_json::Map::new();
        bad_attrs.insert(key.to_owned(), serde_json::Value::String("valid-value".to_owned()));
        let json = serde_json::json!({
            "schema": 3,
            "format": "pin-vault4",
            "receiver_present": false,
            "kind": "login",
            "description": null,
            "tags": [],
            "expects": null,
            "receiver_target": null,
            "secrets": [{
                "key": "primary",
                "attributes": bad_attrs
            }]
        });
        assert!(
            EntryMetadata::parse_bytes(&serde_json::to_vec(&json).unwrap()).is_none(),
            "must reject invalid secret attribute key: {key:?}"
        );
    }

    let oversized = "v".repeat(MAX_ATTRIBUTE_VALUE_BYTES + 1);
    let invalid_values = ["", "line1\nline2", "bad\0nul", oversized.as_str()];
    for value in invalid_values {
        let json = serde_json::json!({
            "schema": 3,
            "format": "pin-vault4",
            "receiver_present": false,
            "kind": "login",
            "description": null,
            "tags": [],
            "expects": null,
            "receiver_target": null,
            "secrets": [{
                "key": "primary",
                "attributes": { "service": value }
            }]
        });
        assert!(
            EntryMetadata::parse_bytes(&serde_json::to_vec(&json).unwrap()).is_none(),
            "must reject invalid secret attribute value"
        );
    }
}

#[test]
fn encrypt_and_store_record_persists_per_secret_attributes() {
    let vault = TempVault::new("store-round-trip");
    let pin = PinBuffer::from_string("pin-123456".to_owned());

    let primary_attrs = attrs(&[
        (ATTR_SERVICE, "mail.example.invalid"),
        (ATTR_LOGIN, "alice@example.test"),
    ]);
    let backup_attrs = attrs(&[
        (ATTR_SERVICE, "backup.example.invalid"),
        (ATTR_LOGIN, "alice-backup"),
        ("tier", "secondary"),
    ]);

    let record = DecryptedRecord {
        format: EntryFormat::PinVault4,
        secrets: vec![
            secret_item("primary", b"secret-primary"),
            secret_item("backup", b"secret-backup"),
        ],
        receivers: Vec::new(),
        note: Zeroizing::new(String::new()),
    };
    let meta = base_schema3_meta(
        BTreeMap::new(),
        vec![
            secret_meta("primary", primary_attrs.clone()),
            secret_meta("backup", backup_attrs.clone()),
        ],
    );

    encrypt_and_store_record(
        vault.path(),
        "account-group",
        &pin,
        &record,
        &meta,
        &PassThroughOuter,
    )
    .unwrap();

    let stored = MetaStore::read_entry_meta(vault.path(), "account-group").unwrap();
    assert_eq!(stored.schema, 3);
    assert_eq!(stored.secrets.len(), 2);
    assert_eq!(stored.secrets[0].key, "primary");
    assert_eq!(stored.secrets[0].attributes, primary_attrs);
    assert_eq!(stored.secrets[1].key, "backup");
    assert_eq!(stored.secrets[1].attributes, backup_attrs);
}

#[test]
fn encrypt_and_store_record_rejects_invalid_attributes_without_writing() {
    let vault = TempVault::new("store-invalid");
    let pin = PinBuffer::from_string("pin-123456".to_owned());
    let record = DecryptedRecord {
        format: EntryFormat::PinVault4,
        secrets: vec![secret_item(DEFAULT_SECRET_KEY, b"secret-value")],
        receivers: Vec::new(),
        note: Zeroizing::new(String::new()),
    };

    let bad_entry_meta = base_schema3_meta(
        attrs(&[("BadKey", "value")]),
        vec![secret_meta(DEFAULT_SECRET_KEY, BTreeMap::new())],
    );
    assert!(encrypt_and_store_record(
        vault.path(),
        "bad-entry-key",
        &pin,
        &record,
        &bad_entry_meta,
        &PassThroughOuter,
    )
    .is_err());
    assert!(!vault.path().join("bad-entry-key.bin").exists());
    assert!(!vault.path().join("bad-entry-key.meta").exists());

    let bad_entry_val_meta = base_schema3_meta(
        attrs(&[(ATTR_SERVICE, "line1\nline2")]),
        vec![secret_meta(DEFAULT_SECRET_KEY, BTreeMap::new())],
    );
    assert!(encrypt_and_store_record(
        vault.path(),
        "bad-entry-val",
        &pin,
        &record,
        &bad_entry_val_meta,
        &PassThroughOuter,
    )
    .is_err());
    assert!(!vault.path().join("bad-entry-val.bin").exists());
    assert!(!vault.path().join("bad-entry-val.meta").exists());

    let bad_secret_key_meta = base_schema3_meta(
        BTreeMap::new(),
        vec![secret_meta(DEFAULT_SECRET_KEY, attrs(&[("bad/key", "ok")]))],
    );
    assert!(encrypt_and_store_record(
        vault.path(),
        "bad-secret-key",
        &pin,
        &record,
        &bad_secret_key_meta,
        &PassThroughOuter,
    )
    .is_err());
    assert!(!vault.path().join("bad-secret-key.bin").exists());
    assert!(!vault.path().join("bad-secret-key.meta").exists());

    let bad_secret_val_meta = base_schema3_meta(
        BTreeMap::new(),
        vec![secret_meta(DEFAULT_SECRET_KEY, attrs(&[(ATTR_LOGIN, "")]))],
    );
    assert!(encrypt_and_store_record(
        vault.path(),
        "bad-secret-val",
        &pin,
        &record,
        &bad_secret_val_meta,
        &PassThroughOuter,
    )
    .is_err());
    assert!(!vault.path().join("bad-secret-val.bin").exists());
    assert!(!vault.path().join("bad-secret-val.meta").exists());

    let too_many: BTreeMap<String, String> = (0..=MAX_ATTRIBUTES)
        .map(|i| (format!("k{i}"), format!("v{i}")))
        .collect();
    let too_many_meta = base_schema3_meta(
        BTreeMap::new(),
        vec![secret_meta(DEFAULT_SECRET_KEY, too_many)],
    );
    assert!(encrypt_and_store_record(
        vault.path(),
        "too-many-secret-attrs",
        &pin,
        &record,
        &too_many_meta,
        &PassThroughOuter,
    )
    .is_err());
    assert!(!vault.path().join("too-many-secret-attrs.bin").exists());
    assert!(!vault.path().join("too-many-secret-attrs.meta").exists());
}

#[test]
fn secret_attributes_preserved_across_rename_delete_and_repin() {
    let vault = TempVault::new("preserve-ops");
    let pin1 = PinBuffer::from_string("pin-alpha-1".to_owned());
    let pin2 = PinBuffer::from_string("pin-beta-2".to_owned());

    let alpha_attrs = attrs(&[
        (ATTR_SERVICE, "alpha.example.invalid"),
        (ATTR_LOGIN, "alice"),
    ]);
    let beta_attrs = attrs(&[
        (ATTR_SERVICE, "beta.example.invalid"),
        (ATTR_LOGIN, "bob"),
    ]);
    let gamma_attrs = attrs(&[
        (ATTR_SERVICE, "gamma.example.invalid"),
        (ATTR_LOGIN, "carol"),
    ]);

    let mut record = DecryptedRecord {
        format: EntryFormat::PinVault4,
        secrets: vec![
            secret_item("alpha", b"alpha-secret"),
            secret_item("beta", b"beta-secret"),
            secret_item("gamma", b"gamma-secret"),
        ],
        receivers: Vec::new(),
        note: Zeroizing::new(String::new()),
    };
    let mut meta = base_schema3_meta(
        BTreeMap::new(),
        vec![
            secret_meta("alpha", alpha_attrs.clone()),
            secret_meta("beta", beta_attrs),
            secret_meta("gamma", gamma_attrs.clone()),
        ],
    );

    encrypt_and_store_record(
        vault.path(),
        "group",
        &pin1,
        &record,
        &meta,
        &PassThroughOuter,
    )
    .unwrap();

    rename_secret(&mut record, &mut meta, "alpha", "alpha-renamed").unwrap();
    assert_eq!(meta.secrets[0].key, "alpha-renamed");
    assert_eq!(meta.secrets[0].attributes, alpha_attrs);

    delete_secret(&mut record, &mut meta, "beta", DeleteSecretPolicy::Reject).unwrap();
    assert_eq!(meta.secrets.len(), 2);
    assert_eq!(meta.secrets[0].attributes, alpha_attrs);
    assert_eq!(meta.secrets[1].attributes, gamma_attrs);

    encrypt_and_store_record(
        vault.path(),
        "group",
        &pin1,
        &record,
        &meta,
        &PassThroughOuter,
    )
    .unwrap();

    let count = repin_all(vault.path(), &pin1, &pin2, &PassThroughOuter).unwrap();
    assert_eq!(count, 1);

    let after = MetaStore::read_entry_meta(vault.path(), "group").unwrap();
    assert_eq!(after.schema, 3);
    assert_eq!(after.secrets.len(), 2);
    assert_eq!(after.secrets[0].key, "alpha-renamed");
    assert_eq!(after.secrets[0].attributes, alpha_attrs);
    assert_eq!(after.secrets[1].key, "gamma");
    assert_eq!(after.secrets[1].attributes, gamma_attrs);
}
