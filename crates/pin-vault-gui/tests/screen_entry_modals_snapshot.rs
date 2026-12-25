//! Headless snapshot, geometry, theme, accessibility, and interaction tests for Zone B entry modals.

use std::time::Instant;

use egui::epaint::ClippedShape;
use egui::{Context, Event, Key, Modifiers, Pos2, RawInput, Rect, Shape, Vec2};
use pin_vault_core::meta::{ReceiverMetadata, VaultEntryInfo};
use pin_vault_core::{CoreError, OuterLayer};
use pin_vault_gui::kit::tokens::{apply_kit_theme, Palette, ThemePreference, CONTROL_HEIGHT};
use pin_vault_gui::screens::modals_entry::render_entry_modals;
use pin_vault_gui::state::{
    ActiveDialog, AddEntryForm, DialogStep, ReceiverDraft, UpdateEntryForm, VaultUiState,
};
use zeroize::Zeroizing;

struct NoopOuterLayer;

impl OuterLayer for NoopOuterLayer {
    fn wrap(&self, plaintext: &[u8]) -> Result<Vec<u8>, CoreError> {
        Ok(plaintext.to_vec())
    }

    fn unwrap(&self, wrapped: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
        Ok(Zeroizing::new(wrapped.to_vec()))
    }

    fn layer_name(&self) -> &'static str {
        "test-noop"
    }
}

struct ModalSnapshot {
    rendered_texts: Vec<String>,
    primary_cta_rects: Vec<Rect>,
    has_close_button: bool,
    elapsed_ms: f64,
}

impl ModalSnapshot {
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
        assert!(!text.contains("DEMO"), "rendered text contains DEMO slop: {text:?}");
        assert!(
            !text.contains("Encrypted on disk"),
            "rendered text contains forbidden placeholder slop: {text:?}"
        );
    }
}

fn run_modal_frame(
    ctx: &Context,
    size: Vec2,
    pref: ThemePreference,
    state: &mut VaultUiState,
    focus_armed: &mut bool,
) -> ModalSnapshot {
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    let palette: Palette = apply_kit_theme(ctx, pref);
    let outer = NoopOuterLayer;

    // Warm passes so centered ModalSheet layout settles.
    for _ in 0..2 {
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE.fill(palette.surface))
                    .show(ctx, |_ui| {});
                let handled = render_entry_modals(ctx, state, &palette, &outer, focus_armed);
                assert!(handled, "expected render_entry_modals to handle active dialog");
            },
        );
    }

    let start = Instant::now();
    let output = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE.fill(palette.surface))
                .show(ctx, |_ui| {});
            let handled = render_entry_modals(ctx, state, &palette, &outer, focus_armed);
            assert!(handled, "expected render_entry_modals to handle active dialog");
        },
    );
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;

    assert_no_clipped_shapes(&output.shapes, screen, 2.0);

    let mut rendered_texts = Vec::new();
    let mut primary_cta_rects = Vec::new();
    let mut close_diagonals = 0usize;

    walk_shapes(&output.shapes, &mut |_clip, shape| match shape {
        Shape::Text(text_shape) => {
            let s = text_shape.galley.text().trim();
            if !s.is_empty() {
                rendered_texts.push(s.to_owned());
            }
        }
        Shape::LineSegment { points: [a, b], .. } => {
            let dx = (b.x - a.x).abs();
            let dy = (b.y - a.y).abs();
            if (dx - dy).abs() <= 1.5 && (4.0..=16.0).contains(&dx) {
                close_diagonals += 1;
            }
        }
        Shape::Rect(rect_shape)
            if rect_shape.blur_width == 0.0
                && (rect_shape.fill == palette.primary
                    || rect_shape.fill == palette.primary_container)
                && (rect_shape.rect.height() - CONTROL_HEIGHT).abs() <= 2.0
                && rect_shape.rect.width() >= CONTROL_HEIGHT =>
        {
            primary_cta_rects.push(rect_shape.rect);
        }
        _ => {}
    });

    assert_clean_rendered_copy(&rendered_texts);

    let has_close_button = close_diagonals >= 2;

    ModalSnapshot {
        rendered_texts,
        primary_cta_rects,
        has_close_button,
        elapsed_ms,
    }
}

fn sample_entry() -> VaultEntryInfo {
    VaultEntryInfo {
        name: "github-ci-pat".to_owned(),
        format: Some("pin-vault4".to_owned()),
        receiver_present: Some(true),
        kind: Some("token".to_owned()),
        description: Some("CI deployment token".to_owned()),
        tags: vec!["ci".to_owned(), "prod".to_owned()],
        expects: Some("GitHub fine-grained PAT".to_owned()),
        receiver_target: Some("gh-cli".to_owned()),
        receiver_command: Some("gh auth login --with-token".to_owned()),
        receivers: vec![ReceiverMetadata {
            target: "gh-cli".to_owned(),
            command: "gh auth login --with-token".to_owned(),
            tags: vec!["ci".to_owned()],
            binding: Default::default(),
            payload_mode: Default::default(),
        }],
    }
}

