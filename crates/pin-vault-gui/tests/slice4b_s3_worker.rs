use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;
use pin_vault_core::meta::EntryMetadata;
use pin_vault_core::storage::{decrypt_entry, encrypt_and_store_entry_receivers, ensure_vault_dir};
use pin_vault_core::{CoreError, OuterLayer, PinBuffer, ReceiverSpec, SecretBytes};
use pin_vault_gui::app::{FrameLayoutReport, ManagerApp};
use pin_vault_gui::state::{
    ActiveDialog, CoreSecretDeliverer, DialogStep, ReceiverDraft, VaultUiState,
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
            "pv-s4b-w-{label}-{}-{id}-{nanos}",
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

/// OuterLayer that pauses in `wrap()` until released for deterministic async worker tests.
struct GateWrapOuter {
    gate: Arc<(Mutex<bool>, Condvar)>,
}

impl GateWrapOuter {
    fn new() -> (Self, Arc<(Mutex<bool>, Condvar)>) {
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        (Self { gate: Arc::clone(&gate) }, gate)
    }
}

impl OuterLayer for GateWrapOuter {
    fn wrap(&self, data: &[u8]) -> Result<Vec<u8>, CoreError> {
        let (lock, cv) = &*self.gate;
        let mut ready = lock.lock().unwrap();
        while !*ready {
            ready = cv.wait(ready).unwrap();
        }
        Ok(data.to_vec())
    }

    fn unwrap(&self, data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
        Ok(Zeroizing::new(data.to_vec()))
    }

    fn layer_name(&self) -> &'static str {
        "GateWrapOuter"
    }
}

fn release_gate(gate: &Arc<(Mutex<bool>, Condvar)>) {
    let (lock, cv) = &**gate;
    let mut ready = lock.lock().unwrap();
    *ready = true;
    cv.notify_all();
}

fn sample_receiver_cmd() -> String {
    #[cfg(windows)]
    {
        "cmd.exe /C exit 0".to_string()
    }
    #[cfg(not(windows))]
    {
        "/bin/sh -c true".to_string()
    }
}

#[test]
fn s3_async_add_validates_multi_receiver_targets_and_saves_off_ui_thread() {
    let vault = TempVault::new("add-multi");
    let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    let (gate_outer, gate) = GateWrapOuter::new();
    state.set_async_outer(Arc::new(gate_outer));

    let cmd = sample_receiver_cmd();
    state.open_add_dialog();
    if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
        form.name = "github-pat".into();
        form.secret = Zeroizing::new("ghp_example_token_123".into());
        form.description = "Multi-receiver GitHub PAT".into();
        form.receivers = vec![
            ReceiverDraft { target: "ci-runners".into(), command: cmd.clone(), tags_csv: "ci".into() },
            ReceiverDraft { target: "ci-runners".into(), command: cmd, tags_csv: "review".into() },
        ];
    }
    assert!(state.advance_add_entry().is_err());

    if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
        form.receivers[1].target.clear();
    }
    assert!(state.advance_add_entry().is_err());

    if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
        form.receivers[1].target = "gh-cli".into();
    }
    state.advance_add_entry().unwrap();
    if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
        assert_eq!(form.step, DialogStep::Pin);
        form.pin = Zeroizing::new("123456".into());
        form.confirm_pin = Zeroizing::new("123456".into());
    }

    assert!(state.start_add_entry_async(None));
    assert!(state.is_dialog_busy());

    release_gate(&gate);
    let deadline = Instant::now() + Duration::from_secs(10);
    while state.is_dialog_busy() && Instant::now() < deadline {
        state.poll_dialog_worker();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!state.is_dialog_busy());
    assert!(matches!(state.active_dialog, ActiveDialog::None));
    assert_eq!(state.entries.len(), 1);
    assert_eq!(state.entries[0].receivers.len(), 2);

    let pin = PinBuffer::from_string("123456".into());
    let decrypted = decrypt_entry(vault.path(), "github-pat", &pin, &MockOuter).unwrap();
    assert_eq!(decrypted.receivers.len(), 2);
    assert_eq!(decrypted.receivers[0].target, "ci-runners");
    assert_eq!(decrypted.receivers[1].target, "gh-cli");
}

