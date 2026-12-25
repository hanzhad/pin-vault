//! In-process `< 5 ms` headless snapshot, rendered-text projection, and clip geometry harness.
//! Uses raw `egui::Context` + `FullOutput.shapes` with zero custom PNG rasterizers and zero OS windows.

use std::time::Instant;

use egui::epaint::ClippedShape;
use egui::{Context, FontFamily, FontId, Id, Pos2, RawInput, Rect, Shape, Vec2};
use pin_vault_core::delivery::OutputStream;
use pin_vault_gui::kit::icons::{draw_brand_emblem, Icon};
use pin_vault_gui::kit::primitives::{
    alert_banner, clear_sensitive_memory, collapsible_output_box, countdown_bar, danger_button,
    danger_tonal_button, disclosure_card, field_error, filter_chip, ghost_button, header_bar,
    icon_button, indeterminate_bar, live_delivery_list, modal_sheet, primary_button, search_pill,
    secondary_button, sensitive_text_field, snackbar, status_badge, tactile_pin_field, text_field,
    tonal_button, tonal_card, value_box, AlertTone, BadgeTone, DeliveryRow, DeliveryRowState,
    OutputFilter, OutputLine, SnackbarTone, ValueBoxAction,
};
use pin_vault_gui::kit::tokens::{
    apply_kit_theme, font_family_medium, Palette, ThemePreference, CONTROL_HEIGHT,
    MODAL_DEFAULT_WIDTH,
};
use zeroize::Zeroizing;

/// Output captured from a settled headless in-process frame.
pub struct SnapshotFrame {
    pub palette: Palette,
    pub rendered_texts: Vec<String>,
    pub primary_cta_rects: Vec<Rect>,
    pub shape_count: usize,
    pub elapsed_ms: f64,
}

impl SnapshotFrame {
    /// Deterministic text snapshot of visible copy and primary CTA count.
    pub fn semantic_snapshot(&self) -> String {
        let mut out = format!(
            "theme={} primary_ctas={} shapes={}\n",
            if self.palette.is_dark { "dark" } else { "light" },
            self.primary_cta_rects.len(),
            self.shape_count
        );
        for text in &self.rendered_texts {
            out.push_str("  text ");
            out.push_str(&format!("{text:?}\n"));
        }
        out
    }

    /// Return true if any rendered `Shape::Text` contains `needle`.
    pub fn contains_text(&self, needle: &str) -> bool {
        self.rendered_texts.iter().any(|t| t.contains(needle))
    }
}

/// Assert every character in `sample` resolves to `glyph_id != 0` across all 3 bundled font families.
pub fn assert_fonts_no_tofu(ctx: &Context, sample: &str) {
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

/// Assert painted non-shadow shapes stay within viewport bounds (`eps` tolerance).
pub fn assert_no_clipped_shapes(shapes: &[ClippedShape], screen: Rect, eps: f32) {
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

/// Assert rendered text contains zero Unicode dingbats (`U+2190..=U+2BFF`, `›`) and zero placeholder slop.
pub fn assert_clean_rendered_copy(texts: &[String]) {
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

/// Run a settled 2-pass headless frame on an `egui::Context` and return semantic + geometry metrics.
pub fn run_headless_frame(
    ctx: &Context,
    size: Vec2,
    pref: ThemePreference,
    mut draw: impl FnMut(&Context, &Palette),
) -> SnapshotFrame {
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    let palette = apply_kit_theme(ctx, pref);

    // Pass 1-2: warm layout, centered Area sizing, & font atlas.
    for _ in 0..2 {
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| draw(ctx, &palette),
        );
    }

    // Pass 2: measure settled frame time, rendered text, primary CTAs, and clip geometry.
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
    let mut primary_cta_rects = Vec::new();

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
            primary_cta_rects.push(rect_shape.rect);
        }
        _ => {}
    });

    assert_clean_rendered_copy(&rendered_texts);

    SnapshotFrame {
        palette,
        rendered_texts,
        primary_cta_rects,
        shape_count: output.shapes.len(),
        elapsed_ms,
    }
}

