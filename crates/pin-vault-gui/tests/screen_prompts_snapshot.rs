//! Headless snapshot, geometry, and contract tests for Mode 2 (`--prompt-pin`, S6)
//! and Mode 3 (`--unlock-on-logon`, S7) in `screens::prompts`.

use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::epaint::ClippedShape;
use egui::{
    Context, Event, FontFamily, FontId, Id, Key, Modifiers, Pos2, RawInput, Rect, Shape, Vec2,
    ViewportCommand, ViewportInfo,
};
use pin_vault_core::delivery::{DeliveryOutputChunk, OutputStream};
use pin_vault_core::{
    store_entry, CoreError, EntryMetadata, ExitCode, OuterLayer, SecretBytes,
};
use pin_vault_gui::app::FrameLayoutReport;
use pin_vault_gui::kit::tokens::{
    apply_kit_theme, font_family_medium, Palette, ThemePreference, CONTROL_HEIGHT,
};
use pin_vault_gui::screens::prompts::{render_logon_unlock_ui, render_prompt_pin_ui};
use pin_vault_gui::state::{
    LogonDeliveryStatus, LogonPhase, LogonState, PinPromptState, SecretDeliverer,
};
use zeroize::Zeroizing;

struct MockOuter;
impl OuterLayer for MockOuter {
    fn wrap(&self, data: &[u8]) -> Result<Vec<u8>, CoreError> {
        Ok(data.to_vec())
    }
    fn unwrap(&self, data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
        Ok(Zeroizing::new(data.to_vec()))
    }
    fn layer_name(&self) -> &'static str {
        "mock-outer"
    }
}

struct BlockingOuter {
    entered: Arc<AtomicBool>,
    release: Arc<AtomicBool>,
}

impl OuterLayer for BlockingOuter {
    fn wrap(&self, data: &[u8]) -> Result<Vec<u8>, CoreError> {
        Ok(data.to_vec())
    }
    fn unwrap(&self, _data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
        self.entered.store(true, Ordering::SeqCst);
        while !self.release.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(2));
        }
        Err(CoreError::AuthFailed("cancelled test unlock".to_owned()))
    }
    fn layer_name(&self) -> &'static str {
        "blocking-outer"
    }
}

struct MockDeliverer;
impl SecretDeliverer for MockDeliverer {
    fn deliver(
        &self,
        _entry_name: &str,
        _argv: &[String],
        _secret: &SecretBytes,
    ) -> Result<(), CoreError> {
        Ok(())
    }
}

