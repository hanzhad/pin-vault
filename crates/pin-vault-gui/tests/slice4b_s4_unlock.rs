use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;
use pin_vault_core::meta::EntryMetadata;
use pin_vault_core::storage::{encrypt_and_store_entry_receivers, ensure_vault_dir};
use pin_vault_core::{CoreError, OuterLayer, PinBuffer, ReceiverSpec, SecretBytes};
use pin_vault_gui::app::{FrameLayoutReport, ManagerApp};
use pin_vault_gui::state::{
    ActiveDialog, CoreSecretDeliverer, SecretDeliverer, ThemePreference, UnlockScope, VaultUiState,
};
use zeroize::Zeroizing;

static NEXT_VAULT_ID: AtomicU64 = AtomicU64::new(1);

struct TempVault {
    dir: PathBuf,
}

impl TempVault {
    fn new(label: &str) -> Self {
        let id = NEXT_VAULT_ID.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "pv-s4b-s4u-{label}-{}-{id}-{nanos}",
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

struct MockOuter;

impl OuterLayer for MockOuter {
    fn wrap(&self, data: &[u8]) -> Result<Vec<u8>, CoreError> {
        Ok(data.to_vec())
    }

    fn unwrap(&self, data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
        Ok(Zeroizing::new(data.to_vec()))
    }

    fn layer_name(&self) -> &'static str {
        "MockOuter"
    }
}

struct GateUnwrapOuter {
    gate: Arc<(Mutex<bool>, Condvar)>,
}

impl GateUnwrapOuter {
    fn new() -> (Self, Arc<(Mutex<bool>, Condvar)>) {
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        (Self { gate: Arc::clone(&gate) }, gate)
    }
}

impl OuterLayer for GateUnwrapOuter {
    fn wrap(&self, data: &[u8]) -> Result<Vec<u8>, CoreError> {
        Ok(data.to_vec())
    }

    fn unwrap(&self, data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
        let (lock, cv) = &*self.gate;
        let mut ready = lock.lock().unwrap();
        while !*ready {
            ready = cv.wait(ready).unwrap();
        }
        Ok(Zeroizing::new(data.to_vec()))
    }

    fn layer_name(&self) -> &'static str {
        "GateUnwrapOuter"
    }
}

fn release_gate(gate: &Arc<(Mutex<bool>, Condvar)>) {
    let (lock, cv) = &**gate;
    let mut ready = lock.lock().unwrap();
    *ready = true;
    cv.notify_all();
}

fn ok_receiver_argv(msg: &str) -> Vec<String> {
    #[cfg(windows)]
    {
        vec!["cmd.exe".into(), "/C".into(), format!("more >NUL & echo {msg}")]
    }
    #[cfg(not(windows))]
    {
        vec!["/bin/sh".into(), "-c".into(), format!("cat >/dev/null; echo {msg}")]
    }
}

fn fail_receiver_argv(msg: &str) -> Vec<String> {
    #[cfg(windows)]
    {
        vec!["cmd.exe".into(), "/C".into(), format!("more >NUL & echo {msg} 1>&2 & exit 1")]
    }
    #[cfg(not(windows))]
    {
        vec!["/bin/sh".into(), "-c".into(), format!("cat >/dev/null; echo {msg} >&2; exit 1")]
    }
}

fn run_frame(
    ctx: &egui::Context,
    app: &mut ManagerApp,
    width: f32,
    height: f32,
    events: Vec<egui::Event>,
    now: Instant,
) -> FrameLayoutReport {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height))),
        events,
        ..Default::default()
    };
    let mut report = FrameLayoutReport::default();
    let _ = ctx.run(raw, |ctx| {
        report = app.render_manager_frame(ctx, now);
    });
    report
}

fn seed_two_receiver_entry(vault: &Path, name: &str, pin_str: &str, fail_second: bool) {
    let pin = PinBuffer::from_string(pin_str.into());
    let secret = SecretBytes::from_zeroizing(Zeroizing::new(b"tok-secret-123".to_vec())).unwrap();
    let r1 = ReceiverSpec::new("svc-a".into(), ok_receiver_argv("ok-a"), vec!["ci".into()]).unwrap();
    let r2_argv = if fail_second {
        fail_receiver_argv("err-b")
    } else {
        ok_receiver_argv("ok-b")
    };
    let r2 = ReceiverSpec::new("svc-b".into(), r2_argv, vec!["ops".into()]).unwrap();
    let meta = EntryMetadata::new_v2(
        true,
        Some("token".into()),
        Some("Multi-receiver token".into()),
        vec!["prod".into()],
        None,
        None,
    )
    .unwrap();
    encrypt_and_store_entry_receivers(
        vault,
        name,
        &pin,
        &[r1, r2],
        &secret,
        "",
        &meta,
        &MockOuter,
    )
    .unwrap();
}

