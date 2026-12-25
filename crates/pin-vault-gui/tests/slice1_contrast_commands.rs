//! Slice 1 acceptance tests: Dark/Light surface contrast tokens, vector `Icon::Undo`,
//! `nested_item_card` / `text_area` primitives, and `UpdateEntry` receiver commands editor.

use egui::epaint::ClippedShape;
use egui::{Context, Id, Pos2, RawInput, Rect, Shape, Vec2};
use pin_vault_core::meta::{ReceiverMetadata, VaultEntryInfo};
use pin_vault_core::{CoreError, OuterLayer};
use pin_vault_gui::kit::icons::{paint_icon, Icon};
use pin_vault_gui::kit::primitives::{nested_item_card, text_area, TextAreaOptions};
use pin_vault_gui::kit::tokens::{apply_kit_theme, Palette, ThemePreference};
use pin_vault_gui::screens::modals_entry::render_entry_modals;
use pin_vault_gui::state::{ActiveDialog, ReceiverDraft, UpdateEntryForm, VaultUiState};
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

fn collect_rendered_texts(shapes: &[ClippedShape]) -> Vec<String> {
    let mut texts = Vec::new();
    walk_shapes(shapes, &mut |_clip, shape| {
        if let Shape::Text(text_shape) = shape {
            let s = text_shape.galley.text().trim();
            if !s.is_empty() {
                texts.push(s.to_owned());
            }
        }
    });
    texts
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
        receiver_target: Some("ci".to_owned()),
        receiver_command: Some("gh auth login --with-token".to_owned()),
        receivers: vec![ReceiverMetadata {
            target: "ci".to_owned(),
            command: "gh auth login --with-token".to_owned(),
            tags: vec!["ci".to_owned()],
            binding: Default::default(),
            payload_mode: Default::default(),
        }],
    }
}

fn make_test_state(tag: &str) -> VaultUiState {
    let dir = std::env::temp_dir().join(format!(
        "pin_vault_slice1_{}_{}",
        std::process::id(),
        tag
    ));
    let _ = std::fs::create_dir_all(&dir);
    let mut state = VaultUiState::load(dir).expect("load vault state");
    state.entries = vec![sample_entry()];
    state
}

fn render_update_modal_texts(
    pref: ThemePreference,
    state: &mut VaultUiState,
) -> Vec<String> {
    let ctx = Context::default();
    let size = Vec2::new(1024.0, 760.0);
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    let palette = apply_kit_theme(&ctx, pref);
    let outer = NoopOuterLayer;
    let mut focus_armed = false;

    let mut out = egui::FullOutput::default();
    for _ in 0..3 {
        out = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE.fill(palette.surface))
                    .show(ctx, |_ui| {});
                let handled =
                    render_entry_modals(ctx, state, &palette, &outer, &mut focus_armed);
                assert!(handled, "render_entry_modals must handle UpdateEntry");
            },
        );
    }

    assert_no_clipped_shapes(&out.shapes, screen, 2.0);
    collect_rendered_texts(&out.shapes)
}

#[test]
fn palette_dark_and_light_surface_roles_and_strokes_are_distinct() {
    let dark = Palette::dark();
    let light = Palette::light();

    // Dark mode must keep every nesting level visually distinct.
    assert_ne!(
        dark.disclosure_card_fill(),
        dark.focus_card_fill(),
        "dark disclosure_card_fill must differ from focus_card_fill"
    );
    assert_ne!(
        dark.nested_card_fill(),
        dark.disclosure_card_fill(),
        "dark nested_card_fill must differ from disclosure_card_fill"
    );
    assert_ne!(
        dark.input_fill(),
        dark.nested_card_fill(),
        "dark input_fill must differ from nested_card_fill"
    );
    assert_ne!(
        dark.input_fill(),
        dark.disclosure_card_fill(),
        "dark input_fill must differ from disclosure_card_fill"
    );
    assert_ne!(
        dark.segmented_thumb_fill(),
        dark.segmented_track_fill(),
        "dark segmented_thumb_fill must differ from segmented_track_fill"
    );

    // Light mode must expose the same role methods with distinct surfaces and strokes.
    assert_ne!(
        light.disclosure_card_fill(),
        light.focus_card_fill(),
        "light disclosure_card_fill must differ from focus_card_fill"
    );
    assert_ne!(
        light.segmented_thumb_fill(),
        light.segmented_track_fill(),
        "light segmented_thumb_fill must differ from segmented_track_fill"
    );
    let _ = (light.nested_card_fill(), light.input_fill());

    // Subtle border and input hover strokes must have positive width in both themes.
    for (name, palette) in [("dark", dark), ("light", light)] {
        assert!(
            palette.subtle_border_stroke().width > 0.0,
            "{name} subtle_border_stroke must have width > 0"
        );
        assert!(
            palette.input_hover_stroke().width > 0.0,
            "{name} input_hover_stroke must have width > 0"
        );
    }
}

