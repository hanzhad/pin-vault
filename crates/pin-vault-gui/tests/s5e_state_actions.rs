use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use pin_vault_core::storage::ensure_vault_dir;
use pin_vault_core::{CoreError, OuterLayer};
use pin_vault_gui::state::{
    ActiveDialog, AddEntryForm, BannerKind, DialogStep, VaultUiState,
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
        let path = std::env::temp_dir().join(format!("pv-s5e-{label}-{pid}-{seq}"));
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

fn wait_for_dialog_worker(state: &mut VaultUiState, now: Instant) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while state.is_dialog_busy() {
        assert!(
            Instant::now() < deadline,
            "dialog worker did not finish before timeout"
        );
        state.poll_dialog_worker_at(now);
        if state.is_dialog_busy() {
            thread::sleep(Duration::from_millis(10));
        }
    }
}

const ACTION_METHOD_SIGNATURES: &[&str] = &[
    "pub fn is_dialog_busy(",
    "pub fn dialog_busy_message(",
    "pub fn start_add_entry_async(",
    "pub fn start_update_entry_async(",
    "fn record_add_error(",
    "fn record_update_error(",
    "pub fn start_reveal_async(",
    "pub fn start_delete_async(",
    "pub fn start_repin_async(",
    "pub fn poll_dialog_worker(",
    "pub fn poll_dialog_worker_at(",
];

#[test]
fn state_actions_submodule_exists_and_is_declared_from_state_rs() {
    let state_rs_path = crate_dir().join("src/state.rs");
    let state_mod_path = crate_dir().join("src/state/mod.rs");
    let actions_rs_path = crate_dir().join("src/state/actions.rs");

    assert!(
        state_rs_path.is_file(),
        "crates/pin-vault-gui/src/state.rs must stay in place"
    );
    assert!(
        !state_mod_path.exists(),
        "crates/pin-vault-gui/src/state.rs must not be renamed to state/mod.rs"
    );
    assert!(
        actions_rs_path.is_file(),
        "crates/pin-vault-gui/src/state/actions.rs must exist"
    );

    let state_rs = fs::read_to_string(&state_rs_path).expect("read state.rs");
    let code = non_test_code(&state_rs);
    assert!(
        code.contains("#[path = \"state/actions.rs\"]"),
        "state.rs must declare #[path = \"state/actions.rs\"]"
    );
    assert!(
        code.contains("mod actions;"),
        "state.rs must declare mod actions;"
    );
}

#[test]
fn action_methods_live_in_state_actions_and_are_not_duplicated_in_state_rs() {
    let state_rs_path = crate_dir().join("src/state.rs");
    let actions_rs_path = crate_dir().join("src/state/actions.rs");

    let state_rs = fs::read_to_string(&state_rs_path).expect("read state.rs");
    let actions_rs = fs::read_to_string(&actions_rs_path).expect("read state/actions.rs");

    let state_code = non_test_code(&state_rs);
    let actions_code = non_test_code(&actions_rs);

    for sig in ACTION_METHOD_SIGNATURES {
        assert!(
            actions_code.contains(sig),
            "expected `{sig}` in crates/pin-vault-gui/src/state/actions.rs"
        );
        assert!(
            !state_code.contains(sig),
            "method `{sig}` must not be duplicated in crates/pin-vault-gui/src/state.rs"
        );
    }
}

#[test]
fn state_actions_stays_within_diff_budget_line_limit() {
    let actions_rs_path = crate_dir().join("src/state/actions.rs");
    let actions_rs = fs::read_to_string(&actions_rs_path).expect("read state/actions.rs");
    let line_count = actions_rs.lines().count();
    assert!(
        line_count < 500,
        "crates/pin-vault-gui/src/state/actions.rs has {line_count} lines; must stay under 500 lines for diff-budget"
    );
}

