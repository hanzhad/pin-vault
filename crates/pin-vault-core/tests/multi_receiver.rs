use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use pin_vault_core::crypto::{
    decrypt_v4, encode_inner_payload_v2, encrypt_v4_receivers_with_params, encrypt_v4_with_params,
    parse_inner_payload, KdfParams, PAYLOAD_VERSION_2,
};
use pin_vault_core::delivery::filter_receivers;
#[cfg(unix)]
use pin_vault_core::delivery::{deliver_to_receivers, ReceiverDeliveryResult};
use pin_vault_core::error::{CoreError, ExitCode};
use pin_vault_core::memory::{
    validate_receivers, PinBuffer, ReceiverSpec, SecretBytes, MAX_RECEIVERS,
    MAX_RECEIVER_TARGET_BYTES,
};
use pin_vault_core::meta::{EntryFormat, EntryMetadata, MetaStore, ReceiverMetadata, VaultEntryInfo};
use pin_vault_core::outer::OuterLayer;
use pin_vault_core::storage::{
    decrypt_entry, encrypt_and_store_entry, encrypt_and_store_entry_receivers, ensure_vault_dir,
    repin_all,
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
        "pass-through-test"
    }
}

fn fast_params() -> KdfParams {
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

fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "pv-multi-{label}-{}-{nanos}",
        std::process::id()
    ));
    ensure_vault_dir(&dir).unwrap();
    dir
}

#[test]
fn receiver_spec_validation_and_redacted_debug() {
    let single = ReceiverSpec::new(
        String::new(),
        vec!["/bin/cat".into()],
        vec!["prod".into(), "ci".into(), "prod".into()],
    )
    .unwrap();
    assert_eq!(single.tags, vec!["ci", "prod"]);
    assert_eq!(format!("{single:?}"), "[REDACTED]");
    assert!(validate_receivers(&[single]).is_ok());

    // Empty argv or empty program rejected.
    assert_eq!(
        ReceiverSpec::new("pc".into(), vec![], vec![])
            .unwrap_err()
            .exit_code(),
        ExitCode::Usage
    );
    assert_eq!(
        ReceiverSpec::new("pc".into(), vec![String::new()], vec![])
            .unwrap_err()
            .exit_code(),
        ExitCode::Usage
    );

    // Multiline or oversize target rejected.
    assert_eq!(
        ReceiverSpec::new("line1\nline2".into(), vec!["/bin/cat".into()], vec![])
            .unwrap_err()
            .exit_code(),
        ExitCode::Usage
    );
    assert_eq!(
        ReceiverSpec::new(
            "a".repeat(MAX_RECEIVER_TARGET_BYTES + 1),
            vec!["/bin/cat".into()],
            vec![]
        )
        .unwrap_err()
        .exit_code(),
        ExitCode::Usage
    );

    // Invalid tag rejected.
    assert_eq!(
        ReceiverSpec::new("pc".into(), vec!["/bin/cat".into()], vec!["bad tag".into()])
            .unwrap_err()
            .exit_code(),
        ExitCode::Usage
    );

    // Multi-receiver requires unique non-empty targets.
    let r1 = ReceiverSpec::new("pc".into(), vec!["/bin/cat".into()], vec!["local".into()]).unwrap();
    let r2 = ReceiverSpec::new("vps".into(), vec!["/bin/cat".into()], vec!["remote".into()]).unwrap();
    let dup = ReceiverSpec::new("pc".into(), vec!["/bin/true".into()], vec![]).unwrap();
    let unnamed = ReceiverSpec::new(String::new(), vec!["/bin/cat".into()], vec![]).unwrap();

    assert!(validate_receivers(&[r1.clone(), r2]).is_ok());
    assert_eq!(
        validate_receivers(&[r1.clone(), dup]).unwrap_err().exit_code(),
        ExitCode::Usage
    );
    assert_eq!(
        validate_receivers(&[r1, unnamed]).unwrap_err().exit_code(),
        ExitCode::Usage
    );

    // Exceeding MAX_RECEIVERS rejected.
    let too_many: Vec<ReceiverSpec> = (0..=MAX_RECEIVERS)
        .map(|i| ReceiverSpec::new(format!("target-{i}"), vec!["/bin/cat".into()], vec![]).unwrap())
        .collect();
    assert_eq!(
        validate_receivers(&too_many).unwrap_err().exit_code(),
        ExitCode::Usage
    );
}

