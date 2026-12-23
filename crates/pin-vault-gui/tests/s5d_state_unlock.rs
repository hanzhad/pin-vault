use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use pin_vault_core::meta::EntryMetadata;
use pin_vault_core::storage::ensure_vault_dir;
use pin_vault_core::{
    encrypt_and_store_entry, encrypt_and_store_entry_receivers, CoreError, OuterLayer, PinBuffer,
    ReceiverSpec, SecretBytes,
};
use pin_vault_gui::state::{
    ActiveDialog, BannerKind, DialogUnlockLive, EntryUnlockOutcome, EntryUnlockStatus,
    LogonDeliveryStatus, SecretDeliverer, UnlockReport, UnlockScope, VaultUiState,
};
use zeroize::Zeroizing;

static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempVaultDir {
    path: PathBuf,
}

impl TempVaultDir {
    fn new(label: &str) -> Self {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("pv-s5d-{label}-{pid}-{seq}"));
        let _ = fs::remove_dir_all(&path);
        ensure_vault_dir(&path).expect("create temp vault dir");
        Self { path }
    }
}

impl Drop for TempVaultDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct XorMockOuter;

impl OuterLayer for XorMockOuter {
    fn wrap(&self, data: &[u8]) -> Result<Vec<u8>, CoreError> {
        Ok(data.iter().map(|b| b ^ 0x5A).collect())
    }

    fn unwrap(&self, data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
        Ok(Zeroizing::new(data.iter().map(|b| b ^ 0x5A).collect()))
    }

    fn layer_name(&self) -> &'static str {
        "xor-mock"
    }
}

type DeliveredItem = (String, Vec<String>, Vec<u8>);

#[derive(Default)]
struct MockDeliverer {
    fail_for_entry: Option<String>,
    delivered: Mutex<Vec<DeliveredItem>>,
}

impl SecretDeliverer for MockDeliverer {
    fn deliver(
        &self,
        entry_name: &str,
        argv: &[String],
        secret: &SecretBytes,
    ) -> Result<(), CoreError> {
        if self.fail_for_entry.as_deref() == Some(entry_name) {
            return Err(CoreError::ReceiverFailed {
                entry: entry_name.to_string(),
                code: Some(3),
            });
        }
        self.delivered.lock().expect("lock delivered").push((
            entry_name.to_string(),
            argv.to_vec(),
            secret.as_bytes().to_vec(),
        ));
        Ok(())
    }
}

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn strip_line_comment(line: &str) -> &str {
    let mut in_str = false;
    let mut escaped = false;
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_str = false;
            }
        } else if b == b'"' {
            in_str = true;
        } else if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            return &line[..i];
        }
        i += 1;
    }
    line
}

fn non_test_code(src: &str) -> String {
    let mut lines = Vec::new();
    for raw_line in src.lines() {
        if raw_line.trim() == "#[cfg(test)]" {
            break;
        }
        lines.push(strip_line_comment(raw_line));
    }
    lines.join("\n")
}

fn sample_receiver_bin() -> String {
    #[cfg(windows)]
    {
        r"C:\Windows\System32\cmd.exe".to_string()
    }
    #[cfg(not(windows))]
    {
        "/bin/sh".to_string()
    }
}

fn seed_single_entry(
    dir: &Path,
    name: &str,
    pin: &str,
    secret: &[u8],
    argv: &[String],
    tags: &[&str],
) {
    let pin_buf = PinBuffer::from_string(pin.to_string());
    let sec = SecretBytes::new(secret.to_vec()).expect("secret bytes");
    let meta = EntryMetadata::new_v2(
        !argv.is_empty(),
        Some("token".into()),
        Some("test entry".into()),
        tags.iter().map(|s| (*s).to_string()).collect(),
        Some("token on stdin".into()),
        Some("service".into()),
    )
    .expect("entry metadata");
    encrypt_and_store_entry(
        dir,
        name,
        &pin_buf,
        argv,
        &sec,
        "note",
        &meta,
        &XorMockOuter,
    )
    .expect("store single entry");
}