struct FailingWriter;
impl Write for FailingWriter {
    fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
        Err(io::Error::new(io::ErrorKind::BrokenPipe, "broken pipe"))
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct PromptFrameMetrics {
    rendered_texts: Vec<String>,
    primary_cta_count: usize,
    elapsed_ms: f64,
}

impl PromptFrameMetrics {
    fn contains_text(&self, needle: &str) -> bool {
        self.rendered_texts.iter().any(|t| t.contains(needle))
    }
}

fn walk_shapes(shapes: &[ClippedShape], f: &mut impl FnMut(Rect, &Shape)) {
    fn recurse(clip: Rect, shape: &Shape, f: &mut impl FnMut(Rect, &Shape)) {
        if let Shape::Vec(nested) = shape {
            for child in nested {
                recurse(clip, child, f);
            }
            return;
        }
        f(clip, shape);
    }
    for ClippedShape { clip_rect, shape } in shapes {
        recurse(*clip_rect, shape, f);
    }
}

fn assert_no_clipped_shapes(shapes: &[ClippedShape], screen: Rect, eps: f32) {
    walk_shapes(shapes, &mut |clip, shape| {
        if matches!(shape, Shape::Mesh(_) | Shape::Noop | Shape::Callback(_)) {
            return;
        }
        if let Shape::Rect(rect_shape) = shape {
            if rect_shape.blur_width > 0.0 {
                return;
            }
        }
        let v = shape.visual_bounding_rect();
        if !v.is_finite() || v.width() <= 0.0 || v.height() <= 0.0 || !clip.is_finite() {
            return;
        }
        assert!(
            v.min.x >= screen.min.x - eps && v.max.x <= screen.max.x + eps,
            "shape visual_rect {v:?} overflows screen horizontally {screen:?} (clip={clip:?})"
        );
        let is_unscrolled_full_viewport =
            (clip.min.y - screen.min.y).abs() <= eps && (clip.max.y - screen.max.y).abs() <= eps;
        if is_unscrolled_full_viewport {
            assert!(
                v.min.y >= screen.min.y - eps && v.max.y <= screen.max.y + eps,
                "unscrolled shape visual_rect {v:?} overflows screen vertically {screen:?}"
            );
        }
    });
}

fn assert_clean_rendered_copy(texts: &[String]) {
    for text in texts {
        for ch in text.chars() {
            let code = ch as u32;
            assert!(
                !(0x2190..=0x2BFF).contains(&code) && code != 0x203A,
                "rendered text {text:?} contains forbidden dingbat U+{code:04X}"
            );
        }
        assert!(
            !text.contains("DEMO"),
            "rendered text contains DEMO slop: {text:?}"
        );
        assert!(
            !text.contains("Encrypted on disk"),
            "rendered text contains forbidden placeholder slop: {text:?}"
        );
    }
}

fn assert_fonts_no_tofu(ctx: &Context, sample: &str) {
    let families = [
        ("regular-400", FontId::new(14.0, FontFamily::Proportional)),
        ("medium-500", FontId::new(14.0, font_family_medium())),
        ("mono-400", FontId::new(13.0, FontFamily::Monospace)),
    ];
    ctx.fonts(|fonts| {
        let mut locked = fonts.lock();
        for (name, font_id) in &families {
            let font = locked.fonts.font(font_id);
            for ch in sample.chars().filter(|c| !c.is_whitespace()) {
                assert!(
                    font.has_glyph(ch),
                    "font `{name}` rendered .notdef tofu (glyph_id == 0) for {ch:?}"
                );
            }
        }
    });
}

fn run_frame(
    ctx: &Context,
    size: Vec2,
    pref: ThemePreference,
    mut draw: impl FnMut(&Context, &Palette),
) -> PromptFrameMetrics {
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    let palette = apply_kit_theme(ctx, pref);

    for _ in 0..2 {
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| draw(ctx, &palette),
        );
    }

    let start = Instant::now();
    let output = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |ctx| draw(ctx, &palette),
    );
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;

    assert_no_clipped_shapes(&output.shapes, screen, 2.0);

    let mut rendered_texts = Vec::new();
    let mut primary_cta_count = 0usize;

    walk_shapes(&output.shapes, &mut |_clip, shape| match shape {
        Shape::Text(text_shape) => {
            let s = text_shape.galley.text().trim();
            if !s.is_empty() {
                rendered_texts.push(s.to_owned());
            }
        }
        Shape::Rect(rect_shape)
            if rect_shape.blur_width == 0.0
                && (rect_shape.fill == palette.primary
                    || rect_shape.fill == palette.primary_container)
                && (rect_shape.rect.height() - CONTROL_HEIGHT).abs() <= 2.0
                && rect_shape.rect.width() >= CONTROL_HEIGHT =>
        {
            primary_cta_count += 1;
        }
        _ => {}
    });

    assert_clean_rendered_copy(&rendered_texts);

    PromptFrameMetrics {
        rendered_texts,
        primary_cta_count,
        elapsed_ms,
    }
}

struct TempVault {
    dir: PathBuf,
}