#[test]
fn payload_v2_roundtrip_bounds_and_v1_compat() {
    let pin = PinBuffer::from_string("pin-multi-123".into());
    let secret = SecretBytes::new(b"multi-secret\nline2".to_vec()).unwrap();
    let receivers = vec![
        ReceiverSpec::new(
            "pc".into(),
            vec!["/usr/bin/env".into(), "cat".into()],
            vec!["local".into(), "dev".into()],
        )
        .unwrap(),
        ReceiverSpec::new(
            "vps".into(),
            vec!["/bin/sh".into(), "-c".into(), "cat".into()],
            vec!["prod".into()],
        )
        .unwrap(),
    ];

    let raw_v2 = encode_inner_payload_v2(&receivers, &secret, "multi note").unwrap();
    assert_eq!(raw_v2[0], PAYLOAD_VERSION_2);

    let env = encrypt_v4_receivers_with_params(
        "runner-pat",
        &pin,
        &receivers,
        &secret,
        "multi note",
        fast_params(),
    )
    .unwrap();
    let rec = decrypt_v4(&env, "runner-pat", &pin).unwrap();
    assert_eq!(rec.format, EntryFormat::PinVault4);
    assert_eq!(rec.receivers.len(), 2);
    assert_eq!(rec.receivers[0].target, "pc");
    assert_eq!(rec.receivers[0].argv, vec!["/usr/bin/env", "cat"]);
    assert_eq!(rec.receivers[0].tags, vec!["dev", "local"]);
    assert_eq!(rec.receivers[1].target, "vps");
    assert_eq!(rec.receivers[1].tags, vec!["prod"]);
    assert_eq!(rec.receiver_argv, rec.receivers[0].argv);
    assert_eq!(rec.secret.as_bytes(), secret.as_bytes());
    assert_eq!(rec.note.as_str(), "multi note");

    // Trailing bytes in v2 payload rejected.
    let mut with_trailing = raw_v2.to_vec();
    with_trailing.push(0x42);
    assert_eq!(
        parse_inner_payload(&with_trailing).unwrap_err().exit_code(),
        ExitCode::AuthFailed
    );

    // Forged receiver count exceeding MAX_RECEIVERS or buffer size rejected before allocation.
    let forged_huge = [PAYLOAD_VERSION_2, 0xff, 0xff, 0, 0, 0, 0];
    assert_eq!(
        parse_inner_payload(&forged_huge).unwrap_err().exit_code(),
        ExitCode::AuthFailed
    );
    let forged_257 = [PAYLOAD_VERSION_2, 0x01, 0x01, 0, 0, 0, 0];
    assert_eq!(
        parse_inner_payload(&forged_257).unwrap_err().exit_code(),
        ExitCode::AuthFailed
    );

    // Legacy v1 payload remains compatible and populates both receiver_argv and receivers.
    let legacy_env = encrypt_v4_with_params(
        "legacy",
        &pin,
        &["/bin/cat".into()],
        &secret,
        "legacy note",
        fast_params(),
    )
    .unwrap();
    let legacy_rec = decrypt_v4(&legacy_env, "legacy", &pin).unwrap();
    assert_eq!(legacy_rec.receiver_argv, vec!["/bin/cat"]);
    assert_eq!(legacy_rec.receivers.len(), 1);
    assert_eq!(legacy_rec.receivers[0].target, "");
    assert_eq!(legacy_rec.receivers[0].argv, vec!["/bin/cat"]);
    assert!(legacy_rec.receivers[0].tags.is_empty());
}

