use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;
use pin_vault_core::meta::EntryMetadata;
use pin_vault_core::storage::{encrypt_and_store_entry_receivers, ensure_vault_dir};
use pin_vault_core::{CoreError, ExitCode, OuterLayer, PinBuffer, ReceiverSpec, SecretBytes};
use pin_vault_gui::app::{FrameLayoutReport, LogonUnlockApp, PromptPinApp};
use pin_vault_gui::state::{
    LogonDeliveryStatus, LogonPhase, LogonState, PinPromptOutcome, PinPromptState,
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
            "pv-slice4a-{label}-{}-{id}-{nanos}",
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

/// OuterLayer that pauses in `unwrap()` until released, allowing deterministic in-flight UI tests.
struct GateOuter {
    gate: Arc<(Mutex<bool>, Condvar)>,
}

impl GateOuter {
    fn new() -> (Self, Arc<(Mutex<bool>, Condvar)>) {
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        (Self { gate: Arc::clone(&gate) }, gate)
    }
}

impl OuterLayer for GateOuter {
    fn wrap(&self, data: &[u8]) -> Result<Vec<u8>, CoreError> {
        Ok(data.to_vec())
    }

    fn unwrap(&self, data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
        let (lock, cvar) = &*self.gate;
        let mut released = lock.lock().unwrap();
        while !*released {
            let (guard, timeout) = cvar
                .wait_timeout(released, Duration::from_secs(10))
                .unwrap();
            released = guard;
            if timeout.timed_out() {
                break;
            }
        }
        Ok(Zeroizing::new(data.to_vec()))
    }

    fn layer_name(&self) -> &'static str {
        "GateOuter"
    }
}

fn release_gate(gate: &Arc<(Mutex<bool>, Condvar)>) {
    let (lock, cvar) = &**gate;
    let mut released = lock.lock().unwrap();
    *released = true;
    cvar.notify_all();
}

fn ok_receiver_argv() -> Vec<String> {
    #[cfg(unix)]
    {
        vec![
            "sh".to_string(),
            "-c".to_string(),
            "cat >/dev/null; printf 'worker-out\\n'".to_string(),
        ]
    }
    #[cfg(windows)]
    {
        vec![
            "cmd".to_string(),
            "/C".to_string(),
            "set /p _= & echo worker-out".to_string(),
        ]
    }
}

fn fail_receiver_argv() -> Vec<String> {
    #[cfg(unix)]
    {
        vec![
            "sh".to_string(),
            "-c".to_string(),
            "cat >/dev/null; printf 'receiver-failed\\n' >&2; exit 1".to_string(),
        ]
    }
    #[cfg(windows)]
    {
        vec![
            "cmd".to_string(),
            "/C".to_string(),
            "set /p _= & echo receiver-failed 1>&2 & exit /b 1".to_string(),
        ]
    }
}

fn seed_entry(vault_dir: &Path, name: &str, pin: &str, receivers: Vec<ReceiverSpec>) {
    let pin_buf = PinBuffer::new(pin.as_bytes().to_vec());
    let secret = SecretBytes::new(b"slice4a-secret-payload\n".to_vec()).unwrap();
    let meta = EntryMetadata::new_v2(
        !receivers.is_empty(),
        None,
        Some(format!("Test entry {name}")),
        Vec::new(),
        None,
        None,
    )
    .unwrap();
    encrypt_and_store_entry_receivers(
        vault_dir,
        name,
        &pin_buf,
        &receivers,
        &secret,
        "",
        &meta,
        &MockOuter,
    )
    .unwrap();
}

fn raw_input(width: f32, height: f32) -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(width, height),
        )),
        ..Default::default()
    }
}