impl TempVault {
    fn new(tag: &str) -> Self {
        let unique = format!(
            "pv-screen-prompts-{tag}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let dir = std::env::temp_dir().join(unique);
        std::fs::create_dir_all(&dir).unwrap();
        Self { dir }
    }

    fn seed_dummy_entry(&self, name: &str) {
        let meta = EntryMetadata::new_v2(
            true,
            Some("token".to_owned()),
            Some("GitHub token".to_owned()),
            vec!["ci".to_owned()],
            None,
            Some("gh-cli".to_owned()),
        )
        .unwrap();
        store_entry(&self.dir, name, b"wrapped-test-payload", &meta).unwrap();
    }
}

impl Drop for TempVault {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn push_test_output(state: &mut LogonState) {
    state.output_buffer.push_chunk(&DeliveryOutputChunk {
        entry: "github-ci-pat".to_owned(),
        target: "gh-cli".to_owned(),
        stream: OutputStream::Stdout,
        data: Zeroizing::new(b"Token accepted\n".to_vec()),
    });
    state.output_buffer.push_chunk(&DeliveryOutputChunk {
        entry: "docker-token".to_owned(),
        target: "docker".to_owned(),
        stream: OutputStream::Stderr,
        data: Zeroizing::new(b"Daemon offline\n".to_vec()),
    });
}

#[test]
fn prompt_pin_default_and_error_fit_themes_and_viewports() {
    let ctx = Context::default();
    let themes = [("light", ThemePreference::Light), ("dark", ThemePreference::Dark)];
    let viewports = [
        ("400x230", Vec2::new(400.0, 230.0)),
        ("360x200", Vec2::new(360.0, 200.0)),
    ];

    for (state_name, err_msg) in [("default", None), ("error", Some("Enter a PIN."))] {
        for (theme_name, pref) in themes {
            for (vp_name, size) in viewports {
                let mut state = PinPromptState::new("pin-vault PIN".to_owned(), Some(2));
                state.error = err_msg.map(str::to_owned);
                let mut focus_armed = false;
                let mut sink = Vec::new();
                let mut report = FrameLayoutReport::default();

                let metrics = run_frame(&ctx, size, pref, |ctx, p| {
                    report = FrameLayoutReport::new(ctx.screen_rect());
                    render_prompt_pin_ui(ctx, &mut state, p, &mut focus_armed, &mut sink, &mut report);
                });

                assert!(
                    report.clipped_or_empty_controls.is_empty(),
                    "prompt_pin {state_name}/{theme_name}/{vp_name} clipped: {:?}",
                    report.clipped_or_empty_controls
                );
                assert_eq!(
                    metrics.primary_cta_count, 1,
                    "prompt_pin {state_name}/{theme_name}/{vp_name} expected 1 Primary CTA, got {}",
                    metrics.primary_cta_count
                );
                assert!(metrics.contains_text("pin-vault PIN"));
                assert!(metrics.contains_text("2 entries"));
                assert!(metrics.contains_text("Unlock"));
                assert!(metrics.contains_text("Cancel"));
                if let Some(err) = err_msg {
                    assert!(metrics.contains_text(err));
                }
                assert!(
                    metrics.elapsed_ms < 25.0,
                    "prompt_pin {state_name}/{theme_name}/{vp_name} took {:.2} ms",
                    metrics.elapsed_ms
                );
            }
        }
    }

    assert_fonts_no_tofu(&ctx, "pin-vault PIN Unlock Cancel 2 entries Enter a PIN.");
}

#[test]
fn prompt_pin_preserves_stdout_exit_codes_zeroizing_undoer_and_shortcuts() {
    let ctx = Context::default();
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 230.0));
    let palette = apply_kit_theme(&ctx, ThemePreference::Light);
    let pin_id = Id::new("prompt_pin_input");

    // 1) Type PIN, verify undoer wiped, submit with Enter -> stdout "<PIN>\n", exit 0, zeroized.
    let mut state = PinPromptState::new("Unlock Vault".to_owned(), Some(1));
    let mut focus_armed = true;
    let mut out = Vec::new();
    let mut report = FrameLayoutReport::default();