fn make_test_state(populated: bool) -> VaultUiState {
    let dir = std::env::temp_dir().join(format!(
        "pin_vault_entry_modal_snap_{}_{}",
        std::process::id(),
        if populated { "pop" } else { "empty" }
    ));
    let _ = std::fs::create_dir_all(&dir);
    let mut state = VaultUiState::load(dir).expect("load empty vault state");
    if populated {
        state.entries = vec![sample_entry()];
    }
    state
}

struct ModalCase {
    name: &'static str,
    populated: bool,
    build_dialog: fn() -> ActiveDialog,
    expected_title: &'static str,
    expected_sub: &'static str,
    expected_ctas: usize,
}

#[test]
fn entry_modals_render_cleanly_across_all_states_and_themes() {
    let cases = [
        ModalCase {
            name: "add_form",
            populated: false,
            build_dialog: || {
                let mut form = AddEntryForm::new();
                form.name = "github-ci-pat".to_owned();
                form.description = "CI token".to_owned();
                ActiveDialog::AddEntry(form)
            },
            expected_title: "Add entry",
            expected_sub: "Store a secret or login locally behind your vault PIN.",
            expected_ctas: 1,
        },
        ModalCase {
            name: "add_pin_empty_vault",
            populated: false,
            build_dialog: || {
                let mut form = AddEntryForm::new();
                form.name = "github-ci-pat".to_owned();
                form.step = DialogStep::Pin;
                ActiveDialog::AddEntry(form)
            },
            expected_title: "Confirm with Vault PIN",
            expected_sub: "Create a vault PIN",
            expected_ctas: 1,
        },
        ModalCase {
            name: "add_pin_populated_vault",
            populated: true,
            build_dialog: || {
                let mut form = AddEntryForm::new();
                form.name = "docker-registry".to_owned();
                form.step = DialogStep::Pin;
                ActiveDialog::AddEntry(form)
            },
            expected_title: "Confirm with Vault PIN",
            expected_sub: "Enter your vault PIN",
            expected_ctas: 1,
        },
        ModalCase {
            name: "update_form",
            populated: true,
            build_dialog: || ActiveDialog::UpdateEntry(UpdateEntryForm::from_entry(&sample_entry())),
            expected_title: "Edit github-ci-pat",
            expected_sub: "Update details, note, or connected apps.",
            expected_ctas: 1,
        },
        ModalCase {
            name: "update_pin",
            populated: true,
            build_dialog: || {
                let mut form = UpdateEntryForm::from_entry(&sample_entry());
                form.step = DialogStep::Pin;
                ActiveDialog::UpdateEntry(form)
            },
            expected_title: "Confirm with Vault PIN",
            expected_sub: "Enter your vault PIN to update 'github-ci-pat'.",
            expected_ctas: 1,
        },
        ModalCase {
            name: "remove_step1",
            populated: true,
            build_dialog: || ActiveDialog::RemoveEntry {
                entry_name: "github-ci-pat".to_owned(),
                step: DialogStep::Form,
                pin: Zeroizing::new(String::new()),
                confirmed: false,
                error: None,
            },
            expected_title: "Remove github-ci-pat",
            expected_sub: "Confirm permanent removal from this device.",
            expected_ctas: 0,
        },
        ModalCase {
            name: "remove_step2",
            populated: true,
            build_dialog: || ActiveDialog::RemoveEntry {
                entry_name: "github-ci-pat".to_owned(),
                step: DialogStep::Pin,
                pin: Zeroizing::new(String::new()),
                confirmed: true,
                error: None,
            },
            expected_title: "Delete github-ci-pat",
            expected_sub: "Enter your vault PIN to delete permanently.",
            expected_ctas: 0,
        },
        ModalCase {
            name: "repin",
            populated: true,
            build_dialog: || ActiveDialog::Repin {
                old_pin: Zeroizing::new(String::new()),
                new_pin: Zeroizing::new(String::new()),
                confirm_pin: Zeroizing::new(String::new()),
                error: None,
            },
            expected_title: "Change vault PIN",
            expected_sub: "Re-encrypt 1 vault entry",
            expected_ctas: 1,
        },
    ];

    for (theme_name, pref) in [("light", ThemePreference::Light), ("dark", ThemePreference::Dark)] {
        for (vp_name, size) in [
            ("desktop", Vec2::new(960.0, 620.0)),
            ("compact", Vec2::new(700.0, 440.0)),
        ] {
            for case in &cases {
                let ctx = Context::default();
                let mut state = make_test_state(case.populated);
                state.active_dialog = (case.build_dialog)();
                let mut focus_armed = true;

                let snap = run_modal_frame(&ctx, size, pref, &mut state, &mut focus_armed);

                assert!(
                    snap.contains_text(case.expected_title),
                    "{}/{theme_name}/{vp_name} missing title {:?}; texts={:?}",
                    case.name,
                    case.expected_title,
                    snap.rendered_texts
                );
                assert!(
                    snap.contains_text(case.expected_sub),
                    "{}/{theme_name}/{vp_name} missing subtitle {:?}; texts={:?}",
                    case.name,
                    case.expected_sub,
                    snap.rendered_texts
                );
                assert!(
                    snap.has_close_button,
                    "{}/{theme_name}/{vp_name} missing accessible Close dialog button",
                    case.name
                );
                assert!(
                    snap.primary_cta_rects.len() <= 1,
                    "{}/{theme_name}/{vp_name} exceeded 1 Primary CTA: {}",
                    case.name,
                    snap.primary_cta_rects.len()
                );
                if vp_name == "desktop" {
                    assert_eq!(
                        snap.primary_cta_rects.len(),
                        case.expected_ctas,
                        "{}/{theme_name}/{vp_name} unexpected Primary CTA count; texts={:?}",
                        case.name,
                        snap.rendered_texts
                    );
                }
                assert!(
                    snap.elapsed_ms < 25.0,
                    "{}/{theme_name}/{vp_name} frame took {:.2} ms",
                    case.name,
                    snap.elapsed_ms
                );
            }
        }
    }
}

