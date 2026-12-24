use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use pin_vault_core::meta::EntryFormat;
use pin_vault_gui::state::{
    VaultUiState, VerifiedReceiverDisplay, ViewedSecretState, SECRET_AUTO_CLEAR_DURATION,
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
        let path = std::env::temp_dir().join(format!("pv-s5c-{label}-{pid}-{seq}"));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp vault dir");
        Self { path }
    }
}

impl Drop for TempVaultDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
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

fn sample_viewed_secret(now: Instant, secret_utf8: Option<&str>) -> ViewedSecretState {
    let secret_len = secret_utf8.map_or(16, str::len);
    ViewedSecretState {
        entry_name: "api-token".to_string(),
        format: EntryFormat::PinVault4,
        secret_utf8: secret_utf8.map(|s| Zeroizing::new(s.to_string())),
        secret_len,
        secrets: Vec::new(),
        note: Zeroizing::new("rotation note".to_string()),
        receiver_count: 2,
        receiver_command: Zeroizing::new("/usr/bin/cat --flag".to_string()),
        verified_receivers: vec![VerifiedReceiverDisplay {
            target: "prod-eu".to_string(),
            tags: vec!["ci".to_string()],
            command: Zeroizing::new("/usr/bin/cat --eu".to_string()),
        }],
        revealed: false,
        expires_at: now + SECRET_AUTO_CLEAR_DURATION,
    }
}

#[test]
fn state_viewed_submodule_exists_without_renaming_state_rs() {
    let src_dir = crate_dir().join("src");
    let state_rs_path = src_dir.join("state.rs");
    let viewed_rs_path = src_dir.join("state").join("viewed.rs");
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
        viewed_rs_path.exists(),
        "expected submodule file to exist: {}",
        viewed_rs_path.display()
    );

    let state_src = fs::read_to_string(&state_rs_path).expect("read src/state.rs");
    let state_code = non_test_code(&state_src);
    let declares_viewed =
        state_code.contains("mod viewed;") || state_code.contains("pub mod viewed;");
    assert!(
        declares_viewed,
        "src/state.rs must declare the `viewed` submodule"
    );
}

#[test]
fn state_viewed_stays_under_diff_budget_line_cap() {
    let viewed_rs_path = crate_dir().join("src").join("state").join("viewed.rs");
    let viewed_src = fs::read_to_string(&viewed_rs_path).expect("read src/state/viewed.rs");
    let line_count = viewed_src.lines().count();
    assert!(
        line_count < 500,
        "src/state/viewed.rs must stay under 500 lines for diff-budget, got {line_count}"
    );
}

#[test]
fn viewed_secret_and_clipboard_helpers_live_only_in_state_viewed() {
    let src_dir = crate_dir().join("src");
    let state_src = fs::read_to_string(src_dir.join("state.rs")).expect("read src/state.rs");
    let viewed_src = fs::read_to_string(src_dir.join("state").join("viewed.rs"))
        .expect("read src/state/viewed.rs");

    let state_code = non_test_code(&state_src);
    let viewed_code = non_test_code(&viewed_src);

    let moved_defs = [
        "pub struct VerifiedReceiverDisplay",
        "pub struct ViewedSecretState",
        "pub fn remaining_secs",
        "pub fn clear_secrets",
        "pub fn toggle_reveal_secret",
        "pub fn copy_viewed_secret",
        "pub fn clear_viewed_secret",
        "fn request_clipboard_wipe",
        "pub fn take_clipboard_wipe_request",
        "pub fn wipe_clipboard_now",
        "pub fn clipboard_remaining_secs",
    ];

    for def in moved_defs {
        assert!(
            viewed_code.contains(def),
            "src/state/viewed.rs must define `{def}`"
        );
        assert!(
            !state_code.contains(def),
            "src/state.rs must not duplicate `{def}` after extraction"
        );
    }
}

#[test]
fn viewed_secret_clear_secrets_wipes_all_sensitive_fields() {
    let now = Instant::now();
    let mut view = sample_viewed_secret(now, Some("top-secret-value"));
    view.revealed = true;

    assert_eq!(
        view.remaining_secs(now),
        SECRET_AUTO_CLEAR_DURATION.as_secs()
    );
    assert_eq!(
        view.remaining_secs(now + SECRET_AUTO_CLEAR_DURATION + Duration::from_secs(5)),
        0
    );

    view.clear_secrets();
    assert!(view.secret_utf8.is_none());
    assert!(view.note.is_empty());
    assert!(view.receiver_command.is_empty());
    assert!(view.verified_receivers.is_empty());
    assert_eq!(view.receiver_count, 0);
    assert!(!view.revealed);
}

