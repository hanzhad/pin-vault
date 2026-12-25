use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use eframe::egui;
use pin_vault_core::meta::{EntryFormat, EntryMetadata, DEFAULT_SECRET_KEY};
use pin_vault_core::model::{DecryptedRecord, SecretItem};
use pin_vault_core::storage::ensure_vault_dir;
use pin_vault_core::{CoreError, OuterLayer, SecretBytes};
use pin_vault_gui::app::ManagerApp;
use pin_vault_gui::state::{
    ActiveDialog, BannerKind, HomeTab, SecretDeliverer, VaultUiState, ViewedSecretState,
};
use pin_vault_gui::vault_watch::{
    capture_vault_snapshot, VaultFileStamp, VaultSnapshot, VaultWatcher, DEFAULT_WATCH_INTERVAL,
};
use zeroize::Zeroizing;

static NEXT_VAULT_ID: AtomicU64 = AtomicU64::new(1);

struct TempVault {
    dir: PathBuf,
}

impl TempVault {
    fn new(label: &str) -> Self {
        let id = NEXT_VAULT_ID.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock after epoch")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "pv-auto-refresh-{label}-{}-{id}-{nanos}",
            std::process::id()
        ));
        ensure_vault_dir(&dir).expect("create temp vault dir");
        Self { dir }
    }

    fn path(&self) -> &Path {
        &self.dir
    }

    fn write_entry(&self, name: &str, bin_bytes: &[u8], kind: &str, desc: &str, tags: &[&str]) {
        fs::write(self.dir.join(format!("{name}.bin")), bin_bytes).expect("write .bin");
        let meta = EntryMetadata::new_v2(
            false,
            Some(kind.to_string()),
            Some(desc.to_string()),
            tags.iter().map(|t| (*t).to_string()).collect(),
            None,
            None,
        )
        .expect("build entry metadata");
        let json = meta.to_json_bytes().expect("serialize metadata");
        fs::write(self.dir.join(format!("{name}.meta")), json).expect("write .meta");
    }

    fn remove_entry(&self, name: &str) {
        let _ = fs::remove_file(self.dir.join(format!("{name}.bin")));
        let _ = fs::remove_file(self.dir.join(format!("{name}.meta")));
    }
}

impl Drop for TempVault {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

struct NoopOuter;

impl OuterLayer for NoopOuter {
    fn wrap(&self, data: &[u8]) -> Result<Vec<u8>, CoreError> {
        Ok(data.to_vec())
    }

    fn unwrap(&self, data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
        Ok(Zeroizing::new(data.to_vec()))
    }

    fn layer_name(&self) -> &'static str {
        "noop"
    }
}

struct NoopDeliverer;

impl SecretDeliverer for NoopDeliverer {
    fn deliver(
        &self,
        _entry_name: &str,
        _argv: &[String],
        _secret: &SecretBytes,
    ) -> Result<(), CoreError> {
        Ok(())
    }
}

fn sample_viewed_secret(entry_name: &str, now: Instant) -> ViewedSecretState {
    let secret = SecretBytes::from_zeroizing(Zeroizing::new(b"top-secret-value".to_vec()))
        .expect("build secret bytes");
    let rec = DecryptedRecord {
        format: EntryFormat::PinVault4,
        secrets: vec![SecretItem {
            key: DEFAULT_SECRET_KEY.to_string(),
            value: secret,
            note: Zeroizing::new("viewed note".to_string()),
        }],
        receivers: Vec::new(),
        note: Zeroizing::new("entry note".to_string()),
    };
    ViewedSecretState::from_v3_record(entry_name.to_string(), rec, now)
}

fn raw_input_with_focus(focused: Option<bool>) -> egui::RawInput {
    let mut input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            egui::vec2(960.0, 620.0),
        )),
        ..Default::default()
    };
    input.viewports.insert(
        egui::ViewportId::ROOT,
        egui::ViewportInfo {
            focused,
            ..Default::default()
        },
    );
    input
}

fn wait_until<F: FnMut() -> bool>(timeout: Duration, mut predicate: F) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if predicate() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    predicate()
}

