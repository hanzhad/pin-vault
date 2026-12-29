use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Once;
use std::time::{SystemTime, UNIX_EPOCH};

use pin_vault_core::crypto::{
    decrypt_v4_record, encode_inner_payload_v3, encrypt_v4_record_with_params,
    parse_inner_payload_v3, KdfParams, PAYLOAD_VERSION_1, PAYLOAD_VERSION_2, PAYLOAD_VERSION_3,
};
use pin_vault_core::error::{CoreError, ExitCode};
use pin_vault_core::memory::{PinBuffer, SecretBytes};
use pin_vault_core::meta::{
    DeliveryPayloadMode, EntryFormat, EntryMetadata, MetaStore, ReceiverMetadata, SecretBinding,
    SecretMetadata, ATTR_LOGIN, ATTR_SERVICE, DEFAULT_SECRET_KEY,
};
use pin_vault_core::model::{DecryptedRecord, DeleteSecretPolicy, ReceiverSpec, SecretItem};
use pin_vault_core::outer::OuterLayer;
use pin_vault_core::storage::{
    decrypt_entry_record, delete_secret, encrypt_and_store_record, rename_secret, repin_all,
};
use zeroize::Zeroizing;

static INIT_FAST_KDF: Once = Once::new();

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

fn ensure_fast_kdf() {
    INIT_FAST_KDF.call_once(|| {
        std::env::set_var("PIN_VAULT_TEST_KDF", "fast");
    });
}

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

fn temp_vault(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "pv-s2b-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn push_len_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    let len = u32::try_from(bytes.len()).unwrap();
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(bytes);
}

fn push_str_list(out: &mut Vec<u8>, items: &[&str]) {
    let count = u16::try_from(items.len()).unwrap();
    out.extend_from_slice(&count.to_le_bytes());
    for item in items {
        push_len_bytes(out, item.as_bytes());
    }
}

fn build_raw_v3_payload(binding_mode: u8, payload_mode: u8) -> Vec<u8> {
    let mut buf = Vec::new();
    buf.push(PAYLOAD_VERSION_3);
    // secrets: 1 item
    buf.extend_from_slice(&1u16.to_le_bytes());
    push_len_bytes(&mut buf, b"primary");
    push_len_bytes(&mut buf, b"val-one");
    push_len_bytes(&mut buf, b"sec-note");
    // receivers: 1 item
    buf.extend_from_slice(&1u16.to_le_bytes());
    push_len_bytes(&mut buf, b"host-eu");
    push_str_list(&mut buf, &["/bin/cat"]);
    push_str_list(&mut buf, &["eu"]);
    buf.push(binding_mode);
    if binding_mode == 1 {
        push_str_list(&mut buf, &["primary"]);
    }
    buf.push(payload_mode);
    // entry note
    push_len_bytes(&mut buf, b"entry-note");
    buf
}

fn sample_multi_record() -> DecryptedRecord {
    DecryptedRecord {
        format: EntryFormat::PinVault4,
        secrets: vec![
            SecretItem {
                key: "primary".into(),
                value: SecretBytes::new(b"secret-alpha-value-991".to_vec()).unwrap(),
                note: Zeroizing::new("primary-secret-note-hidden".into()),
            },
            SecretItem {
                key: "backup".into(),
                value: SecretBytes::new(b"secret-beta-value-882".to_vec()).unwrap(),
                note: Zeroizing::new("backup-secret-note-hidden".into()),
            },
        ],
        receivers: vec![
            ReceiverSpec {
                target: "host-all".into(),
                argv: vec!["/bin/cat".into()],
                tags: vec!["all".into()],
                binding: SecretBinding::All,
                payload_mode: DeliveryPayloadMode::JsonBundleV1,
            },
            ReceiverSpec {
                target: "host-primary".into(),
                argv: vec!["/bin/cat".into()],
                tags: vec!["eu".into()],
                binding: SecretBinding::Keys(vec!["primary".into()]),
                payload_mode: DeliveryPayloadMode::Raw,
            },
            ReceiverSpec {
                target: "host-both".into(),
                argv: vec!["/bin/cat".into()],
                tags: vec!["us".into()],
                binding: SecretBinding::Keys(vec!["primary".into(), "backup".into()]),
                payload_mode: DeliveryPayloadMode::Auto,
            },
        ],
        note: Zeroizing::new("entry-top-note-hidden".into()),
    }
}