#[test]
fn add_and_update_forms_expose_disclosure_cards_quick_kind_chips_and_cached_probe() {
    // 1. Add Entry renders Slice 6b progressive disclosure controls.
    let ctx = Context::default();
    let mut state = make_test_state(false);
    state.active_dialog = ActiveDialog::AddEntry(AddEntryForm::new());
    let mut focus_armed = true;

    let snap = run_modal_frame(
        &ctx,
        Vec2::new(960.0, 620.0),
        ThemePreference::Light,
        &mut state,
        &mut focus_armed,
    );
    for expected in ["Secret", "Login", "Name", "Value", "Note & tags", "Additional values", "Receiver commands", "Save entry"] {
        assert!(
            snap.contains_text(expected),
            "missing Add modal control {expected:?}; texts={:?}",
            snap.rendered_texts
        );
    }

    // 2. Update Entry shows quick kind chips, disclosure card, Note FieldPatch, and cached PATH probe.
    let ctx_upd = Context::default();
    let mut upd_state = make_test_state(true);
    let mut upd_form = UpdateEntryForm::from_entry(&sample_entry());
    upd_form.receivers_section_open = true;
    upd_form.receivers = vec![ReceiverDraft {
        target: "local".to_owned(),
        command: "sh -c cat".to_owned(),
        tags_csv: "dev".to_owned(),
    }];
    upd_state.active_dialog = ActiveDialog::UpdateEntry(upd_form);
    let mut upd_focus = true;

    let upd_snap = run_modal_frame(
        &ctx_upd,
        Vec2::new(960.0, 620.0),
        ThemePreference::Dark,
        &mut upd_state,
        &mut upd_focus,
    );
    for chip in ["token", "api-key", "ssh-key", "password", "Note & tags", "Keep current"] {
        assert!(
            upd_snap.contains_text(chip),
            "missing chip {chip:?}; texts={:?}",
            upd_snap.rendered_texts
        );
    }
    assert!(upd_snap.contains_text("Receiver commands"));
    assert!(upd_snap.contains_text("Add app"));
    assert!(upd_snap.contains_text("WSL preset"));

    let probes_after_first = upd_state.receiver_probe_cache.probe_count();
    assert_eq!(
        probes_after_first, 1,
        "expected exactly 1 cached PATH probe for `sh`"
    );

    let _ = run_modal_frame(
        &ctx_upd,
        Vec2::new(960.0, 620.0),
        ThemePreference::Dark,
        &mut upd_state,
        &mut upd_focus,
    );
    assert_eq!(
        upd_state.receiver_probe_cache.probe_count(),
        probes_after_first,
        "ReceiverProbeCache must not re-probe on subsequent frames"
    );
}