#[test]
fn s4_async_unlock_failure_auto_expands_output_blocks_escape_and_clears_on_close() {
    let vault = TempVault::new("unlock-fail");
    seed_two_receiver_entry(vault.path(), "github-pat", "123456", true);

    let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    let (gate_outer, gate) = GateUnwrapOuter::new();
    state.set_async_outer(Arc::new(gate_outer));
    state.open_unlock_dialog(UnlockScope::All);
    if let ActiveDialog::Unlock { ref mut pin, .. } = state.active_dialog {
        *pin = Zeroizing::new("123456".into());
    }

    let mut app = ManagerApp::new_headless(state, Box::new(MockOuter), Box::new(CoreSecretDeliverer));
    let ctx = egui::Context::default();
    pin_vault_gui::kit::tokens::ensure_fonts_installed(&ctx);
    let now = Instant::now();

    assert!(app.state.start_unlock_async(Some(ctx.clone())));
    assert!(app.state.is_dialog_busy());

    let esc = vec![egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }];
    let busy_rep = run_frame(&ctx, &mut app, 960.0, 680.0, esc, now);
    assert!(matches!(app.state.active_dialog, ActiveDialog::Unlock { .. }));
    assert!(busy_rep.clipped_or_empty_controls.is_empty());

    release_gate(&gate);
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.state.is_dialog_busy() && Instant::now() < deadline {
        let _ = run_frame(&ctx, &mut app, 960.0, 680.0, Vec::new(), now);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!app.state.is_dialog_busy());
    assert!(app.state.unlock_live.output_expanded);
    assert!(!app.state.unlock_live.output.lines().is_empty());
    let summary = app.state.unlock_live.summary.as_ref().expect("summary present");
    assert_eq!(summary.failed_count(), 1);
    assert_eq!(summary.outcomes[0].receivers.len(), 2);

    let summary_rep = run_frame(&ctx, &mut app, 960.0, 680.0, Vec::new(), now);
    assert!(summary_rep.clipped_or_empty_controls.is_empty());

    app.state.close_dialog();
    assert!(app.state.unlock_live.output.lines().is_empty());
    assert!(app.state.unlock_live.summary.is_none());
}

#[test]
fn s4_async_unlock_target_filter_collapses_output_on_success() {
    let vault = TempVault::new("unlock-target");
    seed_two_receiver_entry(vault.path(), "github-pat", "123456", false);

    let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    state.set_async_outer(Arc::new(MockOuter));
    state.open_unlock_dialog(UnlockScope::EntryTarget {
        entry: "github-pat".into(),
        target: "svc-b".into(),
    });
    if let ActiveDialog::Unlock { ref mut pin, .. } = state.active_dialog {
        *pin = Zeroizing::new("123456".into());
    }

    assert!(state.start_unlock_async(None));
    let deadline = Instant::now() + Duration::from_secs(10);
    while state.is_dialog_busy() && Instant::now() < deadline {
        state.poll_dialog_worker();
        std::thread::sleep(Duration::from_millis(5));
    }
    let summary = state.unlock_live.summary.as_ref().expect("summary present");
    assert_eq!(summary.delivered_count(), 1);
    assert_eq!(summary.failed_count(), 0);
    assert_eq!(summary.outcomes[0].receivers.len(), 1);
    assert_eq!(summary.outcomes[0].receivers[0].target, "svc-b");
    assert!(!state.unlock_live.output_expanded);
}