#[test]
fn metadata_receivers_legacy_json_compat_and_matches_tag() {
    // Legacy metadata without receivers omits the "receivers" key completely.
    let legacy_meta = EntryMetadata::new_v2(
        true,
        Some("token".into()),
        Some("Legacy token".into()),
        vec!["ci".into()],
        None,
        Some("pc".into()),
    )
    .unwrap();
    let legacy_json = String::from_utf8(legacy_meta.to_json_bytes().unwrap()).unwrap();
    assert!(!legacy_json.contains("\"receivers\""));

    let legacy_info = VaultEntryInfo::from_meta("legacy".into(), Some(legacy_meta.clone()));
    let legacy_info_json = serde_json::to_string(&legacy_info).unwrap();
    assert!(!legacy_info_json.contains("\"receivers\""));
    assert!(legacy_info.matches_tag("ci"));
    assert!(!legacy_info.matches_tag("vps"));

    // Multi-receiver metadata roundtrips and matches both entry and receiver tags.
    let mut multi_meta = legacy_meta;
    multi_meta.receivers = vec![
        ReceiverMetadata {
            target: "pc".into(),
            command: "/bin/cat".into(),
            tags: vec!["local".into()],
            binding: Default::default(),
            payload_mode: Default::default(),
        },
        ReceiverMetadata {
            target: "vps".into(),
            command: "ssh vps cat".into(),
            tags: vec!["remote".into(), "vps".into()],
            binding: Default::default(),
            payload_mode: Default::default(),
        },
    ];
    let bytes = multi_meta.to_json_bytes().unwrap();
    let parsed = EntryMetadata::parse_bytes(&bytes).unwrap();
    assert_eq!(parsed.schema, multi_meta.schema);
    assert_eq!(parsed.receivers, multi_meta.receivers);
    assert_eq!(parsed.tags, multi_meta.tags);
    assert_eq!(parsed.secrets.len(), 1);
    assert_eq!(parsed.secrets[0].key, "default");

    let info = VaultEntryInfo::from_meta("multi".into(), Some(parsed));
    assert_eq!(info.receivers.len(), 2);
    assert!(info.matches_tag("ci"));
    assert!(info.matches_tag("local"));
    assert!(info.matches_tag("vps"));
    assert!(!info.matches_tag("unknown"));
}