#[test]
fn escape_steps_back_from_pin_and_closes_from_form() {
    let ctx = Context::default();
    let palette = apply_kit_theme(&ctx, ThemePreference::Dark);
    let outer = NoopOuterLayer;
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(960.0, 620.0));

    let mut state = make_test_state(true);
    state.active_dialog = ActiveDialog::RemoveEntry {
        entry_name: "github-ci-pat".to_owned(),
        step: DialogStep::Pin,
        pin: Zeroizing::new("123456".to_owned()),
        confirmed: true,
        error: None,
    };
    let mut focus_armed = false;

    let esc_input = RawInput {
        screen_rect: Some(screen),
        events: vec![Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
        ..Default::default()
    };

    // First Esc on Step 2 (Pin) returns to Step 1 (Form) and zeroizes PIN.
    let _ = ctx.run(esc_input.clone(), |ctx| {
        let _ = render_entry_modals(ctx, &mut state, &palette, &outer, &mut focus_armed);
    });
    match &state.active_dialog {
        ActiveDialog::RemoveEntry { step, pin, .. } => {
            assert_eq!(*step, DialogStep::Form);
            assert!(pin.is_empty(), "PIN must be zeroized on Back");
        }
        _ => panic!("expected RemoveEntry to step back to Form"),
    }

    // Second Esc on Step 1 (Form) closes the modal.
    let _ = ctx.run(esc_input, |ctx| {
        let _ = render_entry_modals(ctx, &mut state, &palette, &outer, &mut focus_armed);
    });
    assert!(
        matches!(state.active_dialog, ActiveDialog::None),
        "expected Esc on Form step to close dialog"
    );
}

#[test]
fn update_modal_clear_then_replace_chip_switches_note_patch_to_set() {
    use pin_vault_gui::state::FieldPatch;
    let ctx = Context::default();
    let mut state = make_test_state(true);
    state.active_dialog = ActiveDialog::UpdateEntry(UpdateEntryForm::from_entry(&sample_entry()));
    let mut focus_armed = false;

    let _ = run_modal_frame(&ctx, Vec2::new(960.0, 620.0), ThemePreference::Light, &mut state, &mut focus_armed);
    let click_label = |state: &mut VaultUiState, label: &str| {
        let mut focus = false;
        let out = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(960.0, 620.0))),
                ..Default::default()
            },
            |ctx| {
                let palette = apply_kit_theme(ctx, ThemePreference::Light);
                render_entry_modals(ctx, state, &palette, &NoopOuterLayer, &mut focus);
            },
        );
        let mut pos = None;
        fn find(shape: &egui::Shape, label: &str, out: &mut Option<Pos2>) {
            match shape {
                egui::Shape::Text(t) if t.galley.job.text.trim() == label => {
                    *out = Some(t.visual_bounding_rect().center());
                }
                egui::Shape::Vec(v) => v.iter().for_each(|c| find(c, label, out)),
                _ => {}
            }
        }
        for cs in &out.shapes {
            find(&cs.shape, label, &mut pos);
        }
        let target = pos.unwrap_or_else(|| panic!("chip {label:?} not found"));
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(960.0, 620.0))),
                events: vec![
                    Event::PointerMoved(target),
                    Event::PointerButton { pos: target, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
                    Event::PointerButton { pos: target, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE },
                ],
                ..Default::default()
            },
            |ctx| {
                let palette = apply_kit_theme(ctx, ThemePreference::Light);
                render_entry_modals(ctx, state, &palette, &NoopOuterLayer, &mut focus);
            },
        );
    };

    click_label(&mut state, "Note & tags");
    click_label(&mut state, "Clear");
    if let ActiveDialog::UpdateEntry(ref form) = state.active_dialog {
        assert!(matches!(form.resolved_note_patch(), FieldPatch::Clear));
    } else {
        panic!("expected UpdateEntry");
    }

    click_label(&mut state, "Replace");
    if let ActiveDialog::UpdateEntry(ref form) = state.active_dialog {
        assert!(matches!(form.resolved_note_patch(), FieldPatch::Set(_)));
        assert!(form.replace_note);
    } else {
        panic!("expected UpdateEntry");
    }
    let after = run_modal_frame(&ctx, Vec2::new(960.0, 620.0), ThemePreference::Light, &mut state, &mut focus_armed);
    assert!(after.contains_text("Enter replacement encrypted note"));
}