#[test]
fn capture_vault_snapshot_filters_entry_files_and_tracks_changes() {
    let vault = TempVault::new("snapshot-filter");
    vault.write_entry("alpha", b"bin-v1", "token", "Alpha entry", &["ci"]);
    fs::write(vault.path().join("update-check.json"), b"{\"tag\":\"v0.0.1\"}").unwrap();
    fs::write(vault.path().join("alpha.bin.tmp"), b"temp-data").unwrap();
    fs::write(vault.path().join("notes.txt"), b"ignored").unwrap();

    let snap_initial = capture_vault_snapshot(vault.path());
    let keys: Vec<&str> = snap_initial.files.keys().map(String::as_str).collect();
    assert_eq!(keys, vec!["alpha.bin", "alpha.meta"]);

    // Modifying unrelated files must not alter the snapshot.
    fs::write(
        vault.path().join("update-check.json"),
        b"{\"tag\":\"v9.9.9\",\"extra\":true}",
    )
    .unwrap();
    fs::write(vault.path().join("scratch.tmp"), b"more temp bytes").unwrap();
    assert_eq!(capture_vault_snapshot(vault.path()), snap_initial);

    // Adding a .bin file changes the snapshot.
    fs::write(vault.path().join("beta.bin"), b"beta-data").unwrap();
    let snap_added = capture_vault_snapshot(vault.path());
    assert_ne!(snap_added, snap_initial);
    assert!(snap_added.files.contains_key("beta.bin"));

    // Modifying an existing .meta file changes the snapshot.
    let updated_meta = EntryMetadata::new_v2(
        false,
        Some("token".to_string()),
        Some("Alpha entry with longer description".to_string()),
        vec!["ci".to_string(), "prod".to_string()],
        None,
        None,
    )
    .unwrap()
    .to_json_bytes()
    .unwrap();
    fs::write(vault.path().join("alpha.meta"), updated_meta).unwrap();
    let snap_modified = capture_vault_snapshot(vault.path());
    assert_ne!(snap_modified, snap_added);

    // Removing an entry file changes the snapshot.
    fs::remove_file(vault.path().join("beta.bin")).unwrap();
    let snap_removed = capture_vault_snapshot(vault.path());
    assert_ne!(snap_removed, snap_modified);
    assert!(!snap_removed.files.contains_key("beta.bin"));
}

#[test]
fn watcher_reloads_entries_and_meta_on_external_add_modify_delete() {
    let vault = TempVault::new("watcher-crud");
    vault.write_entry("alpha", b"alpha-bin-v1", "token", "v1", &["ci"]);

    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault state");
    assert_eq!(state.entries.len(), 1);
    assert_eq!(
        state
            .entry_meta
            .get("alpha")
            .and_then(|m| m.description.as_deref()),
        Some("v1")
    );

    state.start_vault_watcher_with_interval(Duration::from_millis(25), None);

    // External add.
    vault.write_entry("beta", b"beta-bin-v1", "key", "beta-desc", &["ops"]);
    assert!(
        wait_until(Duration::from_secs(2), || {
            state.tick(Instant::now());
            state.entries.iter().any(|e| e.name == "beta")
        }),
        "tick() did not reload externally added entry 'beta'"
    );
    assert_eq!(
        state
            .entry_meta
            .get("beta")
            .and_then(|m| m.description.as_deref()),
        Some("beta-desc")
    );

    // External modify (metadata description changed with different length).
    vault.write_entry(
        "alpha",
        b"alpha-bin-v1",
        "token",
        "v2-updated-description",
        &["ci", "prod"],
    );
    assert!(
        wait_until(Duration::from_secs(2), || {
            state.tick(Instant::now());
            state
                .entry_meta
                .get("alpha")
                .and_then(|m| m.description.as_deref())
                == Some("v2-updated-description")
        }),
        "tick() did not reload externally modified metadata for 'alpha'"
    );

    // External delete.
    vault.remove_entry("beta");
    assert!(
        wait_until(Duration::from_secs(2), || {
            state.tick(Instant::now());
            !state.entries.iter().any(|e| e.name == "beta")
                && !state.entry_meta.contains_key("beta")
        }),
        "tick() did not remove externally deleted entry 'beta'"
    );

    state.on_exit();
}