#[test]
fn async_actions_return_false_without_outer_and_report_idle_state() {
    let vault = TempVaultDir::new("no-outer");
    let mut state = VaultUiState::load(vault.path.clone()).expect("load vault state");

    assert!(!state.is_dialog_busy());
    assert_eq!(state.dialog_busy_message(), None);

    state.open_add_dialog();
    assert!(!state.start_add_entry_async(None));
    assert!(!state.is_dialog_busy());

    state.open_update_dialog();
    assert!(!state.start_update_entry_async(None));
    assert!(!state.is_dialog_busy());

    state.open_view_secret_prompt();
    assert!(!state.start_reveal_async(None));
    assert!(!state.is_dialog_busy());

    state.open_remove_dialog();
    assert!(!state.start_delete_async(None));
    assert!(!state.is_dialog_busy());

    state.open_repin_dialog();
    assert!(!state.start_repin_async(None));
    assert!(!state.is_dialog_busy());

    // Polling when idle is a safe no-op.
    state.poll_dialog_worker();
    assert!(!state.is_dialog_busy());
}

#[test]
fn async_action_validation_rejects_invalid_pin_and_unconfirmed_delete() {
    let vault = TempVaultDir::new("validation");
    let mut state = VaultUiState::load(vault.path.clone()).expect("load vault state");
    state.set_async_outer(Arc::new(XorMockOuter));

    // Add entry with mismatched confirmation PIN on empty vault.
    let mut form = AddEntryForm::new();
    form.step = DialogStep::Pin;
    form.name = "api-token".into();
    form.secret.push_str("super-secret-value");
    form.pin.push_str("123456");
    form.confirm_pin.push_str("654321");
    state.active_dialog = ActiveDialog::AddEntry(form);
    assert!(!state.start_add_entry_async(None));
    match &state.active_dialog {
        ActiveDialog::AddEntry(f) => {
            assert!(f.error.is_some());
            assert!(f.field_errors.confirm_pin.is_some());
            assert!(f.pin.is_empty());
            assert!(f.confirm_pin.is_empty());
        }
        _ => panic!("expected AddEntry dialog"),
    }

    // Add entry with short PIN on empty vault.
    let mut form = AddEntryForm::new();
    form.step = DialogStep::Pin;
    form.name = "api-token".into();
    form.secret.push_str("super-secret-value");
    form.pin.push_str("123");
    form.confirm_pin.push_str("123");
    state.active_dialog = ActiveDialog::AddEntry(form);
    assert!(!state.start_add_entry_async(None));
    match &state.active_dialog {
        ActiveDialog::AddEntry(f) => {
            assert!(f.error.is_some());
            assert!(f.field_errors.pin.is_some());
        }
        _ => panic!("expected AddEntry dialog"),
    }

    // Reveal with empty PIN.
    state.active_dialog = ActiveDialog::ViewSecretPrompt {
        entry_name: "api-token".into(),
        pin: Zeroizing::new(String::new()),
        error: None,
    };
    assert!(!state.start_reveal_async(None));
    match &state.active_dialog {
        ActiveDialog::ViewSecretPrompt { error, .. } => {
            assert_eq!(error.as_deref(), Some("Enter a PIN."));
        }
        _ => panic!("expected ViewSecretPrompt dialog"),
    }

    // Delete without confirmation checkbox.
    state.active_dialog = ActiveDialog::RemoveEntry {
        entry_name: "api-token".into(),
        step: DialogStep::Pin,
        pin: Zeroizing::new("123456".into()),
        confirmed: false,
        error: None,
    };
    assert!(!state.start_delete_async(None));
    match &state.active_dialog {
        ActiveDialog::RemoveEntry { error, .. } => {
            assert_eq!(
                error.as_deref(),
                Some("Check confirmation before removing this entry.")
            );
        }
        _ => panic!("expected RemoveEntry dialog"),
    }

    // Repin with empty current PIN.
    state.active_dialog = ActiveDialog::Repin {
        old_pin: Zeroizing::new(String::new()),
        new_pin: Zeroizing::new("654321".into()),
        confirm_pin: Zeroizing::new("654321".into()),
        error: None,
    };
    assert!(!state.start_repin_async(None));
    match &state.active_dialog {
        ActiveDialog::Repin { error, .. } => {
            assert_eq!(error.as_deref(), Some("Enter the current vault PIN."));
        }
        _ => panic!("expected Repin dialog"),
    }
}