fn seed_multi_receiver_entry(
    dir: &Path,
    name: &str,
    pin: &str,
    secret: &[u8],
    receivers: Vec<ReceiverSpec>,
    tags: &[&str],
) {
    let pin_buf = PinBuffer::from_string(pin.to_string());
    let sec = SecretBytes::new(secret.to_vec()).expect("secret bytes");
    let meta = EntryMetadata::new_v2(
        !receivers.is_empty(),
        Some("token".into()),
        Some("multi-receiver entry".into()),
        tags.iter().map(|s| (*s).to_string()).collect(),
        Some("token on stdin".into()),
        receivers.first().map(|r| r.target.clone()),
    )
    .expect("entry metadata");
    encrypt_and_store_entry_receivers(
        dir,
        name,
        &pin_buf,
        &receivers,
        &sec,
        "note",
        &meta,
        &XorMockOuter,
    )
    .expect("store multi-receiver entry");
}

#[test]
fn state_unlock_submodule_exists_without_renaming_state_rs() {
    let src_dir = crate_dir().join("src");
    let state_rs_path = src_dir.join("state.rs");
    let unlock_rs_path = src_dir.join("state").join("unlock.rs");
    let state_mod_path = src_dir.join("state").join("mod.rs");

    assert!(
        state_rs_path.exists(),
        "state.rs must stay in place: {}",
        state_rs_path.display()
    );
    assert!(
        !state_mod_path.exists(),
        "do not rename state.rs to state/mod.rs: {}",
        state_mod_path.display()
    );
    assert!(
        unlock_rs_path.exists(),
        "expected submodule file to exist: {}",
        unlock_rs_path.display()
    );

    let state_src = fs::read_to_string(&state_rs_path).expect("read src/state.rs");
    let state_code = non_test_code(&state_src);
    let declares_unlock =
        state_code.contains("mod unlock;") || state_code.contains("pub mod unlock;");
    assert!(
        declares_unlock,
        "src/state.rs must declare the `unlock` submodule"
    );
}

#[test]
fn state_unlock_stays_under_diff_budget_line_cap() {
    let unlock_rs_path = crate_dir().join("src").join("state").join("unlock.rs");
    let unlock_src = fs::read_to_string(&unlock_rs_path).expect("read src/state/unlock.rs");
    let line_count = unlock_src.lines().count();
    assert!(
        line_count < 500,
        "src/state/unlock.rs must stay under 500 lines for diff-budget, got {line_count}"
    );
}

#[test]
fn unlock_types_and_helpers_live_only_in_state_unlock() {
    let src_dir = crate_dir().join("src");
    let state_src = fs::read_to_string(src_dir.join("state.rs")).expect("read src/state.rs");
    let unlock_src = fs::read_to_string(src_dir.join("state").join("unlock.rs"))
        .expect("read src/state/unlock.rs");

    let state_code = non_test_code(&state_src);
    let unlock_code = non_test_code(&unlock_src);

    let moved_defs = [
        "pub enum EntryUnlockOutcome",
        "pub struct EntryUnlockStatus",
        "pub struct UnlockReport",
        "pub fn failure_count",
        "pub fn delivered_count",
        "pub fn skipped_count",
        "pub enum UnlockScope",
        "pub struct DialogUnlockLive",
        "pub fn upsert_status",
        "struct ResolvedUnlockScope",
        "fn resolve_unlock_scope",
        "pub fn start_unlock_async(&mut self, ctx: Option<eframe::egui::Context>) -> bool",
        "pub fn open_unlock_dialog",
        "pub fn submit_unlock_dialog",
        "fn execute_unlock",
    ];

    for def in moved_defs {
        assert!(
            unlock_code.contains(def),
            "src/state/unlock.rs must define `{def}`"
        );
        assert!(
            !state_code.contains(def),
            "src/state.rs must not duplicate `{def}` after extraction"
        );
    }
}

#[test]
fn unlock_report_counts_delivered_skipped_and_failed() {
    let report = UnlockReport {
        results: vec![
            EntryUnlockStatus {
                name: "alpha".into(),
                outcome: EntryUnlockOutcome::Delivered,
            },
            EntryUnlockStatus {
                name: "beta".into(),
                outcome: EntryUnlockOutcome::SkippedNoReceiver,
            },
            EntryUnlockStatus {
                name: "gamma".into(),
                outcome: EntryUnlockOutcome::Failed("exit 3".into()),
            },
            EntryUnlockStatus {
                name: "delta".into(),
                outcome: EntryUnlockOutcome::Delivered,
            },
        ],
    };

    assert_eq!(report.delivered_count(), 2);
    assert_eq!(report.skipped_count(), 1);
    assert_eq!(report.failure_count(), 1);
}