#[test]
fn apply_external_vault_snapshot_preserves_ui_state_and_selection() {
    let vault = TempVault::new("preserve-ui");
    vault.write_entry("alpha", b"alpha-bin", "token", "Alpha", &["ci"]);
    vault.write_entry("beta", b"beta-bin", "key", "Beta", &["ops"]);

    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault state");
    state.search_text = "alpha".to_string();
    state.tag_filter = Some("ci".to_string());
    state.kind_filter = Some("token".to_string());
    state.active_tab = HomeTab::Logins;
    state.selected_entry = Some("alpha".to_string());
    state.active_dialog = ActiveDialog::Repin {
        old_pin: Zeroizing::new("123456".to_string()),
        new_pin: Zeroizing::new("654321".to_string()),
        confirm_pin: Zeroizing::new("654321".to_string()),
        error: None,
    };

    let unchanged_snapshot = capture_vault_snapshot(vault.path());
    assert!(
        !state.apply_external_vault_snapshot(unchanged_snapshot),
        "unchanged snapshot should return false"
    );

    vault.write_entry("gamma", b"gamma-bin", "token", "Gamma", &["ci"]);
    let updated_snapshot = capture_vault_snapshot(vault.path());
    assert!(
        state.apply_external_vault_snapshot(updated_snapshot),
        "changed snapshot should trigger reload and return true"
    );

    assert!(state.entries.iter().any(|e| e.name == "gamma"));
    assert_eq!(state.search_text, "alpha");
    assert_eq!(state.tag_filter.as_deref(), Some("ci"));
    assert_eq!(state.kind_filter.as_deref(), Some("token"));
    assert_eq!(state.active_tab, HomeTab::Logins);
    assert_eq!(state.selected_entry.as_deref(), Some("alpha"));
    assert!(
        matches!(state.active_dialog, ActiveDialog::Repin { .. }),
        "active_dialog must be preserved across external reload"
    );
}

#[test]
fn viewed_secret_cleared_only_when_viewed_bin_changes_or_deletes() {
    let vault = TempVault::new("viewed-secret");
    vault.write_entry("alpha", b"alpha-bin-v1", "token", "Alpha", &["ci"]);
    vault.write_entry("beta", b"beta-bin-v1", "token", "Beta", &["ci"]);

    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault state");
    state.viewed_secret = Some(sample_viewed_secret("alpha", Instant::now()));

    // External change to another entry keeps viewed_secret intact.
    fs::write(vault.path().join("beta.bin"), b"beta-bin-v2-modified").unwrap();
    assert!(state.apply_external_vault_snapshot(capture_vault_snapshot(vault.path())));
    assert!(
        state.viewed_secret.is_some(),
        "changing another entry must not clear viewed_secret"
    );

    // External change to alpha.meta only keeps viewed_secret intact.
    let updated_meta = EntryMetadata::new_v2(
        false,
        Some("token".to_string()),
        Some("Alpha metadata updated".to_string()),
        vec!["ci".to_string()],
        None,
        None,
    )
    .unwrap()
    .to_json_bytes()
    .unwrap();
    fs::write(vault.path().join("alpha.meta"), updated_meta).unwrap();
    assert!(state.apply_external_vault_snapshot(capture_vault_snapshot(vault.path())));
    assert!(
        state.viewed_secret.is_some(),
        "changing only alpha.meta must not clear viewed_secret"
    );

    // External modification of alpha.bin clears viewed_secret.
    fs::write(vault.path().join("alpha.bin"), b"alpha-bin-v2-rotated-bytes").unwrap();
    assert!(state.apply_external_vault_snapshot(capture_vault_snapshot(vault.path())));
    assert!(
        state.viewed_secret.is_none(),
        "modifying alpha.bin must clear viewed_secret for alpha"
    );

    // External deletion of alpha.bin clears viewed_secret.
    state.viewed_secret = Some(sample_viewed_secret("alpha", Instant::now()));
    fs::remove_file(vault.path().join("alpha.bin")).unwrap();
    assert!(state.apply_external_vault_snapshot(capture_vault_snapshot(vault.path())));
    assert!(
        state.viewed_secret.is_none(),
        "deleting alpha.bin must clear viewed_secret for alpha"
    );
}