#[test]
fn add_entry_additional_values_stays_collapsed_after_user_toggle() {
    use pin_vault_gui::state::SecretDraft;

    let ctx = Context::default();
    let mut state = make_test_state(false);
    let mut form = AddEntryForm::new();
    form.name = "multi-secret".to_owned();
    form.secret = Zeroizing::new("primary-val".to_owned());
    form.extra_secrets.push(SecretDraft {
        key: "secondary-key".to_owned(),
        value: Zeroizing::new("secondary-val".to_owned()),
        revealed: false,
    });
    state.active_dialog = ActiveDialog::AddEntry(form);

    let size = Vec2::new(960.0, 720.0);
    let mut focus_armed = false;

    // Initial render auto-opens Additional values on 0 -> 1 transition so extra inputs are visible.
    let initial = run_modal_frame(&ctx, size, ThemePreference::Light, &mut state, &mut focus_armed);
    assert!(
        initial.contains_text("secondary-key") && initial.contains_text("Value 2"),
        "expected Additional values to auto-open on 0 -> 1 extra_secrets; texts={:?}",
        initial.rendered_texts
    );

    // Click the "Additional values" disclosure header to collapse it.
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    let mut focus = false;
    let out = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |ctx| {
            let palette = apply_kit_theme(ctx, ThemePreference::Light);
            render_entry_modals(ctx, &mut state, &palette, &NoopOuterLayer, &mut focus);
        },
    );
    let mut header_pos = None;
    fn find_header(shape: &egui::Shape, label: &str, out: &mut Option<Pos2>) {
        match shape {
            egui::Shape::Text(t) if t.galley.job.text.trim() == label => {
                *out = Some(t.visual_bounding_rect().center());
            }
            egui::Shape::Vec(v) => v.iter().for_each(|c| find_header(c, label, out)),
            _ => {}
        }
    }
    for cs in &out.shapes {
        find_header(&cs.shape, "Additional values", &mut header_pos);
    }
    let target = header_pos.expect("Additional values header must be rendered");
    let _ = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            events: vec![
                Event::PointerMoved(target),
                Event::PointerButton {
                    pos: target,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                Event::PointerButton {
                    pos: target,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        },
        |ctx| {
            let palette = apply_kit_theme(ctx, ThemePreference::Light);
            render_entry_modals(ctx, &mut state, &palette, &NoopOuterLayer, &mut focus);
        },
    );

    // Run 2 subsequent frames and verify Additional values stays collapsed and extra inputs remain hidden.
    for frame_idx in 0..2 {
        let after =
            run_modal_frame(&ctx, size, ThemePreference::Light, &mut state, &mut focus_armed);
        assert!(
            after.contains_text("Additional values"),
            "frame {frame_idx}: header must remain visible"
        );
        assert!(
            !after.contains_text("Value 2") && !after.contains_text("Primary value label (optional)"),
            "frame {frame_idx}: Add value button must stay hidden while collapsed; texts={:?}",
            after.rendered_texts
        );
        assert!(
            !after.contains_text("secondary-key"),
            "frame {frame_idx}: extra value key input must stay hidden while collapsed; texts={:?}",
            after.rendered_texts
        );
    }
}

fn run_raw_modal_frame(
    ctx: &Context,
    size: Vec2,
    pref: ThemePreference,
    state: &mut VaultUiState,
    focus_armed: &mut bool,
    events: Vec<Event>,
) -> egui::FullOutput {
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    let palette: Palette = apply_kit_theme(ctx, pref);
    let outer = NoopOuterLayer;
    ctx.run(
        RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE.fill(palette.surface))
                .show(ctx, |_ui| {});
            let handled = render_entry_modals(ctx, state, &palette, &outer, focus_armed);
            assert!(handled, "expected render_entry_modals to handle active dialog");
        },
    )
}

fn find_modal_sheet_rect(shapes: &[ClippedShape], palette: &Palette) -> Rect {
    use egui::CornerRadius;
    use pin_vault_gui::kit::tokens::RADIUS_XL;

    let mut found = None;
    walk_shapes(shapes, &mut |_clip, shape| {
        if let Shape::Rect(r) = shape {
            if r.blur_width == 0.0
                && r.fill == palette.focus_card_fill()
                && r.corner_radius == CornerRadius::same(RADIUS_XL)
                && r.rect.width() > 200.0
                && r.rect.height() > 120.0
            {
                found = Some(r.rect);
            }
        }
    });
    found.expect("floating sheet background rect must be rendered")
}