#[test]
fn icon_undo_exists_and_paints_cleanly() {
    let ctx = Context::default();
    let size = Vec2::new(200.0, 200.0);
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    let palette = apply_kit_theme(&ctx, ThemePreference::Dark);

    let out = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE.fill(palette.surface))
                .show(ctx, |ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(20.0), egui::Sense::hover());
                    paint_icon(ui.painter(), rect, Icon::Undo, palette.on_surface);
                });
        },
    );

    assert_no_clipped_shapes(&out.shapes, screen, 2.0);
    assert!(
        !out.shapes.is_empty(),
        "Icon::Undo must emit painted vector shapes"
    );
}

#[test]
fn nested_item_card_and_text_area_render_and_normalize_newlines() {
    let mut single_line_buf = "gh auth\r\nlogin\n--with-token".to_owned();
    let mut multi_line_buf = "line one\nline two".to_owned();

    for pref in [ThemePreference::Dark, ThemePreference::Light] {
        let ctx = Context::default();
        let size = Vec2::new(640.0, 480.0);
        let screen = Rect::from_min_size(Pos2::ZERO, size);
        let palette = apply_kit_theme(&ctx, pref);

        let out = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE.fill(palette.surface))
                    .show(ctx, |ui| {
                        nested_item_card(ui, &palette, |ui| {
                            ui.label("Nested receiver card");
                            let _ = text_area(
                                ui,
                                &palette,
                                Id::new("slice1_cmd_area"),
                                &mut single_line_buf,
                                TextAreaOptions {
                                    hint: "Command",
                                    monospace: true,
                                    sensitive: false,
                                    allow_newlines: false,
                                    min_rows: 2,
                                    max_height: 120.0,
                                    has_error: false,
                                    enabled: true,
                                },
                            );
                            let _ = text_area(
                                ui,
                                &palette,
                                Id::new("slice1_note_area"),
                                &mut multi_line_buf,
                                TextAreaOptions {
                                    hint: "Encrypted note",
                                    monospace: false,
                                    sensitive: true,
                                    allow_newlines: true,
                                    min_rows: 3,
                                    max_height: 160.0,
                                    has_error: false,
                                    enabled: true,
                                },
                            );
                        });
                    });
            },
        );

        assert_no_clipped_shapes(&out.shapes, screen, 2.0);
        let texts = collect_rendered_texts(&out.shapes);
        assert!(
            texts.iter().any(|t| t.contains("Nested receiver card")),
            "{pref:?}: nested_item_card must render its body content; texts={texts:?}"
        );
    }

    assert!(
        !single_line_buf.contains('\r') && !single_line_buf.contains('\n'),
        "text_area with allow_newlines=false must normalize CR/LF to spaces; got {single_line_buf:?}"
    );
    let normalized_tokens: Vec<&str> = single_line_buf.split_whitespace().collect();
    assert_eq!(
        normalized_tokens,
        vec!["gh", "auth", "login", "--with-token"],
        "normalized command text must preserve all tokens separated by spaces"
    );
    assert_eq!(
        multi_line_buf, "line one\nline two",
        "text_area with allow_newlines=true must preserve newlines"
    );
}