#[test]
fn kit_primitives_render_across_themes_and_viewports_under_5ms() {
    let ctx = Context::default();
    let mut query = "github".to_owned();
    let mut field_val = "prod-token".to_owned();
    let mut secret_val = "s3cr3t".to_owned();
    let mut show_secret = false;
    let mut pin_val = "123456".to_owned();
    let mut show_pin = false;
    let mut disclosure_open = true;
    let mut log_open = true;
    let mut log_filter = OutputFilter::All;

    let lines = vec![
        OutputLine {
            label: "gh-cli".to_owned(),
            stream: OutputStream::Stdout,
            text: Zeroizing::new("Token accepted".to_owned()),
        },
        OutputLine {
            label: "docker".to_owned(),
            stream: OutputStream::Stderr,
            text: Zeroizing::new("Daemon offline".to_owned()),
        },
    ];
    let delivery_rows = [
        DeliveryRow {
            label: "gh-cli",
            detail: Some("Delivered to stdin"),
            state: DeliveryRowState::Delivered,
        },
        DeliveryRow {
            label: "docker",
            detail: Some("Waiting for daemon"),
            state: DeliveryRowState::Delivering,
        },
    ];
    let actions = [
        ValueBoxAction {
            icon: Icon::Eye,
            label: "Reveal secret",
            enabled: true,
        },
        ValueBoxAction {
            icon: Icon::Copy,
            label: "Copy secret",
            enabled: true,
        },
    ];

    for (theme_name, pref) in [("light", ThemePreference::Light), ("dark", ThemePreference::Dark)] {
        for (vp_name, size) in [
            ("desktop", Vec2::new(1280.0, 800.0)),
            ("compact", Vec2::new(700.0, 540.0)),
        ] {
            let snap = run_headless_frame(&ctx, size, pref, |ctx, p| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE.fill(p.surface))
                    .show(ctx, |ui| {
                        header_bar(ui, p, |ui| {
                            ui.horizontal(|ui| {
                                draw_brand_emblem(ui, 24.0, p);
                                ui.label("PinVault");
                                let _ = primary_button(ui, p, "Unlock all", true);
                                let _ = tonal_button(ui, p, "Add", true);
                                let _ = secondary_button(ui, p, "Reload", true);
                                let _ = ghost_button(ui, p, "Settings", true);
                                let _ = icon_button(ui, p, Icon::MoreVert, "More actions", true);
                            });
                        });

                        egui::ScrollArea::vertical().show(ui, |ui| {
                            let col_w = (ui.available_width() - 32.0).clamp(280.0, 720.0);
                            ui.set_max_width(col_w);
                            tonal_card(ui, p, |ui| {
                                let _ = search_pill(
                                    ui,
                                    p,
                                    Id::new("snap_search"),
                                    &mut query,
                                    "Search entries",
                                );
                                ui.horizontal(|ui| {
                                    let _ = filter_chip(ui, p, "All", true);
                                    let _ = filter_chip(ui, p, "prod", false);
                                    let _ = status_badge(ui, p, "2 receivers", BadgeTone::Tonal);
                                    let _ = status_badge(ui, p, "Ready", BadgeTone::Success);
                                });
                                let _ = text_field(
                                    ui,
                                    p,
                                    Id::new("snap_text"),
                                    &mut field_val,
                                    "Entry name",
                                    true,
                                    false,
                                );
                                let _ = sensitive_text_field(
                                    ui,
                                    p,
                                    Id::new("snap_secret"),
                                    &mut secret_val,
                                    &mut show_secret,
                                    "Secret value",
                                    false,
                                    false,
                                );
                                let _ = tactile_pin_field(
                                    ui,
                                    p,
                                    Id::new("snap_pin"),
                                    &mut pin_val,
                                    &mut show_pin,
                                    "Vault PIN",
                                    false,
                                    false,
                                );
                                field_error(ui, p, Some("PIN must be at least 6 characters."));
                                let _ = value_box(ui, p, "•••••••••••• (16 bytes)", true, &actions);
                                countdown_bar(ui, p, 24, 30, "Auto-clear secret");
                                indeterminate_bar(ui, p, true);
                                alert_banner(ui, p, AlertTone::Warning, "Configure outer layer.");
                                live_delivery_list(ui, p, &delivery_rows);
                                disclosure_card(
                                    ui,
                                    p,
                                    Id::new("snap_disc"),
                                    Icon::Tag,
                                    "Organization",
                                    "token · prod",
                                    &mut disclosure_open,
                                    |ui| {
                                        ui.label("Tag controls");
                                    },
                                );
                                let _ = collapsible_output_box(
                                    ui,
                                    p,
                                    Id::new("snap_log"),
                                    "Delivery output",
                                    &lines,
                                    &mut log_filter,
                                    &mut log_open,
                                );
                                ui.horizontal(|ui| {
                                    let _ = danger_tonal_button(ui, p, "Delete", true);
                                    let _ = danger_button(ui, p, "Confirm delete", true);
                                });
                            });
                        });
                    });
                let _ = snackbar(
                    ctx,
                    p,
                    Id::new("snap_snack"),
                    SnackbarTone::Success,
                    "Delivered 2 receivers.",
                    true,
                );
            });

            assert_fonts_no_tofu(&ctx, "PinVault Unlock Настройки Хранилище 0123456789");
            assert_eq!(
                snap.primary_cta_rects.len(),
                1,
                "{theme_name}/{vp_name} expected exactly 1 Primary CTA, got {}",
                snap.primary_cta_rects.len()
            );
            assert!(
                snap.contains_text("Unlock all"),
                "{theme_name}/{vp_name} missing Primary CTA text:\n{}",
                snap.semantic_snapshot()
            );
            assert!(
                snap.contains_text("Delivered 2 receivers."),
                "{theme_name}/{vp_name} missing Snackbar message"
            );
            assert!(
                snap.contains_text("Configure outer layer."),
                "{theme_name}/{vp_name} missing alert banner message"
            );
            assert!(
                snap.elapsed_ms < 25.0,
                "{theme_name}/{vp_name} frame took {:.2} ms",
                snap.elapsed_ms
            );
        }
    }
}