#[cfg(feature = "test-seams")]
#[test]
fn storage_multi_receiver_and_repin_preserves_receivers() {
    let dir = temp_dir("storage");
    let outer = PassThroughOuter;
    let pin1 = PinBuffer::from_string("pin-one-123".into());
    let pin2 = PinBuffer::from_string("pin-two-456".into());

    let receivers = vec![
        ReceiverSpec::new("pc".into(), vec!["/bin/cat".into()], vec!["local".into()]).unwrap(),
        ReceiverSpec::new(
            "vps".into(),
            vec!["/usr/bin/env".into(), "cat".into()],
            vec!["remote".into()],
        )
        .unwrap(),
    ];
    let secret = SecretBytes::new(b"shared-pat".to_vec()).unwrap();
    let meta = EntryMetadata::new_v2(
        true,
        Some("token".into()),
        Some("Shared runner PAT".into()),
        vec!["ci".into()],
        None,
        None,
    )
    .unwrap();

    encrypt_and_store_entry_receivers(
        &dir,
        "shared",
        &pin1,
        &receivers,
        &secret,
        "shared note",
        &meta,
        &outer,
    )
    .unwrap();

    let stored_meta = MetaStore::read_entry_meta(&dir, "shared").unwrap();
    assert_eq!(stored_meta.receiver_present, Some(true));
    assert_eq!(stored_meta.receiver_command.as_deref(), Some("/bin/cat"));
    assert_eq!(stored_meta.receiver_target.as_deref(), Some("pc"));
    assert_eq!(stored_meta.receivers.len(), 2);
    assert_eq!(stored_meta.receivers[1].target, "vps");
    assert_eq!(stored_meta.receivers[1].command, "/usr/bin/env cat");
    assert_eq!(stored_meta.receivers[1].tags, vec!["remote"]);

    // Also store a legacy single-receiver entry to verify repin preserves both formats.
    let legacy_secret = SecretBytes::new(b"legacy-pat".to_vec()).unwrap();
    let legacy_meta = EntryMetadata::new_v2(true, None, None, vec!["old".into()], None, None).unwrap();
    encrypt_and_store_entry(
        &dir,
        "legacy",
        &pin1,
        &["/bin/cat".into()],
        &legacy_secret,
        "legacy note",
        &legacy_meta,
        &outer,
    )
    .unwrap();

    let repinned = repin_all(&dir, &pin1, &pin2, &outer).unwrap();
    assert_eq!(repinned, 2);

    let after_shared = decrypt_entry(&dir, "shared", &pin2, &outer).unwrap();
    assert_eq!(after_shared.receivers.len(), 2);
    assert_eq!(after_shared.receivers[0].target, "pc");
    assert_eq!(after_shared.receivers[1].target, "vps");
    assert_eq!(after_shared.receivers[1].tags, vec!["remote"]);
    assert_eq!(after_shared.secret.as_bytes(), b"shared-pat");

    let after_meta = MetaStore::read_entry_meta(&dir, "shared").unwrap();
    assert_eq!(after_meta.receivers.len(), 2);
    assert_eq!(after_meta.receivers[1].target, "vps");

    let after_legacy_raw = fs::read_to_string(dir.join("legacy.meta")).unwrap();
    assert!(!after_legacy_raw.contains("\"receivers\""));

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn filter_receivers_and_deliver_continue_on_failure() {
    let receivers = vec![
        ReceiverSpec::new("pc".into(), vec!["/bin/cat".into()], vec!["local".into()]).unwrap(),
        ReceiverSpec::new(
            "vps-eu".into(),
            vec!["/bin/cat".into()],
            vec!["remote".into(), "eu".into()],
        )
        .unwrap(),
        ReceiverSpec::new(
            "vps-us".into(),
            vec!["/bin/cat".into()],
            vec!["remote".into(), "us".into()],
        )
        .unwrap(),
    ];
    let entry_tags = vec!["ci".to_string()];

    // Empty filters match all receivers.
    assert_eq!(filter_receivers(&receivers, &entry_tags, &[], &[]).len(), 3);

    // Target filter matches exact target names.
    let by_target = filter_receivers(&receivers, &entry_tags, &["vps-eu".into()], &[]);
    assert_eq!(by_target.len(), 1);
    assert_eq!(by_target[0].target, "vps-eu");

    // Tag filter checks entry_tags union receiver.tags.
    let by_entry_tag = filter_receivers(&receivers, &entry_tags, &[], &["ci".into()]);
    assert_eq!(by_entry_tag.len(), 3);
    let by_recv_tag = filter_receivers(&receivers, &entry_tags, &[], &["remote".into()]);
    assert_eq!(by_recv_tag.len(), 2);

    // Combined target and tag filters require both.
    let combined = filter_receivers(
        &receivers,
        &entry_tags,
        &["pc".into(), "vps-us".into()],
        &["remote".into()],
    );
    assert_eq!(combined.len(), 1);
    assert_eq!(combined[0].target, "vps-us");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("deliver");
        let out_ok1 = dir.join("ok1.txt");
        let out_ok2 = dir.join("ok2.txt");

        let ok1_script = dir.join("ok1.sh");
        let fail_script = dir.join("fail.sh");
        let ok2_script = dir.join("ok2.sh");

        fs::write(&ok1_script, format!("#!/bin/sh\ncat > \"{}\"\n", out_ok1.display())).unwrap();
        fs::write(&fail_script, "#!/bin/sh\nexit 17\n").unwrap();
        fs::write(&ok2_script, format!("#!/bin/sh\ncat > \"{}\"\n", out_ok2.display())).unwrap();
        for p in [&ok1_script, &fail_script, &ok2_script] {
            let mut perms = fs::metadata(p).unwrap().permissions();
            perms.set_mode(0o700);
            fs::set_permissions(p, perms).unwrap();
        }

        let specs = vec![
            ReceiverSpec::new(
                "first".into(),
                vec![ok1_script.to_string_lossy().into_owned()],
                vec![],
            )
            .unwrap(),
            ReceiverSpec::new(
                "broken".into(),
                vec![fail_script.to_string_lossy().into_owned()],
                vec![],
            )
            .unwrap(),
            ReceiverSpec::new(
                "third".into(),
                vec![ok2_script.to_string_lossy().into_owned()],
                vec![],
            )
            .unwrap(),
        ];
        let secret = SecretBytes::new(b"delivered-secret".to_vec()).unwrap();
        let results: Vec<ReceiverDeliveryResult> = deliver_to_receivers("pat", &specs, &secret);

        assert_eq!(results.len(), 3);
        assert_eq!(results[0].target, "first");
        assert!(results[0].result.is_ok());
        assert_eq!(results[1].target, "broken");
        assert!(matches!(
            results[1].result,
            Err(CoreError::ReceiverFailed { code: Some(17), .. })
        ));
        assert_eq!(results[2].target, "third");
        assert!(results[2].result.is_ok());

        assert_eq!(fs::read(&out_ok1).unwrap(), b"delivered-secret");
        assert_eq!(fs::read(&out_ok2).unwrap(), b"delivered-secret");

        let _ = fs::remove_dir_all(dir);
    }
}