fn sample_schema3_meta() -> EntryMetadata {
    let mut attributes = BTreeMap::new();
    attributes.insert(ATTR_LOGIN.into(), "svc-deploy-account".into());
    attributes.insert(ATTR_SERVICE.into(), "ci.example.invalid".into());
    EntryMetadata {
        schema: 3,
        format: Some(EntryFormat::PinVault4.as_str().into()),
        receiver_present: Some(true),
        receiver_command: Some("/bin/cat".into()),
        kind: Some("token".into()),
        description: Some("Composite runner tokens".into()),
        tags: vec!["ci".into()],
        expects: Some("json or raw".into()),
        receiver_target: Some("host-all".into()),
        secrets: vec![
            SecretMetadata {
                key: "primary".into(),
                kind: Some("token".into()),
                description: Some("Primary token".into()),
                tags: vec!["prod".into()],
                expects: Some("raw".into()),
                attributes: BTreeMap::new(),
            },
            SecretMetadata {
                key: "backup".into(),
                kind: Some("api-key".into()),
                description: Some("Backup key".into()),
                tags: vec!["dr".into()],
                expects: Some("raw".into()),
                attributes: BTreeMap::new(),
            },
        ],
        attributes,
        receivers: vec![
            ReceiverMetadata {
                target: "host-all".into(),
                command: "/bin/cat".into(),
                tags: vec!["all".into()],
                binding: SecretBinding::All,
                payload_mode: DeliveryPayloadMode::JsonBundleV1,
            },
            ReceiverMetadata {
                target: "host-primary".into(),
                command: "/bin/cat".into(),
                tags: vec!["eu".into()],
                binding: SecretBinding::Keys(vec!["primary".into()]),
                payload_mode: DeliveryPayloadMode::Raw,
            },
            ReceiverMetadata {
                target: "host-both".into(),
                command: "/bin/cat".into(),
                tags: vec!["us".into()],
                binding: SecretBinding::Keys(vec!["primary".into(), "backup".into()]),
                payload_mode: DeliveryPayloadMode::Auto,
            },
        ],
    }
}

#[test]
fn payload_v3_roundtrip_all_bindings_and_payload_modes() {
    assert_eq!(PAYLOAD_VERSION_3, 3u8);
    let record = sample_multi_record();

    let encoded = encode_inner_payload_v3(&record).unwrap();
    assert_eq!(encoded[0], PAYLOAD_VERSION_3);

    let decoded = parse_inner_payload_v3(&encoded).unwrap();
    assert_eq!(decoded.format, EntryFormat::PinVault4);
    assert_eq!(decoded.note.as_str(), "entry-top-note-hidden");
    assert_eq!(decoded.secrets.len(), 2);
    assert_eq!(decoded.secrets[0].key, "primary");
    assert_eq!(decoded.secrets[0].value.as_bytes(), b"secret-alpha-value-991");
    assert_eq!(decoded.secrets[0].note.as_str(), "primary-secret-note-hidden");
    assert_eq!(decoded.secrets[1].key, "backup");
    assert_eq!(decoded.secrets[1].value.as_bytes(), b"secret-beta-value-882");
    assert_eq!(decoded.secrets[1].note.as_str(), "backup-secret-note-hidden");
    assert_eq!(decoded.receivers, record.receivers);

    let pin = PinBuffer::from_string("test-pin-v3-roundtrip".into());
    let env = encrypt_v4_record_with_params("composite", &pin, &record, test_params()).unwrap();
    let dec = decrypt_v4_record(&env, "composite", &pin).unwrap();
    assert_eq!(dec.secrets.len(), 2);
    assert_eq!(dec.receivers, record.receivers);

    let mut tampered = env;
    let last = tampered.len() - 1;
    tampered[last] ^= 0x01;
    let err = decrypt_v4_record(&tampered, "composite", &pin).unwrap_err();
    assert!(matches!(err, CoreError::AuthFailed(_)));
    assert_eq!(err.exit_code(), ExitCode::AuthFailed);
}