#[test]
fn update_entry_splits_receiver_commands_and_replace_secret_disclosure_cards() {
    // 1. Receivers open, replace secret closed.
    let mut state_rx = make_test_state("rx_open");
    let mut form_rx = UpdateEntryForm::from_entry(&sample_entry());
    form_rx.receivers_section_open = true;
    form_rx.replace_secret_section_open = false;
    state_rx.active_dialog = ActiveDialog::UpdateEntry(form_rx);

    let texts_rx = render_update_modal_texts(ThemePreference::Dark, &mut state_rx);
    assert!(
        texts_rx.iter().any(|t| t.contains("Receiver commands")),
        "UpdateEntry must render \"Receiver commands\"; texts={texts_rx:?}"
    );
    assert!(
        !texts_rx
            .iter()
            .any(|t| t.contains("Connected apps & rotation")),
        "UpdateEntry must not render legacy \"Connected apps & rotation\"; texts={texts_rx:?}"
    );
    assert!(
        texts_rx.iter().any(|t| t.contains("Replace secret value")),
        "UpdateEntry must render separate \"Replace secret value\" disclosure card; texts={texts_rx:?}"
    );
    assert!(
        texts_rx
            .iter()
            .any(|t| t.contains("Expected format (optional)")),
        "Receiver commands open must show \"Expected format (optional)\"; texts={texts_rx:?}"
    );

    // 2. Receivers closed, replace secret open.
    let mut state_sec = make_test_state("sec_open");
    let mut form_sec = UpdateEntryForm::from_entry(&sample_entry());
    form_sec.receivers_section_open = false;
    form_sec.replace_secret_section_open = true;
    state_sec.active_dialog = ActiveDialog::UpdateEntry(form_sec);

    let texts_sec = render_update_modal_texts(ThemePreference::Dark, &mut state_sec);
    assert!(
        texts_sec.iter().any(|t| t.contains("Receiver commands")),
        "UpdateEntry must keep \"Receiver commands\" header visible when collapsed; texts={texts_sec:?}"
    );
    assert!(
        texts_sec.iter().any(|t| t.contains("Replace secret value")),
        "UpdateEntry must render \"Replace secret value\" header; texts={texts_sec:?}"
    );
    assert!(
        !texts_sec
            .iter()
            .any(|t| t.contains("Expected format (optional)")),
        "Receiver commands collapsed must hide \"Expected format (optional)\"; texts={texts_sec:?}"
    );
}

#[test]
fn update_entry_receiver_cards_use_target_headers_and_inline_expected_format() {
    // 1. Named target renders target name ("ci") instead of "App 1" and hides "Advanced options".
    let mut state_named = make_test_state("named_target");
    let mut form_named = UpdateEntryForm::from_entry(&sample_entry());
    form_named.receivers_section_open = true;
    form_named.receivers = vec![ReceiverDraft {
        target: "ci".to_owned(),
        command: "gh auth login --with-token".to_owned(),
        tags_csv: "prod".to_owned(),
    }];
    state_named.active_dialog = ActiveDialog::UpdateEntry(form_named);

    let texts_named = render_update_modal_texts(ThemePreference::Dark, &mut state_named);
    assert!(
        texts_named.iter().any(|t| t == "ci"),
        "Receiver card with target \"ci\" must render header \"ci\"; texts={texts_named:?}"
    );
    assert!(
        !texts_named.iter().any(|t| t.contains("App 1")),
        "Receiver card must not render legacy \"App 1\" header; texts={texts_named:?}"
    );
    assert!(
        texts_named
            .iter()
            .any(|t| t.contains("Expected format (optional)")),
        "Expected format (optional) must render directly inside Receiver commands; texts={texts_named:?}"
    );
    assert!(
        !texts_named.iter().any(|t| t.contains("Advanced options")),
        "Receiver commands must not nest an \"Advanced options\" disclosure card; texts={texts_named:?}"
    );

    // 2. Empty target renders fallback header "Command 1" instead of "App 1".
    let mut state_empty = make_test_state("empty_target");
    let mut form_empty = UpdateEntryForm::from_entry(&sample_entry());
    form_empty.receivers_section_open = true;
    form_empty.receivers = vec![ReceiverDraft {
        target: String::new(),
        command: "sh -c cat".to_owned(),
        tags_csv: String::new(),
    }];
    state_empty.active_dialog = ActiveDialog::UpdateEntry(form_empty);

    let texts_empty = render_update_modal_texts(ThemePreference::Light, &mut state_empty);
    assert!(
        texts_empty.iter().any(|t| t == "Command 1"),
        "Receiver card with empty target must render header \"Command 1\"; texts={texts_empty:?}"
    );
    assert!(
        !texts_empty.iter().any(|t| t.contains("App 1")),
        "Receiver card with empty target must not render \"App 1\"; texts={texts_empty:?}"
    );
    assert!(
        !texts_empty.iter().any(|t| t.contains("Advanced options")),
        "Receiver commands must not render \"Advanced options\"; texts={texts_empty:?}"
    );
}
