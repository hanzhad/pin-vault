use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
#[cfg(unix)]
use std::time::Instant;

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine as _;
use pin_vault_core::delivery::{
    deliver_plan, plan_entry_delivery, DeliveryEvent, DeliveryFilter, DeliveryOptions,
    DeliveryPlan, OutputStream, SkipReason, DEFAULT_MAX_OUTPUT_BYTES,
};
use pin_vault_core::meta::{DeliveryPayloadMode, EntryFormat, SecretBinding};
use pin_vault_core::model::{DecryptedRecord, ReceiverSpec, SecretItem};
#[cfg(unix)]
use pin_vault_core::CoreError;
use pin_vault_core::{CoreErrorKind, ExitCode, SecretBytes};
use zeroize::Zeroizing;

fn unique_temp_dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("pv-s3-{tag}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(unix)]
fn write_receiver_script(dir: &Path, name: &str, body: &str) -> Vec<String> {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(format!("{name}.sh"));
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    let mut perms = fs::metadata(&path).unwrap().permissions();
    perms.set_mode(0o700);
    fs::set_permissions(&path, perms).unwrap();
    vec!["/bin/sh".to_string(), path.to_string_lossy().into_owned()]
}

#[cfg(windows)]
fn write_receiver_script(dir: &Path, name: &str, body: &str) -> Vec<String> {
    let path = dir.join(format!("{name}.cmd"));
    let crlf_body = body.replace('\n', "\r\n");
    fs::write(&path, format!("@echo off\r\n{crlf_body}\r\n")).unwrap();
    vec![
        "cmd.exe".to_string(),
        "/C".to_string(),
        path.to_string_lossy().into_owned(),
    ]
}

fn secret_item(key: &str, value: &[u8]) -> SecretItem {
    SecretItem {
        key: key.to_string(),
        value: SecretBytes::new(value.to_vec()).unwrap(),
        note: Zeroizing::new(String::new()),
    }
}

fn receiver_with(
    target: &str,
    argv: Vec<String>,
    tags: &[&str],
    binding: SecretBinding,
    payload_mode: DeliveryPayloadMode,
) -> ReceiverSpec {
    ReceiverSpec {
        target: target.to_string(),
        argv,
        tags: tags.iter().map(|t| (*t).to_string()).collect(),
        binding,
        payload_mode,
    }
}

fn sample_record(secrets: Vec<SecretItem>, receivers: Vec<ReceiverSpec>) -> DecryptedRecord {
    DecryptedRecord {
        format: EntryFormat::PinVault4,
        secrets,
        receivers,
        note: Zeroizing::new(String::new()),
    }
}

#[test]
fn delivery_options_cli_gui_and_default_max_output_bytes() {
    assert_eq!(DEFAULT_MAX_OUTPUT_BYTES, 256 * 1024);

    let cli = DeliveryOptions::cli();
    assert_eq!(cli, DeliveryOptions::default());
    assert!(!cli.no_window);
    assert!(!cli.capture_output);
    assert_eq!(cli.timeout, None);
    assert_eq!(cli.max_output_bytes, DEFAULT_MAX_OUTPUT_BYTES);

    let gui = DeliveryOptions::gui();
    assert!(gui.no_window);
    assert!(gui.capture_output);
    assert_eq!(gui.timeout, Some(Duration::from_secs(60)));
    assert_eq!(gui.max_output_bytes, DEFAULT_MAX_OUTPUT_BYTES);
}

#[test]
fn plan_filters_select_receivers_and_preserve_full_n_to_1_bound_set() {
    let argv = vec!["/bin/sh".to_string(), "-c".to_string(), "cat".to_string()];
    let record = sample_record(
        vec![
            secret_item("api_key", b"k1"),
            secret_item("db_pass", b"p1"),
            secret_item("audit_tok", b"a1"),
        ],
        vec![
            receiver_with(
                "host-eu",
                argv.clone(),
                &["eu"],
                SecretBinding::Keys(vec!["api_key".into(), "db_pass".into()]),
                DeliveryPayloadMode::Auto,
            ),
            receiver_with(
                "host-us",
                argv.clone(),
                &["us"],
                SecretBinding::Keys(vec!["audit_tok".into()]),
                DeliveryPayloadMode::Auto,
            ),
            receiver_with(
                "host-all",
                argv,
                &["global"],
                SecretBinding::All,
                DeliveryPayloadMode::Auto,
            ),
        ],
    );

    let mut secret_tags: BTreeMap<String, Vec<String>> = BTreeMap::new();
    secret_tags.insert("db_pass".to_string(), vec!["database".to_string()]);
    secret_tags.insert("audit_tok".to_string(), vec!["audit".to_string()]);

    // Filter by target picks only host-eu with its full bound set.
    let by_target: DeliveryPlan = plan_entry_delivery(
        "ci-runners",
        &[],
        &secret_tags,
        &record,
        &DeliveryFilter {
            targets: vec!["host-eu".into()],
            tags: vec![],
            secrets: vec![],
        },
    )
    .unwrap();
    assert_eq!(by_target.skip_reason, None);
    assert_eq!(by_target.targets.len(), 1);
    assert_eq!(by_target.targets[0].target, "host-eu");
    assert_eq!(by_target.targets[0].secret_keys, vec!["api_key", "db_pass"]);
    assert_eq!(
        by_target.targets[0].payload_mode,
        DeliveryPayloadMode::JsonBundleV1
    );

    // Filter by --secret selects receivers bound to that secret, preserving full N->1 sets.
    let by_secret = plan_entry_delivery(
        "ci-runners",
        &[],
        &secret_tags,
        &record,
        &DeliveryFilter {
            targets: vec![],
            tags: vec![],
            secrets: vec!["db_pass".into()],
        },
    )
    .unwrap();
    assert_eq!(by_secret.targets.len(), 2);
    assert_eq!(by_secret.targets[0].target, "host-eu");
    assert_eq!(by_secret.targets[0].secret_keys, vec!["api_key", "db_pass"]);
    assert_eq!(by_secret.targets[1].target, "host-all");
    assert_eq!(
        by_secret.targets[1].secret_keys,
        vec!["api_key", "audit_tok", "db_pass"]
    );

    // Filter by --tag honors secret_tags_by_key while keeping each selected receiver's full set.
    let by_secret_tag = plan_entry_delivery(
        "ci-runners",
        &[],
        &secret_tags,
        &record,
        &DeliveryFilter {
            targets: vec![],
            tags: vec!["database".into()],
            secrets: vec![],
        },
    )
    .unwrap();
    assert_eq!(by_secret_tag.targets.len(), 2);
    assert_eq!(by_secret_tag.targets[0].target, "host-eu");
    assert_eq!(
        by_secret_tag.targets[0].secret_keys,
        vec!["api_key", "db_pass"]
    );
    assert_eq!(by_secret_tag.targets[1].target, "host-all");
    assert_eq!(
        by_secret_tag.targets[1].secret_keys,
        vec!["api_key", "audit_tok", "db_pass"]
    );
}

#[test]
fn zero_executable_receivers_skip_or_return_not_found_on_explicit_target() {
    let dir = unique_temp_dir("no-recv");
    let marker = dir.join("spawned.txt");
    let record = sample_record(vec![secret_item("password", b"hunter-value")], vec![]);
    let secret_tags = BTreeMap::new();

    // Without --target: skip cleanly with SkipReason::NoExecutableReceivers and 0 spawns.
    let plan = plan_entry_delivery(
        "work-account",
        &[],
        &secret_tags,
        &record,
        &DeliveryFilter {
            targets: vec![],
            tags: vec![],
            secrets: vec![],
        },
    )
    .unwrap();
    assert_eq!(plan.skip_reason, Some(SkipReason::NoExecutableReceivers));
    assert!(plan.targets.is_empty());

    let mut events = Vec::new();
    let results = deliver_plan(&plan, DeliveryOptions::cli(), &mut |ev| events.push(ev));
    assert!(results.is_empty());
    assert!(events.is_empty());
    assert!(!marker.exists());

    // With explicit unmatched --target: NotFound (exit 66).
    let err = plan_entry_delivery(
        "work-account",
        &[],
        &secret_tags,
        &record,
        &DeliveryFilter {
            targets: vec!["deploy".into()],
            tags: vec![],
            secrets: vec![],
        },
    )
    .unwrap_err();
    assert_eq!(err.kind(), CoreErrorKind::NotFound);
    assert_eq!(err.exit_code(), ExitCode::NotFound);

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn json_bundle_v1_exact_compact_ascii_sorted_schema_and_empty_target() {
    let dir = unique_temp_dir("json-bundle");
    let out_named = dir.join("named.json");
    let out_empty = dir.join("empty.json");

    let recv_named = write_receiver_script(
        &dir,
        "capture_named",
        &format!("cat > \"{}\"", out_named.display()),
    );
    let recv_empty = write_receiver_script(
        &dir,
        "capture_empty",
        &format!("cat > \"{}\"", out_empty.display()),
    );

    let binary_bytes: [u8; 4] = [0x00, 0xff, 0x10, 0x80];
    let record = sample_record(
        vec![
            secret_item("z-token", b"alpha-utf8"),
            secret_item("m-bin", &binary_bytes),
            secret_item("a-key", b"line1\nline2"),
        ],
        vec![
            receiver_with(
                "host-a",
                recv_named,
                &[],
                SecretBinding::All,
                DeliveryPayloadMode::Auto,
            ),
            receiver_with(
                "",
                recv_empty,
                &[],
                SecretBinding::Keys(vec!["z-token".into()]),
                DeliveryPayloadMode::JsonBundleV1,
            ),
        ],
    );

    let plan = plan_entry_delivery(
        "svc-bundle",
        &[],
        &BTreeMap::new(),
        &record,
        &DeliveryFilter {
            targets: vec![],
            tags: vec![],
            secrets: vec![],
        },
    )
    .unwrap();

    let mut events = Vec::new();
    let results = deliver_plan(&plan, DeliveryOptions::cli(), &mut |ev| events.push(ev));
    assert_eq!(results.len(), 2);
    assert!(results[0].result.is_ok());
    assert!(results[1].result.is_ok());

    let expected_b64 = BASE64_STANDARD.encode(binary_bytes);
    let expected_named = format!(
        "{{\"schema\":1,\"entry\":\"svc-bundle\",\"target\":\"host-a\",\"secrets\":{{\"a-key\":{{\"encoding\":\"utf8\",\"value\":\"line1\\nline2\"}},\"m-bin\":{{\"encoding\":\"base64\",\"value\":\"{expected_b64}\"}},\"z-token\":{{\"encoding\":\"utf8\",\"value\":\"alpha-utf8\"}}}}}}"
    );
    let actual_named = fs::read_to_string(&out_named).unwrap();
    assert_eq!(actual_named, expected_named);

    let expected_empty = "{\"schema\":1,\"entry\":\"svc-bundle\",\"target\":\"\",\"secrets\":{\"z-token\":{\"encoding\":\"utf8\",\"value\":\"alpha-utf8\"}}}";
    let actual_empty = fs::read_to_string(&out_empty).unwrap();
    assert_eq!(actual_empty, expected_empty);

    // Check Started events carry secret_count and resolved payload_mode.
    let started: Vec<_> = events
        .iter()
        .filter_map(|ev| match ev {
            DeliveryEvent::Started {
                entry,
                target,
                secret_count,
                payload_mode,
            } => Some((
                entry.as_str(),
                target.as_str(),
                *secret_count,
                *payload_mode,
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        started,
        vec![
            ("svc-bundle", "host-a", 3, DeliveryPayloadMode::JsonBundleV1),
            ("svc-bundle", "", 1, DeliveryPayloadMode::JsonBundleV1),
        ]
    );

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn raw_mode_is_byte_for_byte_identical_for_single_secret() {
    let dir = unique_temp_dir("raw-mode");
    let out_file = dir.join("raw.bin");
    let recv = write_receiver_script(
        &dir,
        "capture_raw",
        &format!("cat > \"{}\"", out_file.display()),
    );
    let payload: Vec<u8> = b"raw-secret\x00\xff\nend".to_vec();
    let record = sample_record(
        vec![secret_item("default", &payload)],
        vec![receiver_with(
            "single",
            recv,
            &[],
            SecretBinding::Keys(vec!["default".into()]),
            DeliveryPayloadMode::Auto,
        )],
    );

    let plan = plan_entry_delivery(
        "single-entry",
        &[],
        &BTreeMap::new(),
        &record,
        &DeliveryFilter {
            targets: vec![],
            tags: vec![],
            secrets: vec![],
        },
    )
    .unwrap();
    let mut events = Vec::new();
    let results = deliver_plan(&plan, DeliveryOptions::cli(), &mut |ev| events.push(ev));
    assert_eq!(results.len(), 1);
    assert!(results[0].result.is_ok());
    assert_eq!(fs::read(&out_file).unwrap(), payload);

    assert!(matches!(
        &events[0],
        DeliveryEvent::Started {
            entry,
            target,
            secret_count: 1,
            payload_mode: DeliveryPayloadMode::Raw,
        } if entry == "single-entry" && target == "single"
    ));

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn continue_on_failure_and_output_truncation_events() {
    let dir = unique_temp_dir("continue-trunc");
    let fail_recv = write_receiver_script(&dir, "fail", "exit 42");
    #[cfg(unix)]
    let ok_body = "cat > /dev/null\nprintf '0123456789abcdef0123456789abcdef'";
    #[cfg(windows)]
    let ok_body = "cat > NUL\necho 0123456789abcdef0123456789abcdef";
    let ok_recv = write_receiver_script(&dir, "noisy_ok", ok_body);
    let record = sample_record(
        vec![secret_item("default", b"secret-val")],
        vec![
            receiver_with(
                "bad",
                fail_recv,
                &[],
                SecretBinding::Keys(vec!["default".into()]),
                DeliveryPayloadMode::Raw,
            ),
            receiver_with(
                "good",
                ok_recv,
                &[],
                SecretBinding::Keys(vec!["default".into()]),
                DeliveryPayloadMode::Raw,
            ),
        ],
    );

    let plan = plan_entry_delivery(
        "multi",
        &[],
        &BTreeMap::new(),
        &record,
        &DeliveryFilter {
            targets: vec![],
            tags: vec![],
            secrets: vec![],
        },
    )
    .unwrap();

    let mut events = Vec::new();
    let opts = DeliveryOptions {
        no_window: true,
        capture_output: true,
        timeout: Some(Duration::from_secs(5)),
        max_output_bytes: 16,
    };
    let results = deliver_plan(&plan, opts, &mut |ev| events.push(ev));
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].target, "bad");
    assert_eq!(
        results[0].result.as_ref().unwrap_err().exit_code(),
        ExitCode::ExecutionOrIo
    );
    assert_eq!(results[1].target, "good");
    assert!(results[1].result.is_ok());

    let output_len: usize = events
        .iter()
        .filter_map(|ev| match ev {
            DeliveryEvent::Output(chunk)
                if chunk.target == "good" && chunk.stream == OutputStream::Stdout =>
            {
                Some(chunk.data.len())
            }
            _ => None,
        })
        .sum();
    assert_eq!(output_len, 16);
    assert!(events.iter().any(|ev| matches!(
        ev,
        DeliveryEvent::OutputTruncated { entry, target } if entry == "multi" && target == "good"
    )));
    assert!(events.iter().any(|ev| matches!(
        ev,
        DeliveryEvent::Finished { entry, target, result: Ok(()) } if entry == "multi" && target == "good"
    )));

    let _ = fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn timeout_kills_process_group_and_returns_receiver_timed_out() {
    let dir = unique_temp_dir("timeout");
    // Spawn a grandchild holding stdout open, then sleep past timeout.
    let slow_recv = write_receiver_script(&dir, "slow_grandchild", "sleep 30 &\nsleep 30");
    let record = sample_record(
        vec![secret_item("default", b"secret-val")],
        vec![receiver_with(
            "slow",
            slow_recv,
            &[],
            SecretBinding::Keys(vec!["default".into()]),
            DeliveryPayloadMode::Raw,
        )],
    );

    let plan = plan_entry_delivery(
        "slow-entry",
        &[],
        &BTreeMap::new(),
        &record,
        &DeliveryFilter {
            targets: vec![],
            tags: vec![],
            secrets: vec![],
        },
    )
    .unwrap();

    let mut events = Vec::new();
    let opts = DeliveryOptions {
        no_window: true,
        capture_output: true,
        timeout: Some(Duration::from_millis(300)),
        max_output_bytes: DEFAULT_MAX_OUTPUT_BYTES,
    };
    let start = Instant::now();
    let results = deliver_plan(&plan, opts, &mut |ev| events.push(ev));
    let elapsed = start.elapsed();

    assert!(
        elapsed < Duration::from_secs(5),
        "deliver_plan blocked too long on timed-out receiver: {elapsed:?}"
    );
    assert_eq!(results.len(), 1);
    let err = results[0].result.as_ref().unwrap_err();
    assert!(
        matches!(err, CoreError::ReceiverTimedOut { .. }),
        "expected CoreError::ReceiverTimedOut, got {err:?}"
    );
    assert_eq!(err.kind(), CoreErrorKind::ReceiverTimedOut);
    assert_eq!(err.exit_code(), ExitCode::ExecutionOrIo);
    assert!(events.iter().any(|ev| matches!(
        ev,
        DeliveryEvent::Finished {
            target,
            result: Err(CoreError::ReceiverTimedOut { .. }),
            ..
        } if target == "slow"
    )));

    let _ = fs::remove_dir_all(dir);
}