    let _ = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |ctx| {
            report = FrameLayoutReport::new(ctx.screen_rect());
            render_prompt_pin_ui(ctx, &mut state, &palette, &mut focus_armed, &mut out, &mut report);
        },
    );
    let _ = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            events: vec![Event::Text("739201".to_owned())],
            ..Default::default()
        },
        |ctx| {
            report = FrameLayoutReport::new(ctx.screen_rect());
            render_prompt_pin_ui(ctx, &mut state, &palette, &mut focus_armed, &mut out, &mut report);
        },
    );

    let undoer_empty = ctx.memory_mut(|mem| {
        let mut te = mem
            .data
            .get_temp::<egui::widgets::text_edit::TextEditState>(pin_id)
            .expect("prompt TextEditState exists");
        let before = format!("{:?}", te.undoer());
        te.clear_undoer();
        let after = format!("{:?}", te.undoer());
        before == after
    });
    assert!(undoer_empty, "prompt PIN field must clear undoer every frame");

    let _ = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            events: vec![Event::Key {
                key: Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            ..Default::default()
        },
        |ctx| {
            report = FrameLayoutReport::new(ctx.screen_rect());
            render_prompt_pin_ui(ctx, &mut state, &palette, &mut focus_armed, &mut out, &mut report);
        },
    );

    assert_eq!(out, b"739201\n");
    assert_eq!(state.exit_code, ExitCode::Success.as_i32());
    assert!(state.should_close);
    assert!(state.pin_input.is_empty(), "PIN buffer must be zeroized on submit");

    // 2) Esc cancels -> exit 77, nothing written, zeroized.
    let mut cancel_state = PinPromptState::new("Unlock Vault".to_owned(), None);
    cancel_state.pin_input = Zeroizing::new("secret".to_owned());
    let mut cancel_out = Vec::new();
    let _ = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            events: vec![Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            ..Default::default()
        },
        |ctx| {
            report = FrameLayoutReport::new(ctx.screen_rect());
            render_prompt_pin_ui(
                ctx,
                &mut cancel_state,
                &palette,
                &mut focus_armed,
                &mut cancel_out,
                &mut report,
            );
        },
    );
    assert!(cancel_out.is_empty());
    assert_eq!(cancel_state.exit_code, ExitCode::AuthFailed.as_i32());
    assert_eq!(cancel_state.exit_code, 77);
    assert!(cancel_state.should_close);
    assert!(cancel_state.pin_input.is_empty());

    // 3) Writer I/O error -> ExitCode::ExecutionOrIo, zeroized, error shown.
    let mut io_state = PinPromptState::new("Unlock Vault".to_owned(), None);
    io_state.pin_input = Zeroizing::new("123456".to_owned());
    let mut fail_writer = FailingWriter;
    assert!(!io_state.submit(&mut fail_writer));
    assert_eq!(io_state.exit_code, ExitCode::ExecutionOrIo.as_i32());
    assert!(io_state.pin_input.is_empty());
    assert!(io_state.error.is_some());
}