fn raw_key_press(width: f32, height: f32, key: egui::Key) -> egui::RawInput {
    let mut input = raw_input(width, height);
    input.events.push(egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    input
}

fn raw_close_request(width: f32, height: f32) -> egui::RawInput {
    let mut input = raw_input(width, height);
    let viewport = input.viewports.entry(egui::ViewportId::ROOT).or_default();
    viewport.events.push(egui::ViewportEvent::Close);
    input
}

fn find_control_center(report: &FrameLayoutReport, label: &str) -> egui::Pos2 {
    report
        .interactive_rects
        .iter()
        .find(|(l, _)| l == label)
        .map(|(_, r)| r.center())
        .unwrap_or_else(|| {
            panic!(
                "control '{label}' not found in report; available: {:?}",
                report
                    .interactive_rects
                    .iter()
                    .map(|(l, _)| l.as_str())
                    .collect::<Vec<_>>()
            )
        })
}

fn assert_layout_clean(report: &FrameLayoutReport, label: &str) {
    assert!(
        report.clipped_or_empty_controls.is_empty(),
        "[{label}] clipped_or_empty_controls: {:?}",
        report.clipped_or_empty_controls
    );
    let mut grouped: BTreeMap<&'static str, Vec<(&str, egui::Rect)>> = BTreeMap::new();
    for (ctrl, rect) in &report.interactive_rects {
        assert!(
            rect.width() > 0.0 && rect.height() > 0.0,
            "[{label}] control '{ctrl}' has non-positive size: {rect:?}"
        );
        let group = if ctrl.starts_with("prompt:") {
            "prompt"
        } else if ctrl.starts_with("logon:") {
            "logon"
        } else {
            "other"
        };
        grouped.entry(group).or_default().push((ctrl.as_str(), *rect));
    }
    for (group, items) in grouped {
        for i in 0..items.len() {
            for j in (i + 1)..items.len() {
                let (na, ra) = items[i];
                let (nb, rb) = items[j];
                let inter = ra.intersect(rb);
                assert!(
                    !(inter.width() > 1.0 && inter.height() > 1.0),
                    "[{label}] overlapping controls in '{group}': '{na}' ({ra:?}) vs '{nb}' ({rb:?})"
                );
            }
        }
    }
}

fn click_logon(
    ctx: &egui::Context,
    app: &mut LogonUnlockApp,
    w: f32,
    h: f32,
    pos: egui::Pos2,
    now: Instant,
) -> FrameLayoutReport {
    let mut press = raw_input(w, h);
    press.events.push(egui::Event::PointerMoved(pos));
    press.events.push(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    let mut release = raw_input(w, h);
    release.events.push(egui::Event::PointerMoved(pos));
    release.events.push(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    let mut rep = FrameLayoutReport::default();
    let _ = ctx.run(press, |ctx| {
        rep = app.render_logon_frame(ctx, now);
    });
    let _ = ctx.run(release, |ctx| {
        rep = app.render_logon_frame(ctx, now);
    });
    let _ = ctx.run(raw_input(w, h), |ctx| {
        rep = app.render_logon_frame(ctx, now);
    });
    rep
}

#[test]
fn s6_prompt_pin_m3_layout_autofocus_and_cancel_exit_77() {
    for (w, h) in [(360.0, 200.0), (380.0, 210.0), (400.0, 230.0)] {
        let ctx = egui::Context::default();
    pin_vault_gui::kit::tokens::ensure_fonts_installed(&ctx);
        let mut prompt = PromptPinApp::new_headless(PinPromptState::new(
            "Unlock PinVault".to_string(),
            Some(3),
        ));
        let mut writer = Vec::new();
        let mut rep = FrameLayoutReport::default();
        let _ = ctx.run(raw_input(w, h), |ctx| {
            rep = prompt.render_prompt_frame(ctx, &mut writer);
        });
        assert_layout_clean(&rep, &format!("S6 initial {w}x{h}"));
        assert!(
            ctx.memory(|m| m.has_focus(egui::Id::new("prompt_pin_input"))),
            "S6 PIN field must auto-focus on initial frame ({w}x{h})"
        );

        // Press Escape -> cancels with exit code 77 and clears PIN buffer.
        prompt.state.pin_input = Zeroizing::new("secret-draft".to_string());
        let _ = ctx.run(raw_key_press(w, h, egui::Key::Escape), |ctx| {
            rep = prompt.render_prompt_frame(ctx, &mut writer);
        });
        assert!(writer.is_empty());
        assert_eq!(prompt.state.outcome, Some(PinPromptOutcome::Cancelled));
        assert_eq!(prompt.exit_code(), ExitCode::AuthFailed.as_i32());
        assert_eq!(prompt.exit_code(), 77);
        assert!(prompt.state.should_close);
        assert!(prompt.state.pin_input.is_empty());
    }
}

#[test]
fn s7_logon_async_unlock_disables_cancel_and_esc_while_running() {
    let vault = TempVault::new("s7-inflight");
    let pin = "123456";
    seed_entry(
        vault.path(),
        "alpha",
        pin,
        vec![ReceiverSpec {
            target: "svc".to_string(),
            argv: ok_receiver_argv(),
            tags: Vec::new(),
        }],
    );

    let (gate_outer, gate) = GateOuter::new();
    let t0 = Instant::now();
    let state = LogonState::from_vault_result(Ok(vault.path().to_path_buf()), t0);
    let mut app = LogonUnlockApp::new_headless_async(state, Arc::new(gate_outer));
    let ctx = egui::Context::default();
    pin_vault_gui::kit::tokens::ensure_fonts_installed(&ctx);
    let (w, h) = (440.0, 260.0);

    let mut rep = FrameLayoutReport::default();
    let _ = ctx.run(raw_input(w, h), |ctx| {
        rep = app.render_logon_frame(ctx, t0);
    });
    assert_layout_clean(&rep, "S7 initial");

    app.state.pin_input = Zeroizing::new(pin.to_string());
    let unlock_pos = find_control_center(&rep, "logon:Unlock");
    rep = click_logon(&ctx, &mut app, w, h, unlock_pos, t0);

    assert!(
        app.state.is_unlocking(),
        "S7 must run unlock asynchronously in background worker"
    );
    assert!(
        app.state.pin_input.is_empty(),
        "PIN input buffer must be cleared immediately when worker starts"
    );
    assert_layout_clean(&rep, "S7 running");

    // Attempt Escape, Cancel button click, and viewport close while in flight: all must be ignored.
    let _ = ctx.run(raw_key_press(w, h, egui::Key::Escape), |ctx| {
        rep = app.render_logon_frame(ctx, t0);
    });
    assert!(app.state.is_unlocking());
    assert!(!app.state.should_close);

    let cancel_pos = find_control_center(&rep, "logon:Cancel");
    rep = click_logon(&ctx, &mut app, w, h, cancel_pos, t0);
    assert!(app.state.is_unlocking());
    assert!(!app.state.should_close);

    let _ = ctx.run(raw_close_request(w, h), |ctx| {
        rep = app.render_logon_frame(ctx, t0);
    });
    assert!(app.state.is_unlocking());
    assert!(!app.state.should_close);

    // Release gate and wait for background worker to finish.
    release_gate(&gate);
    let deadline = Instant::now() + Duration::from_secs(15);
    while app.state.is_unlocking() && Instant::now() < deadline {
        let _ = ctx.run(raw_input(w, h), |ctx| {
            rep = app.render_logon_frame(ctx, t0);
        });
        std::thread::sleep(Duration::from_millis(10));
    }

    assert!(!app.state.is_unlocking(), "worker did not finish before timeout");
    assert_eq!(app.state.phase, LogonPhase::Done);
    assert!(app.state.should_close);
    assert_eq!(app.exit_code(), 0);
    assert!(
        !app.state.output_expanded,
        "Output panel must remain collapsed on full success"
    );
    assert!(
        app.state.output_buffer.lines().is_empty(),
        "RAM-only output buffer must be cleared on successful close"
    );
}

#[test]
fn s7_logon_async_failure_streams_output_auto_expands_and_continues_on_failure() {
    let vault = TempVault::new("s7-failure");
    let pin = "123456";
    seed_entry(
        vault.path(),
        "alpha-fail",
        pin,
        vec![ReceiverSpec {
            target: "broken".to_string(),
            argv: fail_receiver_argv(),
            tags: Vec::new(),
        }],
    );
    seed_entry(
        vault.path(),
        "beta-ok",
        pin,
        vec![ReceiverSpec {
            target: "healthy".to_string(),
            argv: ok_receiver_argv(),
            tags: Vec::new(),
        }],
    );

    let t0 = Instant::now();
    let state = LogonState::from_vault_result(Ok(vault.path().to_path_buf()), t0);
    let mut app = LogonUnlockApp::new_headless_async(state, Arc::new(MockOuter));
    let ctx = egui::Context::default();
    pin_vault_gui::kit::tokens::ensure_fonts_installed(&ctx);
    let (w, h) = (440.0, 360.0);

    let mut rep = FrameLayoutReport::default();
    let _ = ctx.run(raw_input(w, h), |ctx| {
        rep = app.render_logon_frame(ctx, t0);
    });

    app.state.pin_input = Zeroizing::new(pin.to_string());
    let unlock_pos = find_control_center(&rep, "logon:Unlock");
    let _ = click_logon(&ctx, &mut app, w, h, unlock_pos, t0);

    let deadline = Instant::now() + Duration::from_secs(15);
    while app.state.is_unlocking() && Instant::now() < deadline {
        let _ = ctx.run(raw_input(w, h), |ctx| {
            rep = app.render_logon_frame(ctx, t0);
        });
        std::thread::sleep(Duration::from_millis(10));
    }

    assert!(!app.state.is_unlocking(), "worker did not finish before timeout");
    assert!(
        matches!(app.state.phase, LogonPhase::Error { .. }),
        "expected Error phase on receiver failure, got {:?}",
        app.state.phase
    );
    assert!(!app.state.should_close);
    assert_eq!(app.exit_code(), ExitCode::ExecutionOrIo.as_i32());

    // Continue-on-failure: both alpha-fail (Failed) and beta-ok (Delivered) must be recorded.
    assert!(
        app.state
            .delivery_statuses
            .iter()
            .any(|(lbl, st)| lbl.contains("alpha-fail") && matches!(st, LogonDeliveryStatus::Failed(_))),
        "expected failed status for alpha-fail; got {:?}",
        app.state.delivery_statuses
    );
    assert!(
        app.state
            .delivery_statuses
            .iter()
            .any(|(lbl, st)| lbl.contains("beta-ok") && *st == LogonDeliveryStatus::Delivered),
        "continue-on-failure must still deliver beta-ok; got {:?}",
        app.state.delivery_statuses
    );

    // Output panel must auto-expand on failure and contain streamed stderr/stdout lines.
    assert!(
        app.state.output_expanded,
        "Output panel must auto-expand on delivery failure"
    );
    assert!(
        app.state.output_buffer.has_stderr(),
        "stderr from failing receiver must be captured"
    );
    assert!(
        app.state
            .output_buffer
            .lines()
            .iter()
            .any(|l| l.text.contains("receiver-failed")),
        "captured output must include failing receiver stderr"
    );
    assert!(
        app.state
            .output_buffer
            .lines()
            .iter()
            .any(|l| l.text.contains("worker-out")),
        "captured output must include healthy receiver stdout"
    );

    // Render error frame with expanded output box, then dismiss and verify RAM cleanup.
    let dismiss_h = 520.0;
    let _ = ctx.run(raw_input(w, dismiss_h), |ctx| {
        rep = app.render_logon_frame(ctx, t0);
    });
    assert_layout_clean(&rep, "S7 error with expanded output");

    let dismiss_pos = find_control_center(&rep, "logon:Dismiss");
    let _ = click_logon(&ctx, &mut app, w, dismiss_h, dismiss_pos, t0);
    assert!(app.state.should_close);
    assert!(
        app.state.output_buffer.lines().is_empty(),
        "RAM-only output buffer must be cleared on dismiss"
    );
}