#[test]
fn payload_v3_rejects_unknown_tags_and_trailing_bytes_with_auth_failed() {
    let valid_all = build_raw_v3_payload(0, 2);
    let parsed_all = parse_inner_payload_v3(&valid_all).unwrap();
    assert_eq!(parsed_all.receivers[0].binding, SecretBinding::All);
    assert_eq!(
        parsed_all.receivers[0].payload_mode,
        DeliveryPayloadMode::JsonBundleV1
    );

    let valid_keys = build_raw_v3_payload(1, 1);
    let parsed_keys = parse_inner_payload_v3(&valid_keys).unwrap();
    assert_eq!(
        parsed_keys.receivers[0].binding,
        SecretBinding::Keys(vec!["primary".into()])
    );
    assert_eq!(
        parsed_keys.receivers[0].payload_mode,
        DeliveryPayloadMode::Raw
    );

    let bad_binding = build_raw_v3_payload(2, 0);
    let err = parse_inner_payload_v3(&bad_binding).unwrap_err();
    assert!(matches!(err, CoreError::AuthFailed(_)));
    assert_eq!(err.exit_code(), ExitCode::AuthFailed);

    let bad_payload_mode = build_raw_v3_payload(0, 3);
    let err = parse_inner_payload_v3(&bad_payload_mode).unwrap_err();
    assert!(matches!(err, CoreError::AuthFailed(_)));
    assert_eq!(err.exit_code(), ExitCode::AuthFailed);

    let mut trailing = valid_all;
    trailing.push(0xAA);
    let err = parse_inner_payload_v3(&trailing).unwrap_err();
    assert!(matches!(err, CoreError::AuthFailed(_)));
    assert_eq!(err.exit_code(), ExitCode::AuthFailed);
}

#[test]
fn legacy_v1_and_v2_payloads_decode_to_default_key_binding_and_auto_mode() {
    let mut v1 = Vec::new();
    v1.push(PAYLOAD_VERSION_1);
    push_str_list(&mut v1, &["/bin/cat"]);
    push_len_bytes(&mut v1, b"legacy-v1-secret");
    push_len_bytes(&mut v1, b"legacy-v1-note");

    let rec_v1 = parse_inner_payload_v3(&v1).unwrap();
    assert_eq!(rec_v1.secrets.len(), 1);
    assert_eq!(rec_v1.secrets[0].key, DEFAULT_SECRET_KEY);
    assert_eq!(rec_v1.secrets[0].value.as_bytes(), b"legacy-v1-secret");
    assert_eq!(rec_v1.receivers.len(), 1);
    assert_eq!(
        rec_v1.receivers[0].binding,
        SecretBinding::Keys(vec![DEFAULT_SECRET_KEY.into()])
    );
    assert_ne!(rec_v1.receivers[0].binding, SecretBinding::All);
    assert_eq!(rec_v1.receivers[0].payload_mode, DeliveryPayloadMode::Auto);

    let mut v2 = Vec::new();
    v2.push(PAYLOAD_VERSION_2);
    v2.extend_from_slice(&2u16.to_le_bytes());
    push_len_bytes(&mut v2, b"host-eu");
    push_str_list(&mut v2, &["/bin/cat"]);
    push_str_list(&mut v2, &["eu"]);
    push_len_bytes(&mut v2, b"host-us");
    push_str_list(&mut v2, &["/bin/cat"]);
    push_str_list(&mut v2, &["us"]);
    push_len_bytes(&mut v2, b"legacy-v2-secret");
    push_len_bytes(&mut v2, b"legacy-v2-note");

    let rec_v2 = parse_inner_payload_v3(&v2).unwrap();
    assert_eq!(rec_v2.secrets.len(), 1);
    assert_eq!(rec_v2.secrets[0].key, DEFAULT_SECRET_KEY);
    assert_eq!(rec_v2.receivers.len(), 2);
    for recv in &rec_v2.receivers {
        assert_eq!(
            recv.binding,
            SecretBinding::Keys(vec![DEFAULT_SECRET_KEY.into()])
        );
        assert_ne!(recv.binding, SecretBinding::All);
        assert_eq!(recv.payload_mode, DeliveryPayloadMode::Auto);
    }
}