#[test]
fn s3_async_edit_keeps_note_blank_and_preserves_untouched_receivers_and_note() {
    let vault = TempVault::new("edit-preserve");
    let pin = PinBuffer::from_string("654321".into());
    let secret = SecretBytes::from_zeroizing(Zeroizing::new(b"orig-secret".to_vec())).unwrap();
    let receivers = vec![
        ReceiverSpec::new("svc-a".into(), vec!["/bin/cat".into()], vec!["ci".into()]).unwrap(),
        ReceiverSpec::new("svc-b".into(), vec!["/bin/cat".into()], vec!["ops".into()]).unwrap(),
    ];
    let meta = EntryMetadata::new_v2(
        true,
        Some("token".into()),
        Some("Original desc".into()),
        vec!["prod".into()],
        None,
        None,
    )
    .unwrap();
    encrypt_and_store_entry_receivers(
        vault.path(),
        "deploy-pat",
        &pin,
        &receivers,
        &secret,
        "encrypted-only-note",
        &meta,
        &MockOuter,
    )
    .unwrap();

    let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    let (gate_outer, gate) = GateWrapOuter::new();
    state.set_async_outer(Arc::new(gate_outer));
    state.select_entry(Some("deploy-pat".into()));
    state.open_update_dialog();

    if let ActiveDialog::UpdateEntry(ref mut form) = state.active_dialog {
        assert!(form.note.is_empty());
        assert!(!form.replace_note);
        assert_eq!(form.receivers.len(), 2);
        form.description = "Updated desc".into();
    } else {
        panic!("expected UpdateEntry dialog");
    }

    state.advance_update_entry().unwrap();
    if let ActiveDialog::UpdateEntry(ref mut form) = state.active_dialog {
        form.pin = Zeroizing::new("654321".into());
    }
    assert!(state.start_update_entry_async(None));
    assert!(state.is_dialog_busy());

    release_gate(&gate);
    let deadline = Instant::now() + Duration::from_secs(10);
    while state.is_dialog_busy() && Instant::now() < deadline {
        state.poll_dialog_worker();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!state.is_dialog_busy());
    assert!(matches!(state.active_dialog, ActiveDialog::None));

    let decrypted = decrypt_entry(vault.path(), "deploy-pat", &pin, &MockOuter).unwrap();
    assert_eq!(decrypted.secret.as_bytes(), b"orig-secret");
    assert_eq!(decrypted.note.as_str(), "encrypted-only-note");
    assert_eq!(decrypted.receivers.len(), 2);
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

fn run_frame(
    ctx: &egui::Context,
    app: &mut ManagerApp,
    events: Vec<egui::Event>,
    now: Instant,
) -> (FrameLayoutReport, egui::FullOutput) {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960.0, 680.0))),
        events,
        ..Default::default()
    };
    let mut report = FrameLayoutReport::default();
    let out = ctx.run(raw, |ctx| {
        report = app.render_manager_frame(ctx, now);
    });
    (report, out)
}

fn click_control(ctx: &egui::Context, app: &mut ManagerApp, label: &str, now: Instant) {
    let _ = run_frame(ctx, app, Vec::new(), now);
    let (_, out) = run_frame(ctx, app, Vec::new(), now);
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
    let _ = run_frame(ctx, app, down, now);
    let up = vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
    ];
    let _ = run_frame(ctx, app, up, now);
}

#[test]
fn s3_manager_frame_submit_dispatches_async_worker_and_blocks_escape() {
    let vault = TempVault::new("frame-async");
    let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    let (gate_outer, gate) = GateWrapOuter::new();
    state.set_async_outer(Arc::new(gate_outer));
    state.open_add_dialog();
    if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
        form.name = "ui-token".into();
        form.secret = Zeroizing::new("secret-val".into());
    }
    state.advance_add_entry().unwrap();
    if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
        form.pin = Zeroizing::new("123456".into());
        form.confirm_pin = Zeroizing::new("123456".into());
    }

    let mut app = ManagerApp::new_headless(state, Box::new(MockOuter), Box::new(CoreSecretDeliverer));
    let ctx = egui::Context::default();
    pin_vault_gui::kit::tokens::ensure_fonts_installed(&ctx);
    let now = Instant::now();

    let _ = run_frame(&ctx, &mut app, Vec::new(), now);
    click_control(&ctx, &mut app, "Create vault & save", now);
    assert!(app.state.is_dialog_busy());

    let esc = vec![egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }];
    let _ = run_frame(&ctx, &mut app, esc, now);
    assert!(matches!(app.state.active_dialog, ActiveDialog::AddEntry(_)));

    release_gate(&gate);
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.state.is_dialog_busy() && Instant::now() < deadline {
        let _ = run_frame(&ctx, &mut app, Vec::new(), now);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!app.state.is_dialog_busy());
    assert!(matches!(app.state.active_dialog, ActiveDialog::None));
    assert_eq!(app.state.entries.len(), 1);
}