#[test]
fn render_manager_frame_syncs_on_focus_regain_without_watcher() {
    let vault = TempVault::new("focus-regain");
    vault.write_entry("alpha", b"alpha-bin", "token", "Alpha", &["ci"]);

    let state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault state");
    let mut app =
        ManagerApp::new_headless(state, Box::new(NoopOuter), Box::new(NoopDeliverer));
    let ctx = egui::Context::default();
    pin_vault_gui::kit::tokens::ensure_fonts_installed(&ctx);
    let now = Instant::now();

    // Initial unfocused frame (no background watcher started).
    let _ = ctx.run(raw_input_with_focus(Some(false)), |ctx| {
        let _ = app.render_manager_frame(ctx, now);
    });
    assert_eq!(app.state.entries.len(), 1);

    // External entry added while unfocused.
    vault.write_entry("omega", b"omega-bin", "token", "Omega", &["ops"]);

    // Focus stays false -> still not reloaded by focus transition.
    let _ = ctx.run(raw_input_with_focus(Some(false)), |ctx| {
        let _ = app.render_manager_frame(ctx, now);
    });
    assert!(
        !app.state.entries.iter().any(|e| e.name == "omega"),
        "unfocused frame should not trigger focus-regain sync"
    );

    // Focus transitions false -> true -> immediate sync_vault_if_changed().
    let _ = ctx.run(raw_input_with_focus(Some(true)), |ctx| {
        let _ = app.render_manager_frame(ctx, now);
    });
    assert!(
        app.state.entries.iter().any(|e| e.name == "omega"),
        "focus transition false -> true must reload external vault changes immediately"
    );
}

#[test]
fn dropping_watcher_and_on_exit_stop_cleanly_within_timeout() {
    assert_eq!(DEFAULT_WATCH_INTERVAL, Duration::from_millis(500));

    let vault = TempVault::new("clean-stop");
    vault.write_entry("alpha", b"alpha-bin", "token", "Alpha", &["ci"]);

    let initial = capture_vault_snapshot(vault.path());
    let watcher = VaultWatcher::spawn(
        vault.path().to_path_buf(),
        initial,
        Duration::from_secs(30),
        None,
    );
    assert!(watcher.poll_latest().is_none());

    let drop_start = Instant::now();
    drop(watcher);
    assert!(
        drop_start.elapsed() < Duration::from_secs(1),
        "dropping VaultWatcher must interrupt sleep and join promptly"
    );

    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault state");
    state.start_vault_watcher_with_interval(Duration::from_secs(30), None);
    let exit_start = Instant::now();
    state.on_exit();
    assert!(
        exit_start.elapsed() < Duration::from_secs(1),
        "VaultUiState::on_exit() must stop watcher promptly"
    );
}

#[test]
fn apply_external_vault_snapshot_returns_false_and_sets_error_on_refresh_failure() {
    let vault = TempVault::new("refresh-failure");
    vault.write_entry("alpha", b"alpha-bin-v1", "token", "Alpha", &["ci"]);

    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault state");
    state.viewed_secret = Some(sample_viewed_secret("alpha", Instant::now()));

    let mut differing_snapshot = VaultSnapshot::default();
    differing_snapshot.files.insert(
        "beta.bin".to_string(),
        VaultFileStamp {
            len: 8,
            modified: None,
        },
    );

    // Replace vault_dir with a regular file so MetaStore::list_entries fails cross-platform.
    fs::remove_dir_all(vault.path()).expect("remove temp vault dir");
    fs::write(vault.path(), b"not-a-directory").expect("write blocking file");

    let first_applied = state.apply_external_vault_snapshot(differing_snapshot.clone());
    let first_banner_kind = state.status_banner.as_ref().map(|b| b.kind);

    // Retry with the same differing snapshot while refresh is still failing.
    state.status_banner = None;
    let second_applied = state.apply_external_vault_snapshot(differing_snapshot.clone());
    let second_banner_kind = state.status_banner.as_ref().map(|b| b.kind);

    // Restore vault_dir as a valid directory containing the new entry before asserting.
    fs::remove_file(vault.path()).expect("remove blocking file");
    ensure_vault_dir(vault.path()).expect("restore temp vault dir");
    vault.write_entry("beta", b"beta-bin", "token", "Beta", &["ops"]);

    assert!(
        !first_applied,
        "apply_external_vault_snapshot must return false when refresh fails"
    );
    assert_eq!(
        first_banner_kind,
        Some(BannerKind::Error),
        "refresh failure must set an Error status banner"
    );
    assert!(
        !second_applied,
        "retrying the same differing snapshot after failure must still attempt refresh and fail"
    );
    assert_eq!(
        second_banner_kind,
        Some(BannerKind::Error),
        "retried refresh failure must set an Error status banner again (vault_snapshot was not advanced)"
    );

    // Once vault_dir is restored, the same differing snapshot must now apply and load 'beta'.
    assert!(
        state.apply_external_vault_snapshot(differing_snapshot),
        "differing snapshot must succeed after vault_dir is restored"
    );
    assert!(
        state.entries.iter().any(|e| e.name == "beta"),
        "restored vault reload must load entry 'beta'"
    );
}

