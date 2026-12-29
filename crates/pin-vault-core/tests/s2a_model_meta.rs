use std::collections::BTreeMap;

use pin_vault_core::memory::SecretBytes;
use pin_vault_core::meta::{
    validate_attribute_key, validate_attribute_value, validate_secret_key, DeliveryPayloadMode,
    EntryFormat, EntryMetadata, ReceiverMetadata, SecretBinding, SecretMetadata, ATTR_LOGIN,
    ATTR_SERVICE, DEFAULT_SECRET_KEY, MAX_ATTRIBUTES, MAX_ATTRIBUTE_VALUE_BYTES,
    MAX_SECRETS_PER_ENTRY, MAX_SECRET_KEY_BYTES,
};
use pin_vault_core::model::{DecryptedRecord, DeleteSecretPolicy, ReceiverSpec, SecretItem};
use zeroize::Zeroizing;

#[test]
fn meta_constants_match_frozen_contract() {
    assert_eq!(DEFAULT_SECRET_KEY, "default");
    assert_eq!(MAX_SECRET_KEY_BYTES, 64);
    assert_eq!(MAX_SECRETS_PER_ENTRY, 64);
    assert_eq!(MAX_ATTRIBUTES, 32);
    assert_eq!(MAX_ATTRIBUTE_VALUE_BYTES, 256);
    assert_eq!(ATTR_LOGIN, "login");
    assert_eq!(ATTR_SERVICE, "service");
}

#[test]
fn validate_secret_key_enforces_pattern_and_bounds() {
    assert!(validate_secret_key("default").is_ok());
    assert!(validate_secret_key("A").is_ok());
    assert!(validate_secret_key("0_key-name.v1").is_ok());
    assert!(validate_secret_key(&"k".repeat(MAX_SECRET_KEY_BYTES)).is_ok());

    assert!(validate_secret_key("").is_err());
    assert!(validate_secret_key(".dot").is_err());
    assert!(validate_secret_key("-dash").is_err());
    assert!(validate_secret_key("_under").is_err());
    assert!(validate_secret_key("bad/key").is_err());
    assert!(validate_secret_key("bad key").is_err());
    assert!(validate_secret_key("кириллица").is_err());
    assert!(validate_secret_key(&"k".repeat(MAX_SECRET_KEY_BYTES + 1)).is_err());
}

#[test]
fn validate_attribute_key_and_value_enforce_rules() {
    assert!(validate_attribute_key(ATTR_LOGIN).is_ok());
    assert!(validate_attribute_key(ATTR_SERVICE).is_ok());
    assert!(validate_attribute_key("0.a_b-c").is_ok());
    assert!(validate_attribute_key(&"a".repeat(64)).is_ok());

    assert!(validate_attribute_key("").is_err());
    assert!(validate_attribute_key("Login").is_err());
    assert!(validate_attribute_key("bad/key").is_err());
    assert!(validate_attribute_key("bad key").is_err());
    assert!(validate_attribute_key(&"a".repeat(65)).is_err());

    assert!(validate_attribute_value("alice-account").is_ok());
    assert!(validate_attribute_value("сервис").is_ok());
    assert!(validate_attribute_value(&"v".repeat(MAX_ATTRIBUTE_VALUE_BYTES)).is_ok());

    assert!(validate_attribute_value("").is_err());
    assert!(validate_attribute_value("line1\nline2").is_err());
    assert!(validate_attribute_value("line1\rline2").is_err());
    assert!(validate_attribute_value("bad\0nul").is_err());
    assert!(validate_attribute_value(&"v".repeat(MAX_ATTRIBUTE_VALUE_BYTES + 1)).is_err());
}

