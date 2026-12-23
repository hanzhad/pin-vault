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
            expected_title: "Add secret",
            expected_sub: "Step 1 of 2",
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
            expected_title: "Create vault PIN",
            expected_sub: "Step 2 of 2",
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
            expected_title: "Authorize with PIN",
            expected_sub: "Step 2 of 2",
            expected_ctas: 1,
        },
        ModalCase {
            name: "update_form",
            populated: true,
            build_dialog: || ActiveDialog::UpdateEntry(UpdateEntryForm::from_entry(&sample_entry())),
            expected_title: "Edit github-ci-pat",
            expected_sub: "Step 1 of 2",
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
            expected_title: "Authorize with PIN",
            expected_sub: "Step 2 of 2",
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
            expected_sub: "Step 1 of 2",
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
            expected_sub: "Step 2 of 2",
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
    // 1. Add Entry with Delivery (receivers) expanded: multi-receiver editor + cached probe.
    let ctx = Context::default();
    let mut state = make_test_state(false);
    let mut form = AddEntryForm::new();
    form.delivery_section_open = true;
    form.receivers.push(ReceiverDraft {
        target: "local".to_owned(),
        command: "sh -c cat".to_owned(),
        tags_csv: "dev".to_owned(),
    });
    state.active_dialog = ActiveDialog::AddEntry(form);
    let mut focus_armed = true;

    let snap = run_modal_frame(
        &ctx,
        Vec2::new(960.0, 620.0),
        ThemePreference::Light,
        &mut state,
        &mut focus_armed,
    );

    assert!(snap.contains_text("Delivery (receivers)"));
    assert!(snap.contains_text("Add receiver"));
    assert!(snap.contains_text("WSL preset"));

    let probes_after_first = state.receiver_probe_cache.probe_count();
    assert_eq!(
        probes_after_first, 1,
        "expected exactly 1 cached PATH probe for `sh`"
    );

    // Run additional frames and verify zero extra filesystem PATH probes occur.
    let _ = run_modal_frame(
        &ctx,
        Vec2::new(960.0, 620.0),
        ThemePreference::Light,
        &mut state,
        &mut focus_armed,
    );
    assert_eq!(
        state.receiver_probe_cache.probe_count(),
        probes_after_first,
        "ReceiverProbeCache must not re-probe on subsequent frames"
    );

    // 2. Add Entry with Organization & note expanded: quick kind FilterChips.
    let ctx_org = Context::default();
    let mut org_state = make_test_state(false);
    let mut org_form = AddEntryForm::new();
    org_form.org_section_open = true;
    org_state.active_dialog = ActiveDialog::AddEntry(org_form);
    let mut org_focus = true;

    let org_snap = run_modal_frame(
        &ctx_org,
        Vec2::new(960.0, 620.0),
        ThemePreference::Light,
        &mut org_state,
        &mut org_focus,
    );
    assert!(org_snap.contains_text("Delivery (receivers)"));
    assert!(
        org_snap.contains_text("Organization & note"),
        "missing Organization & note; texts={:?}",
        org_snap.rendered_texts
    );
    assert!(org_snap.contains_text("Kind (optional)"));

    // 3. Update Entry shows quick kind FilterChips and Delivery (receivers) & rotation disclosure.
    let ctx_upd = Context::default();
    let mut upd_state = make_test_state(true);
    let mut upd_form = UpdateEntryForm::from_entry(&sample_entry());
    upd_form.delivery_section_open = true;
    upd_state.active_dialog = ActiveDialog::UpdateEntry(upd_form);
    let mut upd_focus = true;

    let upd_snap = run_modal_frame(
        &ctx_upd,
        Vec2::new(960.0, 620.0),
        ThemePreference::Dark,
        &mut upd_state,
        &mut upd_focus,
    );
    for chip in ["token", "api-key", "ssh-key", "password"] {
        assert!(
            upd_snap.contains_text(chip),
            "missing quick kind chip {chip:?}; texts={:?}",
            upd_snap.rendered_texts
        );
    }
    assert!(upd_snap.contains_text("Delivery (receivers) & rotation"));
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