#[test]
fn logon_unlock_all_phases_fit_themes_and_viewports() {
    let ctx = Context::default();
    let vault = TempVault::new("phases");
    vault.seed_dummy_entry("github-ci-pat");
    vault.seed_dummy_entry("docker-token");

    let themes = [("light", ThemePreference::Light), ("dark", ThemePreference::Dark)];
    let viewports = [
        ("460x260", Vec2::new(460.0, 260.0)),
        ("400x230", Vec2::new(400.0, 230.0)),
        ("360x200", Vec2::new(360.0, 200.0)),
    ];
    let outer = MockOuter;
    let deliverer = MockDeliverer;

    // 1) EmptyNotice (also verify 1500ms auto-close)
    {
        let empty_vault = TempVault::new("empty");
        let start = Instant::now();
        let mut state = LogonState::from_vault_result(Ok(empty_vault.dir.clone()), start);
        assert!(matches!(state.phase, LogonPhase::EmptyNotice { .. }));

        for (theme_name, pref) in themes {
            for (vp_name, size) in viewports {
                let mut focus_armed = false;
                let mut report = FrameLayoutReport::default();
                let metrics = run_frame(&ctx, size, pref, |ctx, p| {
                    report = FrameLayoutReport::new(ctx.screen_rect());
                    render_logon_unlock_ui(
                        ctx,
                        &mut state,
                        p,
                        &mut focus_armed,
                        &outer,
                        &deliverer,
                        &mut report,
                    );
                });
                assert!(
                    report.clipped_or_empty_controls.is_empty(),
                    "logon empty/{theme_name}/{vp_name} clipped: {:?}",
                    report.clipped_or_empty_controls
                );
                assert!(metrics.primary_cta_count <= 1);
                assert!(metrics.contains_text("Vault is empty — nothing to unlock."));
                assert!(metrics.contains_text("Close"));
            }
        }

        state.tick(start + Duration::from_millis(1499));
        assert!(!state.should_close);
        state.tick(start + Duration::from_millis(1500));
        assert!(state.should_close);
        assert_eq!(state.exit_code, ExitCode::Success.as_i32());
        assert!(matches!(state.phase, LogonPhase::Done));
    }

    // 2) PromptPin (Attempt 1 of 3 + retry Attempt 2 of 3 with inline error)
    for (label, attempts_used, err) in [
        ("prompt-default", 0u8, None),
        ("prompt-retry", 1u8, Some("Incorrect PIN. 2 attempts left.")),
    ] {
        let mut state = LogonState::from_vault_result(Ok(vault.dir.clone()), Instant::now());
        state.phase = LogonPhase::PromptPin {
            attempts_used,
            max_attempts: 3,
            error: err.map(str::to_owned),
        };
        for (theme_name, pref) in themes {
            for (vp_name, size) in viewports {
                let mut focus_armed = false;
                let mut report = FrameLayoutReport::default();
                let metrics = run_frame(&ctx, size, pref, |ctx, p| {
                    report = FrameLayoutReport::new(ctx.screen_rect());
                    render_logon_unlock_ui(
                        ctx,
                        &mut state,
                        p,
                        &mut focus_armed,
                        &outer,
                        &deliverer,
                        &mut report,
                    );
                });
                assert!(
                    report.clipped_or_empty_controls.is_empty(),
                    "logon {label}/{theme_name}/{vp_name} clipped: {:?}",
                    report.clipped_or_empty_controls
                );
                assert_eq!(metrics.primary_cta_count, 1);
                assert!(metrics.contains_text("Unlock PinVault"));
                let expected_badge =
                    format!("2 entries · Attempt {} of 3", attempts_used + 1);
                assert!(metrics.contains_text(&expected_badge));
                if let Some(msg) = err {
                    assert!(metrics.contains_text(msg));
                }
            }
        }
    }

    // 3) Error phase (with delivery list + collapsible output)
    {
        let mut state = LogonState::from_vault_result(Ok(vault.dir.clone()), Instant::now());
        state.phase = LogonPhase::Error {
            title: "Unlock errors".to_owned(),
            message: "docker-token: receiver exited with status 1".to_owned(),
            exit_code: ExitCode::ExecutionOrIo.as_i32(),
        };
        state.delivery_statuses = vec![
            ("github-ci-pat".to_owned(), LogonDeliveryStatus::Delivered),
            (
                "docker-token".to_owned(),
                LogonDeliveryStatus::Failed("Daemon offline".to_owned()),
            ),
        ];
        push_test_output(&mut state);
        state.output_expanded = false;

        for (theme_name, pref) in themes {
            for (vp_name, size) in viewports {
                let mut focus_armed = false;
                let mut report = FrameLayoutReport::default();
                let metrics = run_frame(&ctx, size, pref, |ctx, p| {
                    report = FrameLayoutReport::new(ctx.screen_rect());
                    render_logon_unlock_ui(
                        ctx,
                        &mut state,
                        p,
                        &mut focus_armed,
                        &outer,
                        &deliverer,
                        &mut report,
                    );
                });
                assert!(
                    report.clipped_or_empty_controls.is_empty(),
                    "logon error/{theme_name}/{vp_name} clipped: {:?}",
                    report.clipped_or_empty_controls
                );
                assert!(metrics.primary_cta_count <= 1);
                assert!(metrics.contains_text("Unlock errors"));
                assert!(metrics.contains_text("Error"));
                assert!(metrics.contains_text("github-ci-pat"));
            }
        }

        // Verify Error view without long delivery rows displays Dismiss above the fold at 360x200.
        let mut compact_err = LogonState::from_vault_result(
            Err(CoreError::NotFound("vault missing".to_owned())),
            Instant::now(),
        );
        let mut focus_armed = false;
        let mut compact_report = FrameLayoutReport::default();
        let compact_metrics =
            run_frame(&ctx, Vec2::new(360.0, 200.0), ThemePreference::Light, |ctx, p| {
                compact_report = FrameLayoutReport::new(ctx.screen_rect());
                render_logon_unlock_ui(
                    ctx,
                    &mut compact_err,
                    p,
                    &mut focus_armed,
                    &outer,
                    &deliverer,
                    &mut compact_report,
                );
            });
        assert!(compact_report.clipped_or_empty_controls.is_empty());
        assert!(compact_metrics.contains_text("Dismiss"));
    }

    // 4) Done phase
    {
        let mut state = LogonState::from_vault_result(Ok(vault.dir.clone()), Instant::now());
        state.phase = LogonPhase::Done;
        state.last_batch_summary = Some("2 delivered".to_owned());

        for (theme_name, pref) in themes {
            for (vp_name, size) in viewports {
                let mut focus_armed = false;
                let mut report = FrameLayoutReport::default();
                let metrics = run_frame(&ctx, size, pref, |ctx, p| {
                    report = FrameLayoutReport::new(ctx.screen_rect());
                    render_logon_unlock_ui(
                        ctx,
                        &mut state,
                        p,
                        &mut focus_armed,
                        &outer,
                        &deliverer,
                        &mut report,
                    );
                });
                assert!(
                    report.clipped_or_empty_controls.is_empty(),
                    "logon done/{theme_name}/{vp_name} clipped: {:?}",
                    report.clipped_or_empty_controls
                );
                assert!(metrics.primary_cta_count <= 1);
                assert!(metrics.contains_text("2 delivered"));
                assert!(metrics.contains_text("Unlocked"));
            }
        }
    }

    assert_fonts_no_tofu(
        &ctx,
        "PinVault Unlock Vault is empty — nothing to unlock. Attempt 1 of 3 · Delivered Failed",
    );
}

