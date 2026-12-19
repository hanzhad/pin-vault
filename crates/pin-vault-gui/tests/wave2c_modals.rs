use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;
use pin_vault_core::delivery::{DeliveryOutputChunk, OutputStream};
use pin_vault_core::meta::EntryMetadata;
use pin_vault_core::storage::{encrypt_and_store_entry_receivers, ensure_vault_dir};
use pin_vault_core::{CoreError, ExitCode, OuterLayer, PinBuffer, ReceiverSpec, SecretBytes};
use pin_vault_gui::app::{FrameLayoutReport, LogonUnlockApp, ManagerApp, PromptPinApp};
use pin_vault_gui::state::{
    ActiveDialog, CoreSecretDeliverer, DialogStep, LogonDeliveryStatus, LogonPhase, LogonState,
    PinPromptOutcome, PinPromptState, ReceiverDraft, SecretDeliverer, ThemePreference, UnlockScope,
    VaultUiState,
};
use pin_vault_gui::theme::{configure_system_fonts, ThemePalette};
use pin_vault_gui::widgets::OutputFilter;
use pin_vault_gui::worker::{UnlockBatchResult, UnlockEntryOutcome, UnlockEntryStatus};
use zeroize::Zeroizing;

static NEXT_VAULT_ID: AtomicU64 = AtomicU64::new(1);
static FRAME_TIME_MS: AtomicU64 = AtomicU64::new(1000);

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
            "pv-wave2c-{label}-{}-{id}-{nanos}",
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

struct GateWrapOuter {
    gate: Arc<(Mutex<bool>, Condvar)>,
}

impl GateWrapOuter {
    fn new() -> (Self, Arc<(Mutex<bool>, Condvar)>) {
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        (
            Self {
                gate: Arc::clone(&gate),
            },
            gate,
        )
    }
}

impl OuterLayer for GateWrapOuter {
    fn wrap(&self, data: &[u8]) -> Result<Vec<u8>, CoreError> {
        let (lock, cv) = &*self.gate;
        let mut ready = lock.lock().unwrap();
        while !*ready {
            let (guard, _) = cv.wait_timeout(ready, Duration::from_secs(10)).unwrap();
            ready = guard;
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

struct GateUnwrapOuter {
    gate: Arc<(Mutex<bool>, Condvar)>,
}

impl GateUnwrapOuter {
    fn new() -> (Self, Arc<(Mutex<bool>, Condvar)>) {
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        (
            Self {
                gate: Arc::clone(&gate),
            },
            gate,
        )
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
            let (guard, _) = cv.wait_timeout(ready, Duration::from_secs(10)).unwrap();
            ready = guard;
        }
        Ok(Zeroizing::new(data.to_vec()))
    }

    fn layer_name(&self) -> &'static str {
        "GateUnwrapOuter"
    }
}

struct MixedDeliverer;

impl SecretDeliverer for MixedDeliverer {
    fn deliver(
        &self,
        entry_name: &str,
        receiver_argv: &[String],
        _secret: &SecretBytes,
    ) -> Result<(), CoreError> {
        if receiver_argv.first().map(String::as_str) == Some("fail-receiver") {
            return Err(CoreError::ReceiverFailed {
                entry: entry_name.to_string(),
                code: Some(1),
            });
        }
        Ok(())
    }
}

fn collect_shapes_text(shapes: &[egui::epaint::ClippedShape]) -> Vec<String> {
    let mut out = Vec::new();
    fn visit(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => out.push(t.galley.job.text.clone()),
            egui::Shape::Vec(v) => {
                for s in v {
                    visit(s, out);
                }
            }
            _ => {}
        }
    }
    for cs in shapes {
        visit(&cs.shape, &mut out);
    }
    out
}

fn has_full_screen_scrim(
    shapes: &[egui::epaint::ClippedShape],
    screen: egui::Rect,
    scrim_color: egui::Color32,
) -> bool {
    fn visit(shape: &egui::Shape, screen: egui::Rect, scrim_color: egui::Color32) -> bool {
        match shape {
            egui::Shape::Rect(r) => {
                r.fill == scrim_color
                    && r.rect.width() >= screen.width() - 1.0
                    && r.rect.height() >= screen.height() - 1.0
            }
            egui::Shape::Vec(v) => v.iter().any(|s| visit(s, screen, scrim_color)),
            _ => false,
        }
    }
    shapes
        .iter()
        .any(|cs| visit(&cs.shape, screen, scrim_color))
}