#[test]
fn dialog_unlock_live_upsert_updates_existing_and_clear_resets() {
    let mut live = DialogUnlockLive {
        target_input: "prod-eu".into(),
        output_expanded: true,
        ..Default::default()
    };

    live.upsert_status("api-token".into(), LogonDeliveryStatus::Delivering);
    live.upsert_status("db-pass".into(), LogonDeliveryStatus::Skipped);
    live.upsert_status("api-token".into(), LogonDeliveryStatus::Delivered);

    assert_eq!(live.statuses.len(), 2);
    assert_eq!(
        live.statuses[0],
        ("api-token".into(), LogonDeliveryStatus::Delivered)
    );
    assert_eq!(
        live.statuses[1],
        ("db-pass".into(), LogonDeliveryStatus::Skipped)
    );

    live.clear();
    assert!(live.statuses.is_empty());
    assert!(!live.output_expanded);
    assert!(live.summary.is_none());
    assert!(live.target_input.is_empty());
}

#[test]
fn open_unlock_dialog_prefills_tag_and_resets_previous_live_state() {
    let vault = TempVaultDir::new("open-dialog");
    let mut state = VaultUiState::load(vault.path.clone()).expect("load vault state");
    state.tag_filter = Some("prod".into());
    state.unlock_live.target_input = "stale-target".into();
    state
        .unlock_live
        .upsert_status("stale-entry".into(), LogonDeliveryStatus::Delivering);

    state.open_unlock_dialog(UnlockScope::ByTag);
    assert!(state.unlock_live.statuses.is_empty());
    assert!(state.unlock_live.target_input.is_empty());
    match &state.active_dialog {
        ActiveDialog::Unlock {
            scope,
            tag_input,
            pin,
            error,
        } => {
            assert_eq!(scope, &UnlockScope::ByTag);
            assert_eq!(tag_input, "prod");
            assert!(pin.is_empty());
            assert!(error.is_none());
        }
        _ => panic!("expected ActiveDialog::Unlock"),
    }
}

#[test]
fn submit_unlock_dialog_rejects_empty_pin_and_missing_target() {
    let vault = TempVaultDir::new("validation");
    let bin = sample_receiver_bin();
    seed_single_entry(
        &vault.path,
        "alpha",
        "123456",
        b"alpha-secret",
        &[bin],
        &["prod"],
    );

    let mut state = VaultUiState::load(vault.path.clone()).expect("load vault state");
    let deliverer = MockDeliverer::default();

    state.open_unlock_dialog(UnlockScope::All);
    let err = state
        .submit_unlock_dialog(&XorMockOuter, &deliverer)
        .expect_err("empty PIN must fail");
    assert!(matches!(err, CoreError::AuthFailed(_)));
    if let ActiveDialog::Unlock { error, .. } = &state.active_dialog {
        assert_eq!(error.as_deref(), Some("Enter a PIN."));
    } else {
        panic!("expected Unlock dialog to stay open");
    }

    state.open_unlock_dialog(UnlockScope::ByTarget);
    if let ActiveDialog::Unlock { pin, .. } = &mut state.active_dialog {
        pin.push_str("123456");
    }
    let err = state
        .submit_unlock_dialog(&XorMockOuter, &deliverer)
        .expect_err("empty target must fail");
    assert!(matches!(err, CoreError::InvalidInput(_)));
    assert!(deliverer.delivered.lock().expect("lock").is_empty());
}