#[test]
fn secret_binding_and_payload_mode_serde_are_canonical() {
    let all_json = serde_json::to_string(&SecretBinding::All).unwrap();
    assert_eq!(all_json, r#"{"mode":"all"}"#);
    assert_eq!(
        serde_json::from_str::<SecretBinding>(&all_json).unwrap(),
        SecretBinding::All
    );

    let keys_binding = SecretBinding::Keys(vec!["alpha".into(), "beta".into()]);
    let keys_json = serde_json::to_string(&keys_binding).unwrap();
    assert_eq!(keys_json, r#"{"mode":"keys","keys":["alpha","beta"]}"#);
    assert_eq!(
        serde_json::from_str::<SecretBinding>(&keys_json).unwrap(),
        keys_binding
    );

    assert_eq!(
        serde_json::to_string(&DeliveryPayloadMode::Auto).unwrap(),
        r#""auto""#
    );
    assert_eq!(
        serde_json::to_string(&DeliveryPayloadMode::Raw).unwrap(),
        r#""raw""#
    );
    assert_eq!(
        serde_json::to_string(&DeliveryPayloadMode::JsonBundleV1).unwrap(),
        r#""json""#
    );
    assert_eq!(
        serde_json::from_str::<DeliveryPayloadMode>(r#""auto""#).unwrap(),
        DeliveryPayloadMode::Auto
    );
    assert_eq!(
        serde_json::from_str::<DeliveryPayloadMode>(r#""raw""#).unwrap(),
        DeliveryPayloadMode::Raw
    );
    assert_eq!(
        serde_json::from_str::<DeliveryPayloadMode>(r#""json""#).unwrap(),
        DeliveryPayloadMode::JsonBundleV1
    );
    assert!(serde_json::from_str::<DeliveryPayloadMode>(r#""json_bundle_v1""#).is_err());
}

#[test]
fn secret_and_receiver_metadata_omit_secrets_and_apply_defaults() {
    let secret_meta = SecretMetadata {
        key: "password".into(),
        kind: Some("password".into()),
        description: Some("Account password".into()),
        tags: vec!["work".into()],
        expects: Some("utf8".into()),
        attributes: BTreeMap::new(),
    };
    let secret_json: serde_json::Value = serde_json::to_value(&secret_meta).unwrap();
    assert_eq!(secret_json["key"], "password");
    assert!(secret_json.get("value").is_none());
    assert!(secret_json.get("note").is_none());

    let recv_raw = br#"{"target":"host-eu","command":"/bin/cat"}"#;
    let recv: ReceiverMetadata = serde_json::from_slice(recv_raw).unwrap();
    assert_eq!(
        recv.binding,
        SecretBinding::Keys(vec![DEFAULT_SECRET_KEY.into()])
    );
    assert_eq!(recv.payload_mode, DeliveryPayloadMode::Auto);
    assert!(recv.tags.is_empty());
}

#[test]
fn schema3_entry_metadata_round_trips_secrets_attributes_and_receivers() {
    let mut attributes = BTreeMap::new();
    attributes.insert(ATTR_SERVICE.into(), "example.test".into());
    attributes.insert(ATTR_LOGIN.into(), "alice".into());

    let meta = EntryMetadata {
        schema: 3,
        format: Some(EntryFormat::PinVault4.as_str().into()),
        receiver_present: Some(true),
        receiver_command: Some("/bin/cat".into()),
        kind: Some("login".into()),
        description: Some("Work account".into()),
        tags: vec!["work".into()],
        expects: None,
        receiver_target: Some("host-eu".into()),
        secrets: vec![SecretMetadata {
            key: "password".into(),
            kind: Some("password".into()),
            description: Some("Main password".into()),
            tags: vec!["auth".into()],
            expects: None,
            attributes: BTreeMap::new(),
        }],
        attributes,
        receivers: vec![ReceiverMetadata {
            target: "host-eu".into(),
            command: "/bin/cat".into(),
            tags: vec!["eu".into()],
            binding: SecretBinding::All,
            payload_mode: DeliveryPayloadMode::JsonBundleV1,
        }],
    };

    let bytes = meta.to_json_bytes().unwrap();
    let parsed = EntryMetadata::parse_bytes(&bytes).unwrap();
    assert_eq!(parsed.schema, 3);
    assert_eq!(parsed.secrets, meta.secrets);
    assert_eq!(parsed.attributes, meta.attributes);
    assert_eq!(parsed.receivers, meta.receivers);
}

#[test]
fn schema2_v1_projection_synthesizes_default_receiver_and_secret() {
    let schema2_v1 = br#"{
        "schema": 2,
        "format": "pin-vault4",
        "receiver_present": true,
        "receiver_command": "/usr/local/bin/legacy-recv --stdin",
        "kind": "token",
        "description": "Legacy v1 entry",
        "tags": ["prod"],
        "expects": "raw token",
        "receiver_target": "legacy-host",
        "receivers": []
    }"#;

    let parsed = EntryMetadata::parse_bytes(schema2_v1).unwrap();
    assert_eq!(parsed.receivers.len(), 1);
    assert_eq!(
        parsed.receivers[0].binding,
        SecretBinding::Keys(vec![DEFAULT_SECRET_KEY.into()])
    );
    assert_eq!(parsed.receivers[0].payload_mode, DeliveryPayloadMode::Auto);
    assert_eq!(
        parsed.receivers[0].command,
        "/usr/local/bin/legacy-recv --stdin"
    );
    assert_eq!(parsed.receivers[0].target, "legacy-host");

    assert_eq!(parsed.secrets.len(), 1);
    assert_eq!(parsed.secrets[0].key, DEFAULT_SECRET_KEY);
    assert_eq!(parsed.secrets[0].kind.as_deref(), Some("token"));
    assert_eq!(
        parsed.secrets[0].description.as_deref(),
        Some("Legacy v1 entry")
    );
    assert_eq!(parsed.secrets[0].tags, vec!["prod"]);
    assert_eq!(parsed.secrets[0].expects.as_deref(), Some("raw token"));
}

#[test]
fn schema2_v2_projection_defaults_binding_and_secret_metadata() {
    let schema2_v2 = br#"{
        "schema": 2,
        "format": "pin-vault4",
        "receiver_present": true,
        "kind": "api-key",
        "description": "Legacy v2 entry",
        "tags": ["ci"],
        "expects": null,
        "receiver_target": null,
        "receivers": [
            {"target": "host-eu", "command": "/bin/cat", "tags": ["eu"]},
            {"target": "host-us", "command": "/bin/cat", "tags": ["us"]}
        ]
    }"#;

    let parsed = EntryMetadata::parse_bytes(schema2_v2).unwrap();
    assert_eq!(parsed.receivers.len(), 2);
    for recv in &parsed.receivers {
        assert_eq!(
            recv.binding,
            SecretBinding::Keys(vec![DEFAULT_SECRET_KEY.into()])
        );
        assert_eq!(recv.payload_mode, DeliveryPayloadMode::Auto);
    }
    assert_eq!(parsed.secrets.len(), 1);
    assert_eq!(parsed.secrets[0].key, DEFAULT_SECRET_KEY);
}

#[test]
fn model_types_and_multi_secret_record_accessors() {
    let policies = [
        DeleteSecretPolicy::Reject,
        DeleteSecretPolicy::UnlinkOnly,
        DeleteSecretPolicy::CascadeRemoveReceivers,
    ];
    assert_eq!(policies.len(), 3);

    let default_recv = ReceiverSpec::new(
        "host-default".into(),
        vec!["/bin/cat".into()],
        vec!["eu".into()],
    )
    .unwrap();
    assert_eq!(
        default_recv.binding,
        SecretBinding::Keys(vec![DEFAULT_SECRET_KEY.into()])
    );
    assert_eq!(default_recv.payload_mode, DeliveryPayloadMode::Auto);

    let all_recv = ReceiverSpec {
        target: "host-all".into(),
        argv: vec!["/bin/cat".into()],
        tags: vec!["all".into()],
        binding: SecretBinding::All,
        payload_mode: DeliveryPayloadMode::JsonBundleV1,
    };

    let s_default = SecretItem {
        key: DEFAULT_SECRET_KEY.into(),
        value: SecretBytes::new(b"primary".to_vec()).unwrap(),
        note: Zeroizing::new("primary note".into()),
    };
    let s_backup = SecretItem {
        key: "backup".into(),
        value: SecretBytes::new(b"secondary".to_vec()).unwrap(),
        note: Zeroizing::new("backup note".into()),
    };

    let record = DecryptedRecord {
        format: EntryFormat::PinVault4,
        secrets: vec![s_default, s_backup],
        receivers: vec![default_recv, all_recv],
        note: Zeroizing::new("entry note".into()),
    };

    assert_eq!(record.secrets.len(), 2);
    assert_eq!(
        record.secret_by_key("backup").unwrap().value.as_bytes(),
        b"secondary"
    );
    assert!(record.secret_by_key("missing").is_none());
    assert_eq!(format!("{record:?}"), "[REDACTED]");
    assert_eq!(format!("{:?}", record.secrets[0]), "[REDACTED]");
}