fn run_manager_frame(
    ctx: &egui::Context,
    app: &mut ManagerApp,
    size: egui::Vec2,
    events: Vec<egui::Event>,
    now: Instant,
) -> (egui::FullOutput, FrameLayoutReport) {
    let t = FRAME_TIME_MS.fetch_add(500, Ordering::Relaxed) as f64 / 1000.0;
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
        time: Some(t),
        events,
        ..Default::default()
    };
    let mut report = FrameLayoutReport::default();
    let output = ctx.run(input, |ctx| {
        configure_system_fonts(ctx);
        report = app.render_manager_frame(ctx, now);
    });
    (output, report)
}

fn seed_entry(
    dir: &Path,
    name: &str,
    secret: &[u8],
    pin: &str,
    receivers: Vec<ReceiverSpec>,
    note: &str,
    tags: Vec<&str>,
) {
    let meta = EntryMetadata::new_v2(
        !receivers.is_empty(),
        Some("token".to_string()),
        Some("seeded entry".to_string()),
        tags.into_iter().map(String::from).collect(),
        None,
        None,
    )
    .unwrap();
    let pin_buf = PinBuffer::new(pin.as_bytes().to_vec());
    let secret_bytes = SecretBytes::new(secret.to_vec()).unwrap();
    encrypt_and_store_entry_receivers(
        dir,
        name,
        &pin_buf,
        &receivers,
        &secret_bytes,
        note,
        &meta,
        &MockOuter,
    )
    .unwrap();
}

#[test]
fn s3_add_step1_and_step2_scrim_placeholder_and_progressive_disclosure() {
    let vault = TempVault::new("s3-add");
    let state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    let mut app =
        ManagerApp::new_headless(state, Box::new(MockOuter), Box::new(CoreSecretDeliverer));
    app.state.theme = ThemePreference::Light;
    app.state.open_add_dialog();

    let ctx = egui::Context::default();
    let size = egui::vec2(960.0, 620.0);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
    let now = Instant::now();

    // Warmup + Step 1 collapsed
    let _ = run_manager_frame(&ctx, &mut app, size, vec![], now);
    let (out1, rep1) = run_manager_frame(&ctx, &mut app, size, vec![], now);

    // KILL-9: full-screen scrim at Order::Foreground covering 100% of screen_rect
    assert!(
        has_full_screen_scrim(&out1.shapes, screen, ThemePalette::light().scrim),
        "S3 Step 1 must paint a full-screen scrim"
    );
    let corner_layer = ctx
        .layer_id_at(egui::pos2(4.0, 4.0))
        .expect("corner must be covered by scrim layer");
    assert_eq!(
        corner_layer.order,
        egui::Order::Foreground,
        "scrim must sit at Order::Foreground so background buttons cannot bleed through"
    );

    // CJ-7: progressive disclosure collapsed by default
    assert!(rep1
        .interactive_rects
        .iter()
        .any(|(l, _)| l == "modal:add:name"));
    assert!(rep1
        .interactive_rects
        .iter()
        .any(|(l, _)| l == "modal:add:secret"));
    assert!(!rep1
        .interactive_rects
        .iter()
        .any(|(l, _)| l == "modal:add:note"));

    // Expand Organization & note first so note placeholder is visible inside scroll viewport
    if let ActiveDialog::AddEntry(ref mut f) = app.state.active_dialog {
        f.org_section_open = true;
        f.delivery_section_open = false;
        f.name = "ci-token".to_string();
        f.secret = Zeroizing::new("ghp_wave2c_secret".to_string());
    }
    let _ = run_manager_frame(&ctx, &mut app, size, vec![], now);
    // Scroll down inside the modal ScrollArea so Organization & note fields are visible
    let scroll_events = vec![
        egui::Event::PointerMoved(egui::pos2(480.0, 310.0)),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -400.0),
            modifiers: egui::Modifiers::NONE,
        },
    ];
    let _ = run_manager_frame(&ctx, &mut app, size, scroll_events, now);
    let (out_org, _) = run_manager_frame(&ctx, &mut app, size, vec![], now);
    let texts = collect_shapes_text(&out_org.shapes);

    // KILL-9: note placeholder is "Optional private note", never ".bin only" jargon
    assert!(
        texts.iter().any(|t| t.contains("Optional private note")),
        "expected 'Optional private note' placeholder, got: {texts:?}"
    );
    assert!(
        !texts
            .iter()
            .any(|t| t.contains("Stored encrypted in .bin only")),
        "legacy '.bin only' placeholder must be removed"
    );

    // Expand Delivery (receivers) and verify multi-receiver editor controls
    if let ActiveDialog::AddEntry(ref mut f) = app.state.active_dialog {
        f.org_section_open = false;
        f.delivery_section_open = true;
        f.receivers = vec![
            ReceiverDraft {
                target: "wsl-runner".to_string(),
                command: "echo ok".to_string(),
                tags_csv: "ci".to_string(),
            },
            ReceiverDraft {
                target: "local-cli".to_string(),
                command: "cat".to_string(),
                tags_csv: "dev".to_string(),
            },
        ];
    }
    let (_, rep_open) = run_manager_frame(&ctx, &mut app, size, vec![], now);
    assert!(rep_open
        .interactive_rects
        .iter()
        .any(|(l, _)| l == "modal:add:recv_target_0"));
    assert!(rep_open
        .interactive_rects
        .iter()
        .any(|(l, _)| l == "modal:add:recv_target_1"));

    // Advance to Step 2 (PIN + Confirm PIN on empty vault)
    app.state.advance_add_entry().unwrap();
    let _ = run_manager_frame(&ctx, &mut app, size, vec![], now);
    let (out2, rep2) = run_manager_frame(&ctx, &mut app, size, vec![], now);
    let texts2 = collect_shapes_text(&out2.shapes);
    assert!(texts2.iter().any(|t| t.contains("Create vault PIN")));
    assert!(texts2.iter().any(|t| t.contains("Minimum 6 characters")));
    assert!(rep2
        .interactive_rects
        .iter()
        .any(|(l, _)| l == "modal:add:pin"));
    assert!(rep2
        .interactive_rects
        .iter()
        .any(|(l, _)| l == "modal:add:pin_confirm"));
    assert_eq!(
        ctx.layer_id_at(egui::pos2(4.0, 4.0)).unwrap().order,
        egui::Order::Foreground
    );
}

