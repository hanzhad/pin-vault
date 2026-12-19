use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;
use pin_vault_core::meta::EntryMetadata;
use pin_vault_core::storage::{decrypt_entry, encrypt_and_store_entry_receivers, ensure_vault_dir};
use pin_vault_core::{CoreError, OuterLayer, PinBuffer, SecretBytes};
use pin_vault_gui::app::{FrameLayoutReport, ManagerApp};
use pin_vault_gui::state::{
    ActiveDialog, CoreSecretDeliverer, ThemePreference, VaultUiState,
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
            "pv-s4b-m-{label}-{}-{id}-{nanos}",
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

fn seed_entry(vault: &Path, name: &str, pin_str: &str) {
    let pin = PinBuffer::from_string(pin_str.into());
    let secret = SecretBytes::from_zeroizing(Zeroizing::new(b"secret-val-42".to_vec())).unwrap();
    let meta = EntryMetadata::new_v2(
        false,
        Some("token".into()),
        Some("Demo token".into()),
        vec!["ci".into()],
        None,
        None,
    )
    .unwrap();
    encrypt_and_store_entry_receivers(vault, name, &pin, &[], &secret, "note", &meta, &MockOuter)
        .unwrap();
}

fn find_text_center(shapes: &[egui::epaint::ClippedShape], needle: &str) -> Option<egui::Pos2> {
    fn walk(shape: &egui::Shape, needle: &str) -> Option<egui::Pos2> {
        match shape {
            egui::Shape::Vec(v) => v.iter().find_map(|s| walk(s, needle)),
            egui::Shape::Text(t) if t.galley.text().trim() == needle => {
                Some(t.visual_bounding_rect().center())
            }
            _ => None,
        }
    }
    shapes.iter().find_map(|cs| walk(&cs.shape, needle))
}

fn run_frame_with_out(
    ctx: &egui::Context,
    app: &mut ManagerApp,
    width: f32,
    height: f32,
    events: Vec<egui::Event>,
    now: Instant,
) -> (FrameLayoutReport, egui::FullOutput) {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height))),
        events,
        ..Default::default()
    };
    let mut report = FrameLayoutReport::default();
    let out = ctx.run(raw, |ctx| {
        report = app.render_manager_frame(ctx, now);
    });
    (report, out)
}

fn run_frame(
    ctx: &egui::Context,
    app: &mut ManagerApp,
    width: f32,
    height: f32,
    events: Vec<egui::Event>,
    now: Instant,
) -> FrameLayoutReport {
    run_frame_with_out(ctx, app, width, height, events, now).0
}

fn click_control(ctx: &egui::Context, app: &mut ManagerApp, label: &str, now: Instant) {
    let _ = run_frame_with_out(ctx, app, 960.0, 820.0, Vec::new(), now);
    let (_, out) = run_frame_with_out(ctx, app, 960.0, 820.0, Vec::new(), now);
    let pos = find_text_center(&out.shapes, label)
        .unwrap_or_else(|| panic!("control {label} not found"));
    let down = vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
    ];
    let _ = run_frame(ctx, app, 960.0, 820.0, down, now);
    let up = vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
    ];
    let _ = run_frame(ctx, app, 960.0, 820.0, up, now);
}

fn press_escape() -> Vec<egui::Event> {
    vec![egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }]
}