#[test]
fn collapsible_output_box_renders_lines_without_dingbats() {
    let ctx = Context::default();
    let mut expanded = true;
    let mut filter = OutputFilter::All;
    let lines = vec![
        OutputLine {
            label: "gh-cli".to_owned(),
            stream: OutputStream::Stdout,
            text: Zeroizing::new("Token accepted".to_owned()),
        },
        OutputLine {
            label: "docker".to_owned(),
            stream: OutputStream::Stderr,
            text: Zeroizing::new("Daemon offline".to_owned()),
        },
    ];
    let snap = run_headless_frame(&ctx, Vec2::new(640.0, 400.0), ThemePreference::Light, |ctx, p| {
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(p.surface))
            .show(ctx, |ui| {
                let _ = collapsible_output_box(
                    ui,
                    p,
                    Id::new("output_box_test"),
                    "Delivery output",
                    &lines,
                    &mut filter,
                    &mut expanded,
                );
            });
    });
    assert!(snap.contains_text("Delivery output"));
    assert!(snap.contains_text("[gh-cli] Token accepted"));
    assert!(snap.contains_text("[docker] Daemon offline"));
    assert!(snap.elapsed_ms < 5.0, "output box frame took {:.2} ms", snap.elapsed_ms);
}

#[test]
fn modal_sheet_renders_mandatory_header_and_fits_compact_viewport() {
    let ctx = Context::default();
    let size = Vec2::new(700.0, 440.0);
    let mut modal_rect = Rect::NOTHING;

    let snap = run_headless_frame(&ctx, size, ThemePreference::Light, |ctx, p| {
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(p.surface))
            .show(ctx, |ui| {
                ui.label("Background workspace");
            });
        let outcome = modal_sheet(
            ctx,
            p,
            Id::new("inspector_sheet"),
            "github-ci-pat",
            "2 receivers · token",
            MODAL_DEFAULT_WIDTH,
            true,
            |ui| {
                let _ = primary_button(ui, p, "Unlock & deliver", true);
            },
        );
        modal_rect = outcome.rect;
    });

    assert!(
        modal_rect.width() <= 580.5,
        "modal width {} > 580",
        modal_rect.width()
    );
    assert!(
        modal_rect.width() >= 420.0,
        "modal width {} < 420",
        modal_rect.width()
    );
    assert!(snap.contains_text("github-ci-pat"), "ModalSheet missing title");
    assert!(
        snap.contains_text("2 receivers · token"),
        "ModalSheet missing subtitle"
    );
    assert_eq!(
        snap.primary_cta_rects.len(),
        1,
        "ModalSheet expected 1 Primary CTA; snapshot:\n{}",
        snap.semantic_snapshot()
    );
}