#[test]
fn logon_unlock_running_renders_progress_delivery_output_and_guards_close() {
    let ctx = Context::default();
    let vault = TempVault::new("running");
    vault.seed_dummy_entry("github-ci-pat");

    let entered = Arc::new(AtomicBool::new(false));
    let release = Arc::new(AtomicBool::new(false));
    let blocking = Arc::new(BlockingOuter {
        entered: Arc::clone(&entered),
        release: Arc::clone(&release),
    });

    let mut state = LogonState::from_vault_result(Ok(vault.dir.clone()), Instant::now());
    state.set_async_outer(blocking);
    state.pin_input = Zeroizing::new("123456".to_owned());
    assert!(state.submit_pin_async(None));
    assert!(state.is_unlocking());

    let wait_start = Instant::now();
    while !entered.load(Ordering::SeqCst) && wait_start.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(entered.load(Ordering::SeqCst), "worker should enter blocking outer");
    let _ = state.poll_worker();

    state.progress_message = Some("Delivering github-ci-pat...".to_owned());
    state.delivery_statuses = vec![
        ("github-ci-pat".to_owned(), LogonDeliveryStatus::Delivering),
        ("docker-token".to_owned(), LogonDeliveryStatus::Skipped),
    ];
    push_test_output(&mut state);
    state.output_expanded = false;

    let outer = MockOuter;
    let deliverer = MockDeliverer;
    let themes = [("light", ThemePreference::Light), ("dark", ThemePreference::Dark)];
    let viewports = [
        ("400x230", Vec2::new(400.0, 230.0)),
        ("360x200", Vec2::new(360.0, 200.0)),
    ];

    for (theme_name, pref) in themes {
        for (vp_name, size) in viewports {
            let mut focus_armed = false;
            let mut report = FrameLayoutReport::default();
            let metrics = run_frame(&ctx, size, pref, |ctx, p| {
                report = FrameLayoutReport::new(ctx.screen_rect());
                render_logon_unlock_ui(
                    ctx,
                    &mut state,
                    p,
                    &mut focus_armed,
                    &outer,
                    &deliverer,
                    &mut report,
                );
            });
            assert!(
                report.clipped_or_empty_controls.is_empty(),
                "logon running/{theme_name}/{vp_name} clipped: {:?}",
                report.clipped_or_empty_controls
            );
            assert!(
                metrics.primary_cta_count <= 1,
                "logon running/{theme_name}/{vp_name} primary CTAs: {}",
                metrics.primary_cta_count
            );
            assert!(metrics.contains_text("Delivering github-ci-pat..."));
            assert!(metrics.contains_text("Delivering"));
        }
    }

    // Also verify expanded collapsible output box renders lines with zero clipping at 460x320.
    state.output_expanded = true;
    let mut focus_armed = false;
    let mut expanded_report = FrameLayoutReport::default();
    let expanded_metrics = run_frame(&ctx, Vec2::new(460.0, 320.0), ThemePreference::Dark, |ctx, p| {
        expanded_report = FrameLayoutReport::new(ctx.screen_rect());
        render_logon_unlock_ui(
            ctx,
            &mut state,
            p,
            &mut focus_armed,
            &outer,
            &deliverer,
            &mut expanded_report,
        );
    });
    assert!(expanded_report.clipped_or_empty_controls.is_empty());
    assert!(expanded_metrics.contains_text("Output"));
    assert!(expanded_metrics.contains_text("Skipped"));

    // Verify CancelClose guard when viewport close is requested while running.
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 230.0));
    let palette = apply_kit_theme(&ctx, ThemePreference::Dark);
    let mut raw = RawInput {
        screen_rect: Some(screen),
        ..Default::default()
    };
    raw.viewports.insert(
        raw.viewport_id,
        ViewportInfo {
            events: vec![egui::ViewportEvent::Close],
            ..Default::default()
        },
    );
    let captured_cmds = Arc::new(Mutex::new(Vec::new()));
    let mut focus_armed = false;
    let mut report = FrameLayoutReport::new(screen);
    let output = ctx.run(raw, |ctx| {
        render_logon_unlock_ui(
            ctx,
            &mut state,
            &palette,
            &mut focus_armed,
            &outer,
            &deliverer,
            &mut report,
        );
    });
    for v in output.viewport_output.values() {
        captured_cmds.lock().unwrap().extend(v.commands.clone());
    }
    assert!(
        captured_cmds
            .lock()
            .unwrap()
            .contains(&ViewportCommand::CancelClose),
        "closing while unlocking must emit ViewportCommand::CancelClose"
    );
    assert!(!state.should_close, "must not close while worker is active");

    // Release worker so background thread terminates cleanly.
    release.store(true, Ordering::SeqCst);
    let finish_start = Instant::now();
    while state.is_unlocking() && finish_start.elapsed() < Duration::from_secs(2) {
        state.poll_worker();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(!state.is_unlocking());
}