#[test]
fn add_entry_login_switch_keeps_sheet_in_viewport_bounds() {
    use pin_vault_gui::state::AddEntryMode;

    for (vp_name, size) in [
        ("desktop-1280x800", Vec2::new(1280.0, 800.0)),
        ("compact-720x540", Vec2::new(720.0, 540.0)),
    ] {
        let ctx = Context::default();
        let screen = Rect::from_min_size(Pos2::ZERO, size);
        let palette = apply_kit_theme(&ctx, ThemePreference::Light);
        let mut state = make_test_state(false);
        state.active_dialog = ActiveDialog::AddEntry(AddEntryForm::new());
        let mut focus_armed = false;

        // Warm Secret mode so floating_sheet caches the shorter Secret height.
        let mut secret_out = run_raw_modal_frame(&ctx, size, ThemePreference::Light, &mut state, &mut focus_armed, vec![]);
        for _ in 0..2 {
            secret_out = run_raw_modal_frame(&ctx, size, ThemePreference::Light, &mut state, &mut focus_armed, vec![]);
        }

        let mut login_tab_pos = None;
        walk_shapes(&secret_out.shapes, &mut |_clip, shape| {
            if let Shape::Text(t) = shape {
                if t.galley.text().trim() == "Login" {
                    login_tab_pos = Some(t.visual_bounding_rect().center());
                }
            }
        });
        let click_pos = login_tab_pos.unwrap_or_else(|| panic!("{vp_name}: Login tab label must be rendered"));

        // Click Secret -> Login.
        let click_out = run_raw_modal_frame(
            &ctx,
            size,
            ThemePreference::Light,
            &mut state,
            &mut focus_armed,
            vec![
                Event::PointerMoved(click_pos),
                Event::PointerButton {
                    pos: click_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
                Event::PointerButton {
                    pos: click_pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                },
            ],
        );

        assert_no_clipped_shapes(&click_out.shapes, screen, 2.0);
        let click_rect = find_modal_sheet_rect(&click_out.shapes, &palette);
        assert!(
            click_rect.min.y >= screen.min.y + 16.0 - 2.0
                && click_rect.max.y <= screen.max.y - 16.0 + 2.0,
            "{vp_name} click frame: floating sheet {click_rect:?} escapes [{}, {}]",
            screen.min.y + 16.0,
            screen.max.y - 16.0
        );

        match &state.active_dialog {
            ActiveDialog::AddEntry(form) => assert_eq!(form.mode, AddEntryMode::Login),
            _ => panic!("{vp_name}: expected AddEntry dialog after switching to Login"),
        }

        // Verify the immediate frame after switching and the settled frame remain inside [min.y+16, max.y-16].
        let mut settled_rect = Rect::NOTHING;
        for frame_idx in 0..3 {
            let out = run_raw_modal_frame(&ctx, size, ThemePreference::Light, &mut state, &mut focus_armed, vec![]);
            assert_no_clipped_shapes(&out.shapes, screen, 2.0);
            let sheet_rect = find_modal_sheet_rect(&out.shapes, &palette);
            assert!(
                sheet_rect.min.y >= screen.min.y + 16.0 - 2.0
                    && sheet_rect.max.y <= screen.max.y - 16.0 + 2.0,
                "{vp_name} frame {frame_idx}: floating sheet {sheet_rect:?} escapes [{}, {}]",
                screen.min.y + 16.0,
                screen.max.y - 16.0
            );
            settled_rect = sheet_rect;
        }

        if settled_rect.height() < screen.height() - 32.0 - 2.0 {
            assert!(
                (settled_rect.center().y - screen.center().y).abs() <= 2.0,
                "{vp_name}: settled Login sheet {settled_rect:?} is not vertically centered in {screen:?}"
            );
        }
    }
}

#[test]
fn add_entry_login_form_controls_share_left_and_right_edges() {
    use egui::CornerRadius;
    use pin_vault_gui::kit::tokens::{RADIUS_DEFAULT, RADIUS_MD};
    use pin_vault_gui::state::AddEntryMode;

    for (vp_name, size) in [
        ("desktop-1280x800", Vec2::new(1280.0, 800.0)),
        ("compact-720x540", Vec2::new(720.0, 540.0)),
    ] {
        let ctx = Context::default();
        let screen = Rect::from_min_size(Pos2::ZERO, size);
        let palette = apply_kit_theme(&ctx, ThemePreference::Light);
        let mut state = make_test_state(false);
        let mut form = AddEntryForm::new();
        form.mode = AddEntryMode::Login;
        state.active_dialog = ActiveDialog::AddEntry(form);
        let mut focus_armed = false;

        let mut out = run_raw_modal_frame(&ctx, size, ThemePreference::Light, &mut state, &mut focus_armed, vec![]);
        for _ in 0..2 {
            out = run_raw_modal_frame(&ctx, size, ThemePreference::Light, &mut state, &mut focus_armed, vec![]);
        }
        assert_no_clipped_shapes(&out.shapes, screen, 2.0);

        let mut seg_rects = Vec::new();
        let mut input_rects = Vec::new();
        walk_shapes(&out.shapes, &mut |_clip, shape| {
            if let Shape::Rect(r) = shape {
                if r.blur_width != 0.0 || r.rect.width() <= 200.0 {
                    return;
                }
                if r.corner_radius == CornerRadius::same(RADIUS_MD)
                    && r.fill == palette.segmented_track_fill()
                {
                    seg_rects.push(r.rect);
                } else if r.corner_radius == CornerRadius::same(RADIUS_DEFAULT)
                    && r.fill == palette.input_fill()
                {
                    input_rects.push(r.rect);
                }
            }
        });

        seg_rects.sort_by(|a, b| a.min.y.total_cmp(&b.min.y));
        let seg_rect = *seg_rects
            .first()
            .unwrap_or_else(|| panic!("{vp_name}: segmented_control rect not found"));
        input_rects.retain(|r| r.min.y > seg_rect.max.y);
        input_rects.sort_by(|a, b| a.min.y.total_cmp(&b.min.y));
        assert!(
            input_rects.len() >= 4,
            "{vp_name}: expected at least 4 Login form input rects, got {}",
            input_rects.len()
        );

        let field_names = ["Name", "Site / Service", "Username / Email", "Password"];
        for (name, rect) in field_names.iter().zip(input_rects.iter().take(4)) {
            assert!(
                (rect.min.x - seg_rect.min.x).abs() <= 2.0,
                "{vp_name}: {name} min.x ({:.1}) != segmented_control min.x ({:.1})",
                rect.min.x,
                seg_rect.min.x
            );
            assert!(
                (rect.max.x - seg_rect.max.x).abs() <= 2.0,
                "{vp_name}: {name} max.x ({:.1}) != segmented_control max.x ({:.1})",
                rect.max.x,
                seg_rect.max.x
            );
        }
    }
}

#[test]
fn add_entry_login_secret_field_label_is_password() {
    use pin_vault_gui::state::AddEntryMode;

    let ctx = Context::default();
    let mut state = make_test_state(false);
    let mut form = AddEntryForm::new();
    form.mode = AddEntryMode::Login;
    state.active_dialog = ActiveDialog::AddEntry(form);
    let mut focus_armed = false;

    let snap = run_modal_frame(
        &ctx,
        Vec2::new(1280.0, 800.0),
        ThemePreference::Light,
        &mut state,
        &mut focus_armed,
    );
    assert!(
        snap.rendered_texts.iter().any(|t| t == "Password"),
        "expected Login mode secret field label to be \"Password\", got texts={:?}",
        snap.rendered_texts
    );
    assert!(
        !snap.rendered_texts.iter().any(|t| t == "Value"),
        "Login mode must not label the password field as \"Value\", got texts={:?}",
        snap.rendered_texts
    );
}


#[test]
fn add_entry_expanding_disclosure_transition_frame_stays_in_viewport_bounds() {
    use pin_vault_gui::state::AddEntryMode;

    for (vp_name, size) in [
        ("desktop-1280x800", Vec2::new(1280.0, 800.0)),
        ("compact-720x540", Vec2::new(720.0, 540.0)),
    ] {
        let ctx = Context::default();
        let screen = Rect::from_min_size(Pos2::ZERO, size);
        let palette = apply_kit_theme(&ctx, ThemePreference::Light);
        let mut state = make_test_state(false);
        state.active_dialog = ActiveDialog::AddEntry(AddEntryForm::new());
        let mut focus_armed = false;

        // Warm shorter Secret mode so floating_sheet caches a centered lower sheet_pos.y.
        for _ in 0..3 {
            let _ = run_raw_modal_frame(
                &ctx,
                size,
                ThemePreference::Light,
                &mut state,
                &mut focus_armed,
                vec![],
            );
        }

        // Grow body to exceed max_body_h on a single transition frame.
        if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
            form.mode = AddEntryMode::Login;
            form.org_section_open = true;
        }

        for frame_idx in 0..3 {
            let out = run_raw_modal_frame(
                &ctx,
                size,
                ThemePreference::Light,
                &mut state,
                &mut focus_armed,
                vec![],
            );
            assert_no_clipped_shapes(&out.shapes, screen, 2.0);
            let sheet_rect = find_modal_sheet_rect(&out.shapes, &palette);
            assert!(
                sheet_rect.min.y >= screen.min.y + 16.0 - 2.0
                    && sheet_rect.max.y <= screen.max.y - 16.0 + 2.0,
                "{vp_name} transition frame {frame_idx}: floating sheet {sheet_rect:?} escapes [{}, {}]",
                screen.min.y + 16.0,
                screen.max.y - 16.0
            );
        }
    }
}