#[test]
fn s4_reveal_pin_async_blocks_escape_and_opens_viewed_secret() {
    let vault = TempVault::new("reveal");
    seed_entry(vault.path(), "api-key", "123456");

    let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    let (gate_outer, gate) = GateUnwrapOuter::new();
    state.set_async_outer(Arc::new(gate_outer));
    state.select_entry(Some("api-key".into()));
    state.open_view_secret_prompt();
    if let ActiveDialog::ViewSecretPrompt { ref mut pin, .. } = state.active_dialog {
        *pin = Zeroizing::new("123456".into());
    }

    let mut app = ManagerApp::new_headless(state, Box::new(MockOuter), Box::new(CoreSecretDeliverer));
    let ctx = egui::Context::default();
    pin_vault_gui::kit::tokens::ensure_fonts_installed(&ctx);
    let now = Instant::now();

    let _ = run_frame(&ctx, &mut app, 960.0, 680.0, Vec::new(), now);
    click_control(&ctx, &mut app, "Decrypt", now);
    assert!(app.state.is_dialog_busy());

    let busy_rep = run_frame(&ctx, &mut app, 960.0, 680.0, press_escape(), now);
    assert!(matches!(app.state.active_dialog, ActiveDialog::ViewSecretPrompt { .. }));
    assert!(busy_rep.clipped_or_empty_controls.is_empty());

    release_gate(&gate);
    let deadline = Instant::now() + Duration::from_secs(30);
    while app.state.is_dialog_busy() && Instant::now() < deadline {
        let _ = run_frame(&ctx, &mut app, 960.0, 680.0, Vec::new(), now);
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(!app.state.is_dialog_busy());
    assert!(matches!(app.state.active_dialog, ActiveDialog::None));
    assert!(app.state.viewed_secret.is_some());
}

#[test]
fn s4c_delete_entry_async_blocks_escape_and_removes_entry() {
    let vault = TempVault::new("delete");
    seed_entry(vault.path(), "old-token", "123456");

    let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    let (gate_outer, gate) = GateUnwrapOuter::new();
    state.set_async_outer(Arc::new(gate_outer));
    state.select_entry(Some("old-token".into()));
    state.open_remove_dialog();
    if let ActiveDialog::RemoveEntry { ref mut confirmed, .. } = state.active_dialog {
        *confirmed = true;
    }
    state.advance_remove_entry().unwrap();
    if let ActiveDialog::RemoveEntry { ref mut pin, .. } = state.active_dialog {
        *pin = Zeroizing::new("123456".into());
    }

    let mut app = ManagerApp::new_headless(state, Box::new(MockOuter), Box::new(CoreSecretDeliverer));
    let ctx = egui::Context::default();
    pin_vault_gui::kit::tokens::ensure_fonts_installed(&ctx);
    let now = Instant::now();

    let _ = run_frame(&ctx, &mut app, 960.0, 680.0, Vec::new(), now);
    click_control(&ctx, &mut app, "Delete permanently", now);
    assert!(app.state.is_dialog_busy());

    let _ = run_frame(&ctx, &mut app, 960.0, 680.0, press_escape(), now);
    assert!(matches!(app.state.active_dialog, ActiveDialog::RemoveEntry { .. }));

    release_gate(&gate);
    let deadline = Instant::now() + Duration::from_secs(30);
    while app.state.is_dialog_busy() && Instant::now() < deadline {
        let _ = run_frame(&ctx, &mut app, 960.0, 680.0, Vec::new(), now);
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(!app.state.is_dialog_busy());
    assert!(matches!(app.state.active_dialog, ActiveDialog::None));
    assert!(app.state.entries.is_empty());
}

#[test]
fn s4d_repin_async_validates_min_pin_blocks_escape_and_reencrypts() {
    let vault = TempVault::new("repin");
    seed_entry(vault.path(), "vault-key", "123456");

    let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    let (gate_outer, gate) = GateUnwrapOuter::new();
    state.set_async_outer(Arc::new(gate_outer));
    state.open_repin_dialog();

    // Short new PIN must fail validation before spawning worker.
    if let ActiveDialog::Repin { ref mut old_pin, ref mut new_pin, ref mut confirm_pin, .. } = state.active_dialog {
        *old_pin = Zeroizing::new("123456".into());
        *new_pin = Zeroizing::new("123".into());
        *confirm_pin = Zeroizing::new("123".into());
    }
    assert!(!state.start_repin_async(None));
    assert!(!state.is_dialog_busy());

    if let ActiveDialog::Repin { ref mut old_pin, ref mut new_pin, ref mut confirm_pin, .. } = state.active_dialog {
        *old_pin = Zeroizing::new("123456".into());
        *new_pin = Zeroizing::new("654321".into());
        *confirm_pin = Zeroizing::new("654321".into());
    }

    let mut app = ManagerApp::new_headless(state, Box::new(MockOuter), Box::new(CoreSecretDeliverer));
    let ctx = egui::Context::default();
    pin_vault_gui::kit::tokens::ensure_fonts_installed(&ctx);
    let now = Instant::now();

    let _ = run_frame(&ctx, &mut app, 960.0, 680.0, Vec::new(), now);
    click_control(&ctx, &mut app, "Update PIN", now);
    assert!(app.state.is_dialog_busy());

    let _ = run_frame(&ctx, &mut app, 960.0, 680.0, press_escape(), now);
    assert!(matches!(app.state.active_dialog, ActiveDialog::Repin { .. }));

    release_gate(&gate);
    let deadline = Instant::now() + Duration::from_secs(30);
    while app.state.is_dialog_busy() && Instant::now() < deadline {
        let _ = run_frame(&ctx, &mut app, 960.0, 680.0, Vec::new(), now);
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(!app.state.is_dialog_busy());
    assert!(matches!(app.state.active_dialog, ActiveDialog::None));

    let new_pin = PinBuffer::from_string("654321".into());
    let dec = decrypt_entry(vault.path(), "vault-key", &new_pin, &MockOuter).unwrap();
    assert_eq!(dec.secret.as_bytes(), b"secret-val-42");
}

#[test]
fn s4_reveal_delete_repin_layout_clean_in_light_and_dark() {
    let vault = TempVault::new("layout");
    seed_entry(vault.path(), "api-key", "123456");

    let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    state.select_entry(Some("api-key".into()));
    let mut app = ManagerApp::new_headless(state, Box::new(MockOuter), Box::new(CoreSecretDeliverer));
    let ctx = egui::Context::default();
    pin_vault_gui::kit::tokens::ensure_fonts_installed(&ctx);
    let now = Instant::now();

    for theme in [ThemePreference::Light, ThemePreference::Dark] {
        app.state.theme = theme;
        app.state.open_view_secret_prompt();
        for (w, h) in [(700.0, 520.0), (1280.0, 800.0)] {
            let _ = run_frame(&ctx, &mut app, w, h, Vec::new(), now);
            let rep = run_frame(&ctx, &mut app, w, h, Vec::new(), now);
            assert_eq!(rep.modal_rects.len(), 1);
            assert!(rep.clipped_or_empty_controls.is_empty());
        }
        app.state.open_repin_dialog();
        for (w, h) in [(700.0, 520.0), (1280.0, 800.0)] {
            let _ = run_frame(&ctx, &mut app, w, h, Vec::new(), now);
            let rep = run_frame(&ctx, &mut app, w, h, Vec::new(), now);
            assert_eq!(rep.modal_rects.len(), 1);
            assert!(rep.clipped_or_empty_controls.is_empty());
        }
    }
}