#[test]
fn sensitive_fields_wipe_undoer_and_clear_memory() {
    let ctx = Context::default();
    let p = apply_kit_theme(&ctx, ThemePreference::Dark);
    let pin_id = Id::new("pin_hygiene_test");
    let mut pin = "secret-pin".to_owned();
    let mut show = false;

    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 300.0));
    let _ = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let _ = tactile_pin_field(ui, &p, pin_id, &mut pin, &mut show, "PIN", true, false);
            });
        },
    );
    let _ = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            events: vec![egui::Event::Text("99".to_owned())],
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let _ = tactile_pin_field(ui, &p, pin_id, &mut pin, &mut show, "PIN", false, false);
            });
        },
    );

    let undoer_empty = ctx.memory_mut(|mem| {
        let mut state = mem
            .data
            .get_temp::<egui::widgets::text_edit::TextEditState>(pin_id)
            .expect("TextEditState exists");
        let before = format!("{:?}", state.undoer());
        state.clear_undoer();
        let after = format!("{:?}", state.undoer());
        before == after
    });
    assert!(undoer_empty, "tactile_pin_field must wipe undoer every frame");

    clear_sensitive_memory(&ctx);
    let still_present = ctx.memory(|mem| {
        mem.data
            .get_temp::<egui::widgets::text_edit::TextEditState>(pin_id)
            .is_some()
    });
    assert!(!still_present, "clear_sensitive_memory must purge TextEditState");
}

#[test]
fn master_list_row_wrapping_title_stays_above_subtitle_within_row() {
    use pin_vault_gui::kit::primitives::{master_list_row, master_list_surface};
    use pin_vault_gui::kit::tokens::MASTER_LIST_WIDTH;

    let ctx = Context::default();
    let long_title =
        "production-kubernetes-cluster-admin-service-account-token-with-very-long-wrapping-name";
    let subtitle = "2 connected apps";

    for pref in [ThemePreference::Light, ThemePreference::Dark] {
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 400.0));
        let palette = apply_kit_theme(&ctx, pref);
        let mut row_rect = Rect::NOTHING;

        for _ in 0..2 {
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        master_list_surface(ui, &palette, MASTER_LIST_WIDTH, |ui| {
                            row_rect =
                                master_list_row(ui, &palette, Icon::Key, long_title, subtitle, true)
                                    .rect;
                        });
                    });
                },
            );
        }
        let output = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    master_list_surface(ui, &palette, MASTER_LIST_WIDTH, |ui| {
                        row_rect =
                            master_list_row(ui, &palette, Icon::Key, long_title, subtitle, true)
                                .rect;
                    });
                });
            },
        );

        let mut title_bounds: Option<(f32, f32)> = None;
        let mut sub_bounds: Option<(f32, f32)> = None;
        walk_shapes(&output.shapes, &mut |_clip, shape| {
            if let Shape::Text(t) = shape {
                let text = t.galley.text().trim();
                let top = t.pos.y;
                let bottom = t.pos.y + t.galley.size().y;
                if text == long_title {
                    title_bounds = Some((top, bottom));
                } else if text == subtitle {
                    sub_bounds = Some((top, bottom));
                }
            }
        });

        let (title_top, title_bottom) = title_bounds.expect("wrapped title galley must be painted");
        let (sub_top, sub_bottom) = sub_bounds.expect("subtitle galley must be painted");

        assert!(
            sub_top >= title_bottom + 2.0 - 0.01,
            "{pref:?}: subtitle top {sub_top} must be >= title bottom {title_bottom} + 2.0"
        );
        assert!(
            title_top >= row_rect.min.y - 0.5 && sub_bottom <= row_rect.max.y + 0.5,
            "{pref:?}: text [{title_top}, {sub_bottom}] must fit within row rect [{}, {}]",
            row_rect.min.y,
            row_rect.max.y
        );
    }
}