#[test]
fn s3_edit_preserves_blank_note_and_disables_escape_while_busy() {
    let vault = TempVault::new("s3-edit");
    seed_entry(
        vault.path(),
        "api-key",
        b"super-secret",
        "123456",
        vec![],
        "existing private note",
        vec!["prod"],
    );

    let (gate_outer, gate) = GateWrapOuter::new();
    let gate_release = Arc::clone(&gate);
    let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    state.set_async_outer(Arc::new(GateWrapOuter {
        gate: Arc::clone(&gate),
    }));
    let mut app =
        ManagerApp::new_headless(state, Box::new(gate_outer), Box::new(CoreSecretDeliverer));
    app.state.selected_entry = Some("api-key".to_string());
    app.state.open_update_dialog();

    // CJ-7: Edit leaves note blank to preserve .bin privacy
    match &app.state.active_dialog {
        ActiveDialog::UpdateEntry(f) => {
            assert!(!f.replace_note);
            assert!(f.note.is_empty());
        }
        _ => panic!("expected UpdateEntry dialog"),
    }

    // Advance to Step 2 and start async encryption
    app.state.advance_update_entry().unwrap();
    if let ActiveDialog::UpdateEntry(ref mut f) = app.state.active_dialog {
        assert_eq!(f.step, DialogStep::Pin);
        f.pin = Zeroizing::new("123456".to_string());
    }

    let ctx = egui::Context::default();
    let size = egui::vec2(960.0, 620.0);
    let now = Instant::now();

    assert!(app.state.start_update_entry_async(Some(ctx.clone())));
    assert!(app.state.is_dialog_busy());

    // Warmup frame for modal_update_step2 fade-in, then Escape mid-flight must NOT close
    let _ = run_manager_frame(&ctx, &mut app, size, vec![], now);
    let esc = vec![egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }];
    let (out_busy, _) = run_manager_frame(&ctx, &mut app, size, esc, now);
    assert!(matches!(
        app.state.active_dialog,
        ActiveDialog::UpdateEntry(_)
    ));
    let texts = collect_shapes_text(&out_busy.shapes);
    assert!(texts.iter().any(|t| t.contains("Updating...")));

    // Release gate so background worker finishes cleanly
    let (lock, cv) = &*gate_release;
    *lock.lock().unwrap() = true;
    cv.notify_all();
    for _ in 0..200 {
        let _ = run_manager_frame(&ctx, &mut app, size, vec![], now);
        if !app.state.is_dialog_busy() {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(!app.state.is_dialog_busy());
}

#[test]
fn s4a_unlock_segmented_scope_and_s4b_output_box_continue_on_failure() {
    let vault = TempVault::new("s4-unlock");
    seed_entry(
        vault.path(),
        "good-entry",
        b"sec-1",
        "123456",
        vec![ReceiverSpec {
            target: "alpha".to_string(),
            argv: vec!["ok-receiver".to_string()],
            tags: vec!["ci".to_string()],
        }],
        "",
        vec!["ci"],
    );
    seed_entry(
        vault.path(),
        "bad-entry",
        b"sec-2",
        "123456",
        vec![ReceiverSpec {
            target: "beta".to_string(),
            argv: vec!["fail-receiver".to_string()],
            tags: vec!["prod".to_string()],
        }],
        "",
        vec!["prod"],
    );

    let state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    let mut app = ManagerApp::new_headless(state, Box::new(MockOuter), Box::new(MixedDeliverer));
    app.state.theme = ThemePreference::Dark;
    app.state.open_unlock_dialog(UnlockScope::All);

    let ctx = egui::Context::default();
    let size = egui::vec2(960.0, 620.0);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
    let now = Instant::now();

    let _ = run_manager_frame(&ctx, &mut app, size, vec![], now);
    let (out_s4a, _) = run_manager_frame(&ctx, &mut app, size, vec![], now);
    let texts_s4a = collect_shapes_text(&out_s4a.shapes);

    assert!(has_full_screen_scrim(
        &out_s4a.shapes,
        screen,
        ThemePalette::dark().scrim
    ));
    assert_eq!(
        ctx.layer_id_at(egui::pos2(4.0, 4.0)).unwrap().order,
        egui::Order::Foreground
    );
    assert!(texts_s4a.iter().any(|t| t.contains("All (2)")));
    assert!(texts_s4a.iter().any(|t| t == "By tag"));
    assert!(texts_s4a.iter().any(|t| t == "By target"));

    // Verify ByTag renders live match count
    if let ActiveDialog::Unlock {
        ref mut scope,
        ref mut tag_input,
        ..
    } = app.state.active_dialog
    {
        *scope = UnlockScope::ByTag;
        *tag_input = "ci".to_string();
    }
    let (out_tag, _) = run_manager_frame(&ctx, &mut app, size, vec![], now);
    let texts_tag = collect_shapes_text(&out_tag.shapes);
    assert!(texts_tag.iter().any(|t| t.contains("Matches: 1")));

    // Populate S4b continue-on-failure summary + captured stderr output
    app.state.unlock_live.statuses = vec![
        ("good-entry · alpha".to_string(), LogonDeliveryStatus::Delivered),
        (
            "bad-entry · beta".to_string(),
            LogonDeliveryStatus::Failed("receiver exited with code 1".to_string()),
        ),
    ];
    app.state.unlock_live.summary = Some(UnlockBatchResult {
        outcomes: vec![
            UnlockEntryOutcome {
                entry: "good-entry".to_string(),
                status: UnlockEntryStatus::Delivered,
                receivers: Vec::new(),
            },
            UnlockEntryOutcome {
                entry: "bad-entry".to_string(),
                status: UnlockEntryStatus::Failed("receiver exited with code 1".to_string()),
                receivers: Vec::new(),
            },
        ],
    });
    app.state.unlock_live.output.push_chunk(&DeliveryOutputChunk {
        entry: "bad-entry".to_string(),
        target: "beta".to_string(),
        stream: OutputStream::Stderr,
        data: Zeroizing::new(b"receiver exited with code 1\n".to_vec()),
    });
    app.state.unlock_live.output_expanded = true;

    let (out_s4b, _) = run_manager_frame(&ctx, &mut app, size, vec![], now);
    let texts_s4b = collect_shapes_text(&out_s4b.shapes);
    assert!(texts_s4b.iter().any(|t| t.contains("Unlock summary")));
    assert!(
        texts_s4b.iter().any(|t| t.contains("Output · ")),
        "S4b collapsible_output_box must use human title 'Output', got: {texts_s4b:?}"
    );
    assert!(
        !texts_s4b.iter().any(|t| t.contains("s4b_out")),
        "raw internal id 's4b_out' must not be displayed"
    );

    // Closing dialog clears RAM-only output buffer
    app.state.close_dialog();
    assert!(app.state.unlock_live.output.lines().is_empty());
}

#[test]
fn s4c_view_secret_s4d_delete_and_repin_modals_use_foreground_scrim() {
    let vault = TempVault::new("s4cd-repin");
    seed_entry(
        vault.path(),
        "demo-secret",
        b"my-value",
        "123456",
        vec![],
        "",
        vec![],
    );
    let state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    let mut app =
        ManagerApp::new_headless(state, Box::new(MockOuter), Box::new(CoreSecretDeliverer));
    app.state.selected_entry = Some("demo-secret".to_string());
    let ctx = egui::Context::default();
    let size = egui::vec2(960.0, 620.0);
    let now = Instant::now();

    // S4c: ViewSecretPrompt
    app.state.open_view_secret_prompt();
    let _ = run_manager_frame(&ctx, &mut app, size, vec![], now);
    let (out_s4c, rep_s4c) = run_manager_frame(&ctx, &mut app, size, vec![], now);
    assert_eq!(
        ctx.layer_id_at(egui::pos2(4.0, 4.0)).unwrap().order,
        egui::Order::Foreground
    );
    assert!(collect_shapes_text(&out_s4c.shapes)
        .iter()
        .any(|t| t.contains("View \"demo-secret\"")));
    assert!(rep_s4c
        .interactive_rects
        .iter()
        .any(|(l, _)| l == "modal:view_secret:Decrypt"));

    // S4d: RemoveEntry Step 1 & Step 2
    app.state.open_remove_dialog();
    let _ = run_manager_frame(&ctx, &mut app, size, vec![], now);
    let (out_s4d1, rep_s4d1) = run_manager_frame(&ctx, &mut app, size, vec![], now);
    assert_eq!(
        ctx.layer_id_at(egui::pos2(4.0, 4.0)).unwrap().order,
        egui::Order::Foreground
    );
    assert!(collect_shapes_text(&out_s4d1.shapes)
        .iter()
        .any(|t| t.contains("Delete \"demo-secret\"?")));
    assert!(rep_s4d1
        .interactive_rects
        .iter()
        .any(|(l, _)| l == "modal:remove:confirm"));

    if let ActiveDialog::RemoveEntry {
        ref mut confirmed, ..
    } = app.state.active_dialog
    {
        *confirmed = true;
    }
    app.state.advance_remove_entry().unwrap();
    let _ = run_manager_frame(&ctx, &mut app, size, vec![], now);
    let (out_s4d2, rep_s4d2) = run_manager_frame(&ctx, &mut app, size, vec![], now);
    assert!(collect_shapes_text(&out_s4d2.shapes)
        .iter()
        .any(|t| t.contains("Delete permanently")));
    assert!(rep_s4d2
        .interactive_rects
        .iter()
        .any(|(l, _)| l == "modal:remove:Delete"));

    // Repin
    app.state.open_repin_dialog();
    let _ = run_manager_frame(&ctx, &mut app, size, vec![], now);
    let (out_repin, rep_repin) = run_manager_frame(&ctx, &mut app, size, vec![], now);
    assert_eq!(
        ctx.layer_id_at(egui::pos2(4.0, 4.0)).unwrap().order,
        egui::Order::Foreground
    );
    assert!(collect_shapes_text(&out_repin.shapes)
        .iter()
        .any(|t| t.contains("Change vault PIN")));
    assert!(rep_repin
        .interactive_rects
        .iter()
        .any(|(l, _)| l == "modal:repin:Update PIN"));
}

#[test]
fn s6_prompt_pin_submit_and_cancel_exit_77() {
    let ctx = egui::Context::default();
    let size = egui::vec2(380.0, 210.0);

    // Cancel via Escape -> exit code 77
    let mut app_cancel =
        PromptPinApp::new_headless(PinPromptState::new("Unlock PinVault".to_string(), Some(2)));
    let mut buf = Vec::new();
    let esc_input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
        events: vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
        ..Default::default()
    };
    let _ = ctx.run(esc_input, |ctx| {
        configure_system_fonts(ctx);
        let _ = app_cancel.render_prompt_frame(ctx, &mut buf);
    });
    assert_eq!(app_cancel.state.outcome, Some(PinPromptOutcome::Cancelled));
    assert_eq!(app_cancel.state.exit_code, ExitCode::AuthFailed.as_i32());
    assert_eq!(app_cancel.state.exit_code, 77);
    assert!(buf.is_empty());

    // Submit PIN -> writes PIN + newline, exit code 0
    let mut app_ok =
        PromptPinApp::new_headless(PinPromptState::new("Unlock PinVault".to_string(), Some(1)));
    app_ok.state.pin_input = Zeroizing::new("654321".to_string());
    let mut out_buf = Vec::new();
    app_ok.state.submit(&mut out_buf);
    assert_eq!(app_ok.state.outcome, Some(PinPromptOutcome::Submitted));
    assert_eq!(app_ok.state.exit_code, ExitCode::Success.as_i32());
    assert_eq!(String::from_utf8(out_buf).unwrap(), "654321\n");
}