#[test]
fn async_add_reveal_update_repin_delete_round_trip_succeeds() {
    let vault = TempVaultDir::new("round-trip");
    let mut state = VaultUiState::load(vault.path.clone()).expect("load vault state");
    state.set_async_outer(Arc::new(XorMockOuter));
    let now = Instant::now();

    // 1. Add entry.
    let mut form = AddEntryForm::new();
    form.step = DialogStep::Pin;
    form.name = "svc-key".into();
    form.secret.push_str("initial-secret");
    form.note.push_str("first note");
    form.pin.push_str("123456");
    form.confirm_pin.push_str("123456");
    state.active_dialog = ActiveDialog::AddEntry(form);
    assert!(state.start_add_entry_async(None));
    assert!(state.is_dialog_busy());
    assert_eq!(state.dialog_busy_message(), Some("Encrypting svc-key..."));
    wait_for_dialog_worker(&mut state, now);

    assert!(matches!(state.active_dialog, ActiveDialog::None));
    assert_eq!(state.selected_entry.as_deref(), Some("svc-key"));
    assert_eq!(state.entries.len(), 1);
    assert_eq!(
        state.status_banner.as_ref().map(|b| b.kind),
        Some(BannerKind::Success)
    );

    // 2. Reveal entry.
    state.open_view_secret_prompt();
    if let ActiveDialog::ViewSecretPrompt { pin, .. } = &mut state.active_dialog {
        pin.push_str("123456");
    }
    assert!(state.start_reveal_async(None));
    assert_eq!(state.dialog_busy_message(), Some("Decrypting svc-key..."));
    wait_for_dialog_worker(&mut state, now);

    assert!(matches!(state.active_dialog, ActiveDialog::None));
    let viewed = state.viewed_secret.as_ref().expect("viewed secret set");
    assert_eq!(viewed.entry_name, "svc-key");
    assert_eq!(
        state.status_banner.as_ref().map(|b| b.kind),
        Some(BannerKind::Info)
    );

    // 3. Update entry.
    state.open_update_dialog();
    if let ActiveDialog::UpdateEntry(form) = &mut state.active_dialog {
        form.step = DialogStep::Pin;
        form.replace_secret = true;
        form.secret.push_str("rotated-secret");
        form.pin.push_str("123456");
    }
    assert!(state.start_update_entry_async(None));
    assert_eq!(state.dialog_busy_message(), Some("Updating svc-key..."));
    wait_for_dialog_worker(&mut state, now);

    assert!(matches!(state.active_dialog, ActiveDialog::None));
    assert_eq!(state.selected_entry.as_deref(), Some("svc-key"));
    assert_eq!(
        state.status_banner.as_ref().map(|b| b.kind),
        Some(BannerKind::Success)
    );

    // 4. Repin vault.
    state.open_repin_dialog();
    if let ActiveDialog::Repin {
        old_pin,
        new_pin,
        confirm_pin,
        ..
    } = &mut state.active_dialog
    {
        old_pin.push_str("123456");
        new_pin.push_str("654321");
        confirm_pin.push_str("654321");
    }
    assert!(state.start_repin_async(None));
    assert_eq!(
        state.dialog_busy_message(),
        Some("Re-encrypting vault entries...")
    );
    wait_for_dialog_worker(&mut state, now);

    assert!(matches!(state.active_dialog, ActiveDialog::None));
    assert_eq!(
        state.status_banner.as_ref().map(|b| b.message.as_str()),
        Some("Re-encrypted 1 entry(s) with the new PIN.")
    );

    // 5. Delete entry using new PIN.
    state.open_remove_dialog();
    if let ActiveDialog::RemoveEntry {
        step,
        pin,
        confirmed,
        ..
    } = &mut state.active_dialog
    {
        *step = DialogStep::Pin;
        *confirmed = true;
        pin.push_str("654321");
    }
    assert!(state.start_delete_async(None));
    assert_eq!(state.dialog_busy_message(), Some("Deleting svc-key..."));
    wait_for_dialog_worker(&mut state, now);

    assert!(matches!(state.active_dialog, ActiveDialog::None));
    assert!(state.viewed_secret.is_none());
    assert!(state.entries.is_empty());
    assert_eq!(
        state.status_banner.as_ref().map(|b| b.message.as_str()),
        Some("Removed entry 'svc-key'.")
    );
}