#[test]
fn update_entry_form_renders_wider_editor_sheet_and_two_column_fields() {
    use pin_vault_gui::kit::tokens::EDITOR_SHEET_MAX_WIDTH;

    // Wide 1280x800: sheet is wider than 640.0 (<= EDITOR_SHEET_MAX_WIDTH + 2.0)
    // and Description + Tags render side by side on the same top Y row.
    {
        let ctx = Context::default();
        let size = Vec2::new(1280.0, 800.0);
        let screen = Rect::from_min_size(Pos2::ZERO, size);
        let palette = apply_kit_theme(&ctx, ThemePreference::Light);
        let mut state = make_test_state(true);
        state.active_dialog =
            ActiveDialog::UpdateEntry(UpdateEntryForm::from_entry(&sample_entry()));
        let mut focus_armed = false;

        let mut out = egui::FullOutput::default();
        for _ in 0..3 {
            out = run_raw_modal_frame(
                &ctx,
                size,
                ThemePreference::Light,
                &mut state,
                &mut focus_armed,
                vec![],
            );
        }

        assert_no_clipped_shapes(&out.shapes, screen, 2.0);
        let sheet_rect = find_modal_sheet_rect(&out.shapes, &palette);
        assert!(
            sheet_rect.width() > 640.0 && sheet_rect.width() <= EDITOR_SHEET_MAX_WIDTH + 2.0,
            "1280x800 Edit Form sheet width {:.1} must be in (640.0, {:.1}]",
            sheet_rect.width(),
            EDITOR_SHEET_MAX_WIDTH + 2.0
        );

        let mut desc_rect = None;
        let mut tags_rect = None;
        walk_shapes(&out.shapes, &mut |_clip, shape| {
            if let Shape::Text(t) = shape {
                match t.galley.text().trim() {
                    "Description (optional)" => desc_rect = Some(t.visual_bounding_rect()),
                    "Tags (optional)" => tags_rect = Some(t.visual_bounding_rect()),
                    _ => {}
                }
            }
        });
        let desc = desc_rect.expect("Description (optional) label must be rendered");
        let tags = tags_rect.expect("Tags (optional) label must be rendered");
        assert!(
            (desc.min.y - tags.min.y).abs() <= 2.0,
            "Description ({desc:?}) and Tags ({tags:?}) must sit on the same top Y row at 1280x800"
        );
        assert!(
            tags.min.x > desc.max.x,
            "Tags ({tags:?}) must sit to the right of Description ({desc:?}) at 1280x800"
        );
    }

    // Compact 720x540: sheet fits inside viewport with zero clipping.
    {
        let ctx = Context::default();
        let size = Vec2::new(720.0, 540.0);
        let screen = Rect::from_min_size(Pos2::ZERO, size);
        let palette = apply_kit_theme(&ctx, ThemePreference::Light);
        let mut state = make_test_state(true);
        state.active_dialog =
            ActiveDialog::UpdateEntry(UpdateEntryForm::from_entry(&sample_entry()));
        let mut focus_armed = false;

        let mut out = egui::FullOutput::default();
        for _ in 0..3 {
            out = run_raw_modal_frame(
                &ctx,
                size,
                ThemePreference::Light,
                &mut state,
                &mut focus_armed,
                vec![],
            );
        }

        assert_no_clipped_shapes(&out.shapes, screen, 2.0);
        let sheet_rect = find_modal_sheet_rect(&out.shapes, &palette);
        assert!(
            sheet_rect.min.x >= screen.min.x - 2.0
                && sheet_rect.max.x <= screen.max.x + 2.0
                && sheet_rect.min.y >= screen.min.y - 2.0
                && sheet_rect.max.y <= screen.max.y + 2.0,
            "720x540 Edit Form sheet {sheet_rect:?} overflows screen {screen:?}"
        );
    }
}