#[test]
fn toggle_reveal_copy_and_auto_clear_timers_work_identically() {
    let vault = TempVaultDir::new("timers");
    let mut state = VaultUiState::load(vault.path.clone()).expect("load vault state");
    let t0 = Instant::now();
    state.viewed_secret = Some(sample_viewed_secret(t0, Some("top-secret-value")));

    // Reveal at t0 + 5s resets the 30s deadline to t0 + 35s.
    let t5 = t0 + Duration::from_secs(5);
    state.toggle_reveal_secret(t5);
    let view = state.viewed_secret.as_ref().expect("viewed secret present");
    assert!(view.revealed);
    assert_eq!(view.expires_at, t5 + SECRET_AUTO_CLEAR_DURATION);

    // Toggle back to masked.
    state.toggle_reveal_secret(t5);
    assert!(
        !state
            .viewed_secret
            .as_ref()
            .expect("viewed secret present")
            .revealed
    );

    // Copy at t0 + 10s schedules clipboard wipe at t0 + 40s.
    let t10 = t0 + Duration::from_secs(10);
    assert_eq!(
        state.copy_viewed_secret(t10).as_deref(),
        Some("top-secret-value")
    );
    assert!(state.clipboard_dirty);
    assert_eq!(
        state.clipboard_remaining_secs(t10),
        Some(SECRET_AUTO_CLEAR_DURATION.as_secs())
    );
    assert!(!state.take_clipboard_wipe_request());

    // At t0 + 35s, viewed secret clears while clipboard waits until t0 + 40s.
    let t35 = t0 + Duration::from_secs(35);
    state.tick(t35);
    assert!(state.viewed_secret.is_none());
    assert!(state.clipboard_dirty);
    assert_eq!(state.clipboard_remaining_secs(t35), Some(5));

    // At t0 + 40s, clipboard auto-clear fires and requests a single OS wipe.
    let t40 = t0 + Duration::from_secs(40);
    state.tick(t40);
    assert!(!state.clipboard_dirty);
    assert_eq!(state.clipboard_remaining_secs(t40), None);
    assert!(state.take_clipboard_wipe_request());
    assert!(!state.take_clipboard_wipe_request());
    assert_eq!(state.clipboard_wipe_count, 1);
}

#[test]
fn copy_binary_secret_is_rejected_without_dirtying_clipboard() {
    let vault = TempVaultDir::new("binary-copy");
    let mut state = VaultUiState::load(vault.path.clone()).expect("load vault state");
    let now = Instant::now();
    state.viewed_secret = Some(sample_viewed_secret(now, None));

    assert_eq!(state.copy_viewed_secret(now), None);
    assert!(!state.clipboard_dirty);
    assert!(state.clipboard_clear_at.is_none());
    assert!(!state.take_clipboard_wipe_request());
}

#[test]
fn clear_viewed_secret_wipe_clipboard_now_and_on_exit_wipe_state() {
    let vault = TempVaultDir::new("explicit-wipe");
    let mut state = VaultUiState::load(vault.path.clone()).expect("load vault state");
    let now = Instant::now();

    state.viewed_secret = Some(sample_viewed_secret(now, Some("first-secret")));
    state.clear_viewed_secret();
    assert!(state.viewed_secret.is_none());
    assert!(!state.clipboard_dirty);

    state.viewed_secret = Some(sample_viewed_secret(now, Some("second-secret")));
    assert_eq!(
        state.copy_viewed_secret(now).as_deref(),
        Some("second-secret")
    );
    assert!(state.clipboard_dirty);
    state.wipe_clipboard_now();
    assert!(state.viewed_secret.is_none());
    assert!(!state.clipboard_dirty);
    assert!(state.clipboard_clear_at.is_none());
    assert!(state.take_clipboard_wipe_request());
    assert_eq!(state.clipboard_wipe_count, 1);

    state.viewed_secret = Some(sample_viewed_secret(now, Some("third-secret")));
    assert_eq!(
        state.copy_viewed_secret(now).as_deref(),
        Some("third-secret")
    );
    assert!(state.clipboard_dirty);
    state.on_exit();
    assert!(state.viewed_secret.is_none());
    assert!(!state.clipboard_dirty);
    assert!(state.take_clipboard_wipe_request());
    assert_eq!(state.clipboard_wipe_count, 2);
}