#[test]
fn s4_unlock_wrong_pin_preserves_submit_and_renders_clean_across_themes() {
    let vault = TempVault::new("unlock-wrong-pin");
    seed_two_receiver_entry(vault.path(), "github-pat", "123456", false);

    let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    state.set_async_outer(Arc::new(MockOuter));
    state.open_unlock_dialog(UnlockScope::Selected("github-pat".into()));
    if let ActiveDialog::Unlock { ref mut pin, .. } = state.active_dialog {
        *pin = Zeroizing::new("wrong-pin".into());
    }
    assert!(state.start_unlock_async(None));
    let deadline = Instant::now() + Duration::from_secs(10);
    while state.is_dialog_busy() && Instant::now() < deadline {
        state.poll_dialog_worker();
        std::thread::sleep(Duration::from_millis(5));
    }
    if let ActiveDialog::Unlock { ref error, .. } = state.active_dialog {
        assert!(error.is_some());
    } else {
        panic!("Unlock dialog must stay open on wrong PIN");
    }

    let mut app = ManagerApp::new_headless(state, Box::new(MockOuter), Box::new(CoreSecretDeliverer));
    let ctx = egui::Context::default();
    pin_vault_gui::kit::tokens::ensure_fonts_installed(&ctx);
    let now = Instant::now();
    for theme in [ThemePreference::Light, ThemePreference::Dark] {
        app.state.theme = theme;
        for (w, h) in [(700.0, 520.0), (1280.0, 800.0)] {
            let _ = run_frame(&ctx, &mut app, w, h, Vec::new(), now);
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, h))),
                ..Default::default()
            };
            let mut rep = FrameLayoutReport::default();
            let out = ctx.run(raw, |ctx| {
                rep = app.render_manager_frame(ctx, now);
            });
            assert_eq!(rep.modal_rects.len(), 1);
            fn has_text(shape: &egui::Shape, needle: &str) -> bool {
                match shape {
                    egui::Shape::Vec(v) => v.iter().any(|s| has_text(s, needle)),
                    egui::Shape::Text(t) => t.galley.text().trim() == needle,
                    _ => false,
                }
            }
            assert!(out.shapes.iter().any(|cs| has_text(&cs.shape, "Unlock & deliver") || has_text(&cs.shape, "Unlock")));
            assert!(
                rep.clipped_or_empty_controls.is_empty(),
                "S4 Unlock clipped at {theme:?} {w}x{h}: {:?}",
                rep.clipped_or_empty_controls
            );
        }
    }
}

type DeliveryCall = (String, Vec<String>);

#[derive(Default, Clone)]
struct RecordingDeliverer {
    calls: Arc<Mutex<Vec<DeliveryCall>>>,
}

impl SecretDeliverer for RecordingDeliverer {
    fn deliver(&self, entry_name: &str, argv: &[String], _secret: &SecretBytes) -> Result<(), CoreError> {
        self.calls.lock().unwrap().push((entry_name.to_string(), argv.to_vec()));
        Ok(())
    }
}

#[test]
fn s4_sync_unlock_filters_receivers_by_target_and_rejects_empty_target() {
    let vault = TempVault::new("sync-target");
    seed_two_receiver_entry(vault.path(), "github-pat", "123456", false);

    let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    let deliverer = RecordingDeliverer::default();

    // Empty ByTarget input must be rejected.
    state.open_unlock_dialog(UnlockScope::ByTarget);
    if let ActiveDialog::Unlock { ref mut pin, .. } = state.active_dialog {
        *pin = Zeroizing::new("123456".into());
    }
    assert!(state.submit_unlock_dialog(&MockOuter, &deliverer).is_err());
    assert!(deliverer.calls.lock().unwrap().is_empty());

    // EntryTarget delivers only to svc-b.
    state.open_unlock_dialog(UnlockScope::EntryTarget {
        entry: "github-pat".into(),
        target: "svc-b".into(),
    });
    if let ActiveDialog::Unlock { ref mut pin, .. } = state.active_dialog {
        *pin = Zeroizing::new("123456".into());
    }
    state.submit_unlock_dialog(&MockOuter, &deliverer).unwrap();
    let calls = deliverer.calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].1.iter().any(|a| a.contains("ok-b")));

    // ByTarget delivers only to svc-b.
    deliverer.calls.lock().unwrap().clear();
    state.open_unlock_dialog(UnlockScope::ByTarget);
    state.unlock_live.target_input = "svc-b".into();
    if let ActiveDialog::Unlock { ref mut pin, .. } = state.active_dialog {
        *pin = Zeroizing::new("123456".into());
    }
    state.submit_unlock_dialog(&MockOuter, &deliverer).unwrap();
    let calls2 = deliverer.calls.lock().unwrap().clone();
    assert_eq!(calls2.len(), 1);
    assert!(calls2[0].1.iter().any(|a| a.contains("ok-b")));
}