#[test]
fn s7_logon_unlock_phases_and_error_output() {
    let vault = TempVault::new("s7-logon");
    seed_entry(
        vault.path(),
        "logon-entry",
        b"val",
        "123456",
        vec![],
        "",
        vec![],
    );
    let (gate_outer, _gate) = GateUnwrapOuter::new();
    let now = Instant::now();
    let state = LogonState::from_vault_result(Ok(vault.path().to_path_buf()), now);
    let mut app =
        LogonUnlockApp::new_headless(state, Box::new(gate_outer), Box::new(CoreSecretDeliverer));

    let ctx = egui::Context::default();
    let size = egui::vec2(420.0, 240.0);

    // PromptPin phase
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
        ..Default::default()
    };
    let out_prompt = ctx.run(input.clone(), |ctx| {
        configure_system_fonts(ctx);
        let _ = app.render_logon_frame(ctx, now);
    });
    let texts_prompt = collect_shapes_text(&out_prompt.shapes);
    assert!(texts_prompt.iter().any(|t| t.contains("Unlock PinVault")));
    assert!(texts_prompt.iter().any(|t| t.contains("Attempt 1 of 3")));

    // Error phase with collapsible Output box and error_alert
    app.state.phase = LogonPhase::Error {
        title: "Unlock failed".to_string(),
        message: "1 receiver failed".to_string(),
        exit_code: ExitCode::ExecutionOrIo.as_i32(),
    };
    app.state.delivery_statuses = vec![(
        "logon-entry · local".to_string(),
        LogonDeliveryStatus::Failed("exit 1".to_string()),
    )];
    app.state.output_buffer.push_chunk(&DeliveryOutputChunk {
        entry: "logon-entry".to_string(),
        target: "local".to_string(),
        stream: OutputStream::Stderr,
        data: Zeroizing::new(b"boom\n".to_vec()),
    });
    app.state.output_filter = OutputFilter::All;
    app.state.output_expanded = true;

    let out_err = ctx.run(input.clone(), |ctx| {
        configure_system_fonts(ctx);
        let _ = app.render_logon_frame(ctx, now);
    });
    let texts_err = collect_shapes_text(&out_err.shapes);
    assert!(texts_err.iter().any(|t| t.contains("Error:")));
    assert!(texts_err.iter().any(|t| t.contains("Output · ")));

    // EmptyNotice phase
    app.state.phase = LogonPhase::EmptyNotice { started_at: now };
    let out_empty = ctx.run(input.clone(), |ctx| {
        configure_system_fonts(ctx);
        let _ = app.render_logon_frame(ctx, now);
    });
    assert!(collect_shapes_text(&out_empty.shapes)
        .iter()
        .any(|t| t.contains("Vault is empty")));

    // Done phase
    app.state.phase = LogonPhase::Done;
    let out_done = ctx.run(input, |ctx| {
        configure_system_fonts(ctx);
        let _ = app.render_logon_frame(ctx, now);
    });
    assert!(collect_shapes_text(&out_done.shapes)
        .iter()
        .any(|t| t.contains("Unlocked")));
}