#[test]
fn add_entry_note_tags_renders_description_and_tags_side_by_side_on_wide() {
    let ctx = Context::default();
    let size = Vec2::new(1280.0, 800.0);
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    let mut state = make_test_state(false);
    let mut form = AddEntryForm::new();
    form.org_section_open = true;
    state.active_dialog = ActiveDialog::AddEntry(form);
    let mut focus_armed = false;

    let mut out = egui::FullOutput::default();
    for _ in 0..3 {
        out = run_raw_modal_frame(
            &ctx,
            size,
            ThemePreference::Light,
            &mut state,
            &mut focus_armed,
            vec![],
        );
    }

    assert_no_clipped_shapes(&out.shapes, screen, 2.0);

    let mut desc_rect = None;
    let mut tags_rect = None;
    walk_shapes(&out.shapes, &mut |_clip, shape| {
        if let Shape::Text(t) = shape {
            match t.galley.text().trim() {
                "Description (optional)" => desc_rect = Some(t.visual_bounding_rect()),
                "Tags (optional)" => tags_rect = Some(t.visual_bounding_rect()),
                _ => {}
            }
        }
    });
    let desc = desc_rect.expect("Description (optional) label must be rendered");
    let tags = tags_rect.expect("Tags (optional) label must be rendered");
    assert!(
        (desc.min.y - tags.min.y).abs() <= 2.0,
        "AddEntry Description ({desc:?}) and Tags ({tags:?}) must sit on the same top Y row at 1280x800"
    );
    assert!(
        tags.min.x > desc.max.x,
        "AddEntry Tags ({tags:?}) must sit to the right of Description ({desc:?}) at 1280x800"
    );
}