#[test]
fn all_binding_with_raw_payload_mode_is_rejected() {
    ensure_fast_kdf();
    let record = DecryptedRecord {
        format: EntryFormat::PinVault4,
        secrets: vec![SecretItem {
            key: "primary".into(),
            value: SecretBytes::new(b"val".to_vec()).unwrap(),
            note: Zeroizing::new(String::new()),
        }],
        receivers: vec![ReceiverSpec {
            target: "host-bad".into(),
            argv: vec!["/bin/cat".into()],
            tags: vec![],
            binding: SecretBinding::All,
            payload_mode: DeliveryPayloadMode::Raw,
        }],
        note: Zeroizing::new(String::new()),
    };

    let err = encode_inner_payload_v3(&record).unwrap_err();
    assert!(matches!(err, CoreError::InvalidInput(_)));
    assert_eq!(err.exit_code(), ExitCode::Usage);

    let dir = temp_vault("reject-all-raw");
    let pin = PinBuffer::from_string("test-pin-invalid".into());
    let meta = sample_schema3_meta();
    let outer = PassThroughOuter;
    let err =
        encrypt_and_store_record(&dir, "bad-entry", &pin, &record, &meta, &outer).unwrap_err();
    assert!(matches!(err, CoreError::InvalidInput(_)));
    assert_eq!(err.exit_code(), ExitCode::Usage);
    assert!(!dir.join("bad-entry.bin").exists());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn encrypt_and_store_record_writes_v3_and_schema3_without_leaking_secrets() {
    ensure_fast_kdf();
    let dir = temp_vault("store-v3");
    let pin_text = "test-pin-never-leak-774";
    let pin = PinBuffer::from_string(pin_text.into());
    let record = sample_multi_record();
    let meta = sample_schema3_meta();
    let outer = PassThroughOuter;

    encrypt_and_store_record(&dir, "ci-runners", &pin, &record, &meta, &outer).unwrap();

    let raw_meta = fs::read_to_string(dir.join("ci-runners.meta")).unwrap();
    for forbidden in [
        "secret-alpha-value-991",
        "secret-beta-value-882",
        "primary-secret-note-hidden",
        "backup-secret-note-hidden",
        "entry-top-note-hidden",
        pin_text,
    ] {
        assert!(!raw_meta.contains(forbidden), "leaked {forbidden} in .meta");
    }

    let parsed = EntryMetadata::parse_bytes(raw_meta.as_bytes()).unwrap();
    assert_eq!(parsed.schema, 3);
    assert_eq!(parsed.secrets.len(), 2);
    assert_eq!(parsed.receivers.len(), 3);
    assert_eq!(
        parsed.attributes.get(ATTR_LOGIN).map(String::as_str),
        Some("svc-deploy-account")
    );
    assert_eq!(
        parsed.attributes.get(ATTR_SERVICE).map(String::as_str),
        Some("ci.example.invalid")
    );

    let decrypted = decrypt_entry_record(&dir, "ci-runners", &pin, &outer).unwrap();
    assert_eq!(decrypted.secrets.len(), 2);
    assert_eq!(
        decrypted.secret_by_key("primary").unwrap().value.as_bytes(),
        b"secret-alpha-value-991"
    );
    assert_eq!(
        decrypted.secret_by_key("backup").unwrap().value.as_bytes(),
        b"secret-beta-value-882"
    );
    assert_eq!(decrypted.receivers, record.receivers);

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn rename_secret_updates_bindings_and_metadata_atomically() {
    let mut record = sample_multi_record();
    let mut meta = sample_schema3_meta();

    rename_secret(&mut record, &mut meta, "primary", "token").unwrap();

    assert!(record.secret_by_key("primary").is_none());
    assert!(record.secret_by_key("token").is_some());
    assert_eq!(record.receivers[0].binding, SecretBinding::All);
    assert_eq!(
        record.receivers[1].binding,
        SecretBinding::Keys(vec!["token".into()])
    );
    assert_eq!(
        record.receivers[2].binding,
        SecretBinding::Keys(vec!["token".into(), "backup".into()])
    );

    assert_eq!(meta.secrets[0].key, "token");
    assert_eq!(meta.secrets[1].key, "backup");
    assert_eq!(meta.receivers[0].binding, SecretBinding::All);
    assert_eq!(
        meta.receivers[1].binding,
        SecretBinding::Keys(vec!["token".into()])
    );
    assert_eq!(
        meta.receivers[2].binding,
        SecretBinding::Keys(vec!["token".into(), "backup".into()])
    );

    // Renaming to an existing key fails without mutating state.
    let err = rename_secret(&mut record, &mut meta, "token", "backup").unwrap_err();
    assert_eq!(err.exit_code(), ExitCode::Usage);
    assert!(record.secret_by_key("token").is_some());
}

#[test]
fn delete_secret_policy_enforces_last_secret_guard_and_integrity_modes() {
    // Last secret cannot be deleted under any policy.
    for policy in [
        DeleteSecretPolicy::Reject,
        DeleteSecretPolicy::UnlinkOnly,
        DeleteSecretPolicy::CascadeRemoveReceivers,
    ] {
        let mut single_rec = DecryptedRecord {
            format: EntryFormat::PinVault4,
            secrets: vec![SecretItem {
                key: "only".into(),
                value: SecretBytes::new(b"v".to_vec()).unwrap(),
                note: Zeroizing::new(String::new()),
            }],
            receivers: vec![],
            note: Zeroizing::new(String::new()),
        };
        let mut single_meta = EntryMetadata {
            schema: 3,
            format: Some(EntryFormat::PinVault4.as_str().into()),
            receiver_present: Some(false),
            receiver_command: None,
            kind: None,
            description: None,
            tags: vec![],
            expects: None,
            receiver_target: None,
            secrets: vec![SecretMetadata {
                key: "only".into(),
                kind: None,
                description: None,
                tags: vec![],
                expects: None,
                attributes: BTreeMap::new(),
            }],
            attributes: BTreeMap::new(),
            receivers: vec![],
        };
        let err = delete_secret(&mut single_rec, &mut single_meta, "only", policy).unwrap_err();
        assert!(matches!(err, CoreError::InvalidInput(_)));
        assert_eq!(err.exit_code(), ExitCode::Usage);
    }

    // Reject returns ReferentialIntegrity with affected receivers.
    let mut reject_rec = sample_multi_record();
    let mut reject_meta = sample_schema3_meta();
    let err = delete_secret(
        &mut reject_rec,
        &mut reject_meta,
        "primary",
        DeleteSecretPolicy::Reject,
    )
    .unwrap_err();
    match err {
        CoreError::ReferentialIntegrity {
            secret_key,
            affected_receivers,
        } => {
            assert_eq!(secret_key, "primary");
            assert_eq!(affected_receivers, vec!["host-primary", "host-both"]);
        }
        other => panic!("expected ReferentialIntegrity, got {other:?}"),
    }
    assert_eq!(reject_rec.secrets.len(), 2);

    // UnlinkOnly rejects receivers bound solely to the deleted secret without mutating state.
    let mut unlink_err_rec = sample_multi_record();
    let mut unlink_err_meta = sample_schema3_meta();
    let err = delete_secret(
        &mut unlink_err_rec,
        &mut unlink_err_meta,
        "primary",
        DeleteSecretPolicy::UnlinkOnly,
    )
    .unwrap_err();
    match err {
        CoreError::ReferentialIntegrity {
            secret_key,
            affected_receivers,
        } => {
            assert_eq!(secret_key, "primary");
            assert_eq!(affected_receivers, vec!["host-primary"]);
        }
        other => panic!("expected ReferentialIntegrity, got {other:?}"),
    }
    assert_eq!(unlink_err_rec.secrets.len(), 2);
    assert_eq!(unlink_err_rec.receivers.len(), 3);
    assert_eq!(unlink_err_meta.secrets.len(), 2);
    assert_eq!(unlink_err_meta.receivers.len(), 3);

    // UnlinkOnly succeeds when receivers keep non-empty bindings (All and multi-key).
    let mut unlink_rec = sample_multi_record();
    let mut unlink_meta = sample_schema3_meta();
    unlink_rec.receivers.retain(|r| r.target != "host-primary");
    unlink_meta.receivers.retain(|r| r.target != "host-primary");
    delete_secret(
        &mut unlink_rec,
        &mut unlink_meta,
        "primary",
        DeleteSecretPolicy::UnlinkOnly,
    )
    .unwrap();
    assert_eq!(unlink_rec.secrets.len(), 1);
    assert_eq!(unlink_rec.secrets[0].key, "backup");
    assert_eq!(unlink_meta.secrets.len(), 1);
    assert_eq!(unlink_meta.secrets[0].key, "backup");
    assert_eq!(unlink_rec.receivers[0].binding, SecretBinding::All);
    assert_eq!(
        unlink_rec.receivers[1].binding,
        SecretBinding::Keys(vec!["backup".into()])
    );
    assert_eq!(unlink_meta.receivers[0].binding, SecretBinding::All);
    assert_eq!(
        unlink_meta.receivers[1].binding,
        SecretBinding::Keys(vec!["backup".into()])
    );
    assert!(encode_inner_payload_v3(&unlink_rec).is_ok());
    let unlink_meta_json = unlink_meta.to_json_bytes().unwrap();
    assert!(EntryMetadata::parse_bytes(&unlink_meta_json).is_some());

    // CascadeRemoveReceivers removes the secret and receivers referencing it.
    let mut cascade_rec = sample_multi_record();
    let mut cascade_meta = sample_schema3_meta();
    delete_secret(
        &mut cascade_rec,
        &mut cascade_meta,
        "primary",
        DeleteSecretPolicy::CascadeRemoveReceivers,
    )
    .unwrap();
    assert_eq!(cascade_rec.secrets.len(), 1);
    assert_eq!(cascade_rec.secrets[0].key, "backup");
    assert_eq!(cascade_meta.secrets.len(), 1);
    assert_eq!(cascade_rec.receivers.len(), 1);
    assert_eq!(cascade_rec.receivers[0].target, "host-all");
    assert_eq!(cascade_meta.receivers.len(), 1);
    assert_eq!(cascade_meta.receivers[0].target, "host-all");
}

#[test]
fn repin_all_preserves_schema3_meta_and_recovers_missing_or_corrupt_meta() {
    ensure_fast_kdf();
    let dir = temp_vault("repin-v3");
    let old_pin = PinBuffer::from_string("old-pin-repin-111".into());
    let new_pin = PinBuffer::from_string("new-pin-repin-222".into());
    let outer = PassThroughOuter;

    let record = sample_multi_record();
    let meta = sample_schema3_meta();

    for name in ["alpha", "beta", "gamma"] {
        encrypt_and_store_record(&dir, name, &old_pin, &record, &meta, &outer).unwrap();
    }

    // Delete beta.meta and corrupt gamma.meta before repin.
    fs::remove_file(dir.join("beta.meta")).unwrap();
    fs::write(dir.join("gamma.meta"), b"{not-valid-json").unwrap();

    let count = repin_all(&dir, &old_pin, &new_pin, &outer).unwrap();
    assert_eq!(count, 3);

    // alpha preserves attributes and SecretMetadata from existing .meta.
    let alpha_meta = MetaStore::read_entry_meta(&dir, "alpha").unwrap();
    assert_eq!(alpha_meta.schema, 3);
    assert_eq!(
        alpha_meta.attributes.get(ATTR_LOGIN).map(String::as_str),
        Some("svc-deploy-account")
    );
    assert_eq!(
        alpha_meta.attributes.get(ATTR_SERVICE).map(String::as_str),
        Some("ci.example.invalid")
    );
    assert_eq!(alpha_meta.secrets.len(), 2);
    assert_eq!(alpha_meta.secrets[0].key, "primary");
    assert_eq!(alpha_meta.secrets[0].kind.as_deref(), Some("token"));
    assert_eq!(
        alpha_meta.secrets[0].description.as_deref(),
        Some("Primary token")
    );
    assert_eq!(alpha_meta.secrets[0].tags, vec!["prod"]);
    assert_eq!(alpha_meta.secrets[0].expects.as_deref(), Some("raw"));
    assert_eq!(alpha_meta.receivers.len(), 3);
    assert_eq!(alpha_meta.receivers[0].binding, SecretBinding::All);
    assert_eq!(
        alpha_meta.receivers[0].payload_mode,
        DeliveryPayloadMode::JsonBundleV1
    );

    // beta and gamma recover secret keys and receivers from decrypted .bin.
    for recovered in ["beta", "gamma"] {
        let rec_meta = MetaStore::read_entry_meta(&dir, recovered).unwrap();
        assert_eq!(rec_meta.schema, 3);
        let keys: Vec<&str> = rec_meta.secrets.iter().map(|s| s.key.as_str()).collect();
        assert_eq!(keys, vec!["primary", "backup"]);
        assert_eq!(rec_meta.receivers.len(), 3);
        assert_eq!(rec_meta.receivers[0].binding, SecretBinding::All);
        assert_eq!(
            rec_meta.receivers[0].payload_mode,
            DeliveryPayloadMode::JsonBundleV1
        );
        assert_eq!(
            rec_meta.receivers[1].binding,
            SecretBinding::Keys(vec!["primary".into()])
        );
        assert_eq!(rec_meta.receivers[1].payload_mode, DeliveryPayloadMode::Raw);
    }

    for name in ["alpha", "beta", "gamma"] {
        assert!(decrypt_entry_record(&dir, name, &new_pin, &outer).is_ok());
        assert_eq!(
            decrypt_entry_record(&dir, name, &old_pin, &outer)
                .unwrap_err()
                .exit_code(),
            ExitCode::AuthFailed
        );
    }

    let _ = fs::remove_dir_all(dir);
}