#[test]
fn submit_unlock_dialog_delivers_single_and_multi_receiver_and_skips_none() {
    let vault = TempVaultDir::new("deliver");
    let bin = sample_receiver_bin();
    seed_single_entry(
        &vault.path,
        "no-recv",
        "123456",
        b"stored-only",
        &[],
        &["note"],
    );
    seed_single_entry(
        &vault.path,
        "single-recv",
        "123456",
        b"single-secret",
        &[bin.clone(), "single-arg".into()],
        &["prod"],
    );
    seed_multi_receiver_entry(
        &vault.path,
        "multi-recv",
        "123456",
        b"multi-secret",
        vec![
            ReceiverSpec {
                target: "eu".into(),
                argv: vec![bin.clone(), "eu-arg".into()],
                tags: vec!["prod".into()],
            },
            ReceiverSpec {
                target: "us".into(),
                argv: vec![bin.clone(), "us-arg".into()],
                tags: vec!["prod".into()],
            },
        ],
        &["prod"],
    );

    let mut state = VaultUiState::load(vault.path.clone()).expect("load vault state");
    let deliverer = MockDeliverer::default();

    state.open_unlock_dialog(UnlockScope::All);
    if let ActiveDialog::Unlock { pin, .. } = &mut state.active_dialog {
        pin.push_str("123456");
    }
    state
        .submit_unlock_dialog(&XorMockOuter, &deliverer)
        .expect("unlock all succeeds");

    let report = state.unlock_report.as_ref().expect("unlock report set");
    assert_eq!(report.delivered_count(), 3);
    assert_eq!(report.skipped_count(), 1);
    assert_eq!(report.failure_count(), 0);
    assert!(matches!(state.active_dialog, ActiveDialog::None));
    assert_eq!(
        state.status_banner.as_ref().map(|b| b.kind),
        Some(BannerKind::Success)
    );
    assert!(report.results.iter().any(|r| r.name == "multi-recv (eu)"));
    assert!(report.results.iter().any(|r| r.name == "multi-recv (us)"));

    assert_eq!(deliverer.delivered.lock().expect("lock delivered").len(), 3);

    // Filter by EntryTarget sends only to the requested receiver target.
    state.open_unlock_dialog(UnlockScope::EntryTarget {
        entry: "multi-recv".into(),
        target: "us".into(),
    });
    if let ActiveDialog::Unlock { pin, .. } = &mut state.active_dialog {
        pin.push_str("123456");
    }
    state
        .submit_unlock_dialog(&XorMockOuter, &deliverer)
        .expect("targeted unlock succeeds");

    let report = state.unlock_report.as_ref().expect("unlock report set");
    assert_eq!(report.delivered_count(), 1);
    assert_eq!(report.skipped_count(), 0);
    assert_eq!(report.failure_count(), 0);
    let delivered = deliverer.delivered.lock().expect("lock delivered");
    assert_eq!(delivered.len(), 4);
    assert_eq!(delivered[3].1[1], "us-arg");
}

#[test]
fn submit_unlock_dialog_reports_wrong_pin_and_receiver_failures() {
    let vault = TempVaultDir::new("failures");
    let bin = sample_receiver_bin();
    seed_single_entry(
        &vault.path,
        "alpha",
        "123456",
        b"alpha-secret",
        &[bin.clone(), "alpha-arg".into()],
        &["prod"],
    );
    seed_single_entry(
        &vault.path,
        "beta",
        "123456",
        b"beta-secret",
        &[bin, "beta-arg".into()],
        &["prod"],
    );

    let mut state = VaultUiState::load(vault.path.clone()).expect("load vault state");
    let deliverer = MockDeliverer {
        fail_for_entry: Some("beta".into()),
        ..Default::default()
    };

    state.open_unlock_dialog(UnlockScope::All);
    if let ActiveDialog::Unlock { pin, .. } = &mut state.active_dialog {
        pin.push_str("000000");
    }
    let err = state
        .submit_unlock_dialog(&XorMockOuter, &deliverer)
        .expect_err("wrong PIN must fail");
    assert!(matches!(err, CoreError::AuthFailed(_)));
    assert!(matches!(state.active_dialog, ActiveDialog::Unlock { .. }));

    state.open_unlock_dialog(UnlockScope::All);
    if let ActiveDialog::Unlock { pin, .. } = &mut state.active_dialog {
        pin.push_str("123456");
    }
    let err = state
        .submit_unlock_dialog(&XorMockOuter, &deliverer)
        .expect_err("receiver failure must return error summary");
    assert!(matches!(err, CoreError::Io(_)));
    let report = state.unlock_report.as_ref().expect("unlock report set");
    assert_eq!(report.delivered_count(), 1);
    assert_eq!(report.failure_count(), 1);
    assert_eq!(
        state.status_banner.as_ref().map(|b| b.kind),
        Some(BannerKind::Error)
    );
}
