#[path = "support/raster.rs"]
mod raster;

use std::path::PathBuf;

use eframe::egui::{self, Color32};
use pin_vault_core::delivery::OutputStream;
use pin_vault_gui::icon::draw_brand_emblem;
use pin_vault_gui::state::ThemePreference;
use pin_vault_gui::theme::{
    apply_theme, configure_system_fonts, font_medium, font_mono, font_regular,
    human_outer_layer_name, ThemePalette, BODY_MEDIUM_SIZE, BODY_SMALL_SIZE, HEADLINE_SMALL_SIZE,
    MONO_BODY_SIZE, SPACE_2, SPACE_3, TITLE_MEDIUM_SIZE, TITLE_SMALL_SIZE,
};
use pin_vault_gui::widgets::{
    back_tonal_button, collapsible_output_box, countdown_bar, danger_filled_button, empty_state,
    error_alert, filled_button, icon_button, indeterminate_bar, m3_entry_row, m3_list_card,
    m3_menu_item, m3_menu_surface, m3_modal_surface, m3_search_pill, m3_sensitive_toggle_input,
    m3_settings_group, m3_settings_row, m3_snackbar_inline, m3_text_input, paint_back_arrow,
    paint_chevron, paint_close_x, paint_copy_icon, paint_edit_icon, paint_entry_avatar_glyph,
    paint_eye_icon, paint_gear_icon, paint_lock_icon, paint_more_dots, paint_search_icon,
    paint_trash_icon, segmented_control, single_row_chip_bar, status_badge, tactile_pin_field,
    text_button, tonal_button, warning_alert, OutputFilter, OutputLine, StatusTone,
};
use zeroize::Zeroizing;

const GALLERY_W: f32 = 1280.0;
const GALLERY_H: f32 = 1200.0;

fn section_heading(ui: &mut egui::Ui, p: &ThemePalette, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .font(font_medium(TITLE_SMALL_SIZE))
            .color(p.on_surface_variant),
    );
    ui.add_space(4.0);
}

#[derive(Default)]
struct GalleryMetrics {
    hover_target: Option<egui::Pos2>,
    max_x: f32,
    max_y: f32,
    wide_label: &'static str,
}

impl GalleryMetrics {
    fn track(&mut self, label: &'static str, rect: egui::Rect) {
        if rect.right() > self.max_x {
            self.max_x = rect.right();
            self.wide_label = label;
        }
        self.max_y = self.max_y.max(rect.bottom());
    }
}

fn render_gallery_ui(
    ctx: &egui::Context,
    pref: ThemePreference,
    frame_idx: usize,
    metrics: &mut GalleryMetrics,
) {
    let p = apply_theme(ctx, pref);
    let mode_label = if p.is_dark { "Dark" } else { "Light" };

    let mut search = "Поиск / prod".to_string();
    let mut name_idle = "github-pat".to_string();
    let mut name_err = "bad name!".to_string();
    let mut secret_val = "ghp_live_token_9x2k".to_string();
    let mut secret_revealed = false;
    let mut pin_focused = "847291".to_string();
    let mut pin_show = false;
    let mut pin_err = "123".to_string();
    let mut pin_err_show = true;
    let mut selected_chip: Option<String> = Some("prod".to_string());
    let mut theme_seg = pref;
    let mut output_filter = OutputFilter::All;
    let mut output_expanded = true;

    let chips: Vec<String> = ["prod", "ci", "ssh", "aws", "db", "staging", "local"]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    let output_lines = vec![
        OutputLine {
            label: "github-pat · wsl".to_string(),
            stream: OutputStream::Stdout,
            text: Zeroizing::new("Token injected into keyring".to_string()),
        },
        OutputLine {
            label: "github-pat · docker".to_string(),
            stream: OutputStream::Stderr,
            text: Zeroizing::new("dial unix /var/run/docker.sock: permission denied".to_string()),
        },
    ];

    egui::CentralPanel::default()
        .frame(egui::Frame::NONE.fill(p.surface).inner_margin(egui::Margin::same(18)))
        .show(ctx, |ui| {
            // Header: Brand Emblems (16/24/32/48 px) + Latin & Cyrillic Typography.
            let hdr = ui.horizontal(|ui| {
                for size in [16.0, 24.0, 32.0, 48.0] {
                    draw_brand_emblem(ui, size, &p);
                    ui.add_space(4.0);
                }
                ui.add_space(SPACE_3);
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new(format!(
                            "PinVault · Ключи доступа · Поиск ({mode_label})"
                        ))
                        .font(font_medium(HEADLINE_SMALL_SIZE))
                        .color(p.on_surface),
                    );
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("Regular 400: Зашифрованные секреты и приемники")
                                .font(font_regular(BODY_MEDIUM_SIZE))
                                .color(p.on_surface_variant),
                        );
                        ui.add_space(SPACE_3);
                        ui.label(
                            egui::RichText::new("Mono: wsl.exe --exec pin-vault unlock")
                                .font(font_mono(MONO_BODY_SIZE))
                                .color(p.on_surface_muted),
                        );
                    });
                });
            });
            metrics.track("hdr", hdr.response.rect);

            ui.add_space(SPACE_2);

            // All 12 Vector Glyphs (16 variants) in a clean 1x16 fixed-cell strip.
            section_heading(ui, &p, "12 Vector Glyphs (1.75 px stroke)");
            let glyph_frame = egui::Frame::NONE
                .fill(p.surface_container_lowest)
                .corner_radius(egui::CornerRadius::same(12))
                .inner_margin(egui::Margin::symmetric(12, 6))
                .show(ui, |ui| {
                    type GlyphPainter = fn(&egui::Painter, egui::Pos2, Color32);
                    let glyph_specs: [(&str, GlyphPainter); 16] = [
                        ("gear", |pt, c, col| paint_gear_icon(pt, c, 20.0, col)),
                        ("search", |pt, c, col| paint_search_icon(pt, c, 20.0, col)),
                        ("eye", |pt, c, col| paint_eye_icon(pt, c, 20.0, false, col)),
                        ("eye-off", |pt, c, col| paint_eye_icon(pt, c, 20.0, true, col)),
                        ("copy", |pt, c, col| paint_copy_icon(pt, c, 20.0, false, col)),
                        ("check", |pt, c, col| paint_copy_icon(pt, c, 20.0, true, col)),
                        ("edit", |pt, c, col| paint_edit_icon(pt, c, 20.0, col)),
                        ("trash", |pt, c, col| paint_trash_icon(pt, c, 20.0, col)),
                        ("chev-r", |pt, c, col| paint_chevron(pt, c, 14.0, false, col)),
                        ("chev-d", |pt, c, col| paint_chevron(pt, c, 14.0, true, col)),
                        ("back", |pt, c, col| paint_back_arrow(pt, c, 18.0, col)),
                        ("close", |pt, c, col| paint_close_x(pt, c, 16.0, col)),
                        ("more", |pt, c, col| paint_more_dots(pt, c, col)),
                        ("key", |pt, c, col| paint_entry_avatar_glyph(pt, c, false, col)),
                        ("term", |pt, c, col| paint_entry_avatar_glyph(pt, c, true, col)),
                        ("lock", |pt, c, col| paint_lock_icon(pt, c, 20.0, col)),
                    ];
                    let cell_w = ((ui.available_width() - 60.0) / 16.0).floor().max(64.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for &(name, draw_fn) in &glyph_specs {
                            ui.allocate_ui(egui::vec2(cell_w, 42.0), |ui| {
                                ui.vertical_centered(|ui| {
                                    let (r, _) = ui.allocate_exact_size(
                                        egui::vec2(24.0, 22.0),
                                        egui::Sense::hover(),
                                    );
                                    draw_fn(ui.painter(), r.center(), p.on_surface);
                                    ui.label(
                                        egui::RichText::new(name)
                                            .font(font_regular(10.0))
                                            .color(p.on_surface_muted),
                                    );
                                });
                            });
                        }
                    });
                });
            metrics.track("glyphs", glyph_frame.response.rect);

            ui.add_space(SPACE_2);

            // Balanced 2-column grid with 24 px gutter.
            let col_gap = 24.0;
            let col_w = ((ui.available_width() - col_gap) * 0.5).floor();
            ui.columns(2, |cols| {
                // LEFT COLUMN: Buttons, Inputs, Chips, List Card, Empty State.
                let left = cols[0].vertical(|ui| {
                    ui.set_max_width(col_w);
                        section_heading(ui, &p, "Buttons (Idle / Hover / Disabled)");
                        ui.horizontal(|ui| {
                            let _ = filled_button(ui, &p, "+ Add", true);
                            let _ = tonal_button(ui, &p, "Unlock all", true);
                            let _ = text_button(ui, &p, "Cancel", true);
                            let _ = danger_filled_button(ui, &p, "Delete", true);
                            let _ = icon_button(
                                ui,
                                40.0,
                                p.surface_container,
                                p.surface_container_high,
                                |pt, c| paint_gear_icon(pt, c, 20.0, p.on_surface_variant),
                            );
                        });
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            let _ = filled_button(ui, &p, "Disabled", false);
                            let _ = tonal_button(ui, &p, "Locked", false);
                            let _ = back_tonal_button(ui, &p, "Back to vault");
                        });

                        ui.add_space(SPACE_2);
                        section_heading(ui, &p, "Inputs (Search, Idle, Focused, Error, Tactile PIN)");
                        let _ = m3_search_pill(
                            ui,
                            &p,
                            egui::Id::new("g_search"),
                            &mut search,
                            "Search secrets",
                        );
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            let half = (col_w - 8.0) * 0.5;
                            let _ = m3_text_input(
                                ui,
                                &p,
                                egui::Id::new("g_idle"),
                                &mut name_idle,
                                "Entry name",
                                false,
                                false,
                                false,
                                Some(half),
                            );
                            let _ = m3_text_input(
                                ui,
                                &p,
                                egui::Id::new("g_err"),
                                &mut name_err,
                                "Error field",
                                false,
                                true,
                                false,
                                Some(half),
                            );
                        });
                        ui.add_space(4.0);
                        let _ = m3_sensitive_toggle_input(
                            ui,
                            &p,
                            egui::Id::new("g_sec"),
                            &mut secret_val,
                            &mut secret_revealed,
                            "Secret value",
                            false,
                            false,
                        );
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            let half = (col_w - 8.0) * 0.5;
                            ui.allocate_ui(egui::vec2(half, 44.0), |ui| {
                                let _ = tactile_pin_field(
                                    ui,
                                    &p,
                                    egui::Id::new("g_pin_foc"),
                                    &mut pin_focused,
                                    &mut pin_show,
                                    "Enter PIN",
                                    frame_idx == 0,
                                    false,
                                );
                            });
                            ui.allocate_ui(egui::vec2(half, 44.0), |ui| {
                                let _ = tactile_pin_field(
                                    ui,
                                    &p,
                                    egui::Id::new("g_pin_err"),
                                    &mut pin_err,
                                    &mut pin_err_show,
                                    "PIN error",
                                    false,
                                    true,
                                );
                            });
                        });

                        ui.add_space(SPACE_2);
                        section_heading(ui, &p, "Single-Row Chip Bar & List Card (Selected / Hovered / Idle)");
                        let _ = single_row_chip_bar(
                            ui,
                            &p,
                            egui::Id::new("g_chips"),
                            &chips,
                            &mut selected_chip,
                        );
                        ui.add_space(SPACE_2);
                        m3_list_card(ui, &p, |ui| {
                            let _ = m3_entry_row(
                                ui,
                                &p,
                                "github-pat",
                                "Delivers to 2 receivers",
                                Some("2 receivers"),
                                true,
                                true,
                                true,
                                false,
                            );
                            let hovered_row = m3_entry_row(
                                ui,
                                &p,
                                "aws-prod-root",
                                "Production IAM deploy key (hovered)",
                                Some("prod"),
                                false,
                                false,
                                false,
                                false,
                            );
                            metrics.hover_target = Some(hovered_row.rect.center());
                            let _ = m3_entry_row(
                                ui,
                                &p,
                                "postgres-main",
                                "Secret only",
                                Some("db"),
                                false,
                                false,
                                false,
                                true,
                            );
                        });

                        ui.add_space(SPACE_2);
                        egui::Frame::NONE
                            .fill(p.surface_container_low)
                            .corner_radius(egui::CornerRadius::same(16))
                            .inner_margin(egui::Margin::symmetric(16, 10))
                            .show(ui, |ui| {
                                ui.set_width((col_w - 32.0).max(160.0));
                                let _ = empty_state(
                                    ui,
                                    &p,
                                    "Your vault is empty",
                                    "Store your first local secret protected by a PIN.",
                                    "Add first secret",
                                );
                            });
                });
                metrics.track("left", left.response.rect);

                // RIGHT COLUMN: Settings, Menu, Modal, Snackbar, Badges, Timers, Output, Alerts.
                let right = cols[1].vertical(|ui| {
                    ui.set_max_width(col_w);
                        m3_settings_group(ui, &p, "Settings Group & Segmented Control", |ui| {
                            m3_settings_row(ui, &p, "Appearance", Some("Theme mode"), true, |ui| {
                                let _ = segmented_control(
                                    ui,
                                    &p,
                                    egui::Id::new("g_seg"),
                                    &[
                                        (ThemePreference::System, "System"),
                                        (ThemePreference::Light, "Light"),
                                        (ThemePreference::Dark, "Dark"),
                                    ],
                                    &mut theme_seg,
                                );
                            });
                            let outer_label = human_outer_layer_name("macos-keychain");
                            m3_settings_row(
                                ui,
                                &p,
                                "Device protection",
                                Some(&outer_label),
                                false,
                                |ui| {
                                    let _ = status_badge(ui, &p, "Ready", StatusTone::Success);
                                },
                            );
                        });

                        ui.add_space(SPACE_3);
                        section_heading(ui, &p, "Menu Surface & Modal Sheet Preview");
                        ui.horizontal_top(|ui| {
                            m3_menu_surface(ui, &p, |ui| {
                                let _ = m3_menu_item(ui, &p, "Edit entry", false, |pt, c, col| {
                                    paint_edit_icon(pt, c, 16.0, col);
                                });
                                let _ = m3_menu_item(ui, &p, "Delete entry", true, |pt, c, col| {
                                    paint_trash_icon(pt, c, 16.0, col);
                                });
                            });
                            ui.add_space(12.0);
                            m3_modal_surface(ui, &p, (col_w - 280.0).max(200.0), |ui| {
                                ui.label(
                                    egui::RichText::new("Unlock Vault")
                                        .font(font_medium(TITLE_MEDIUM_SIZE))
                                        .color(p.on_surface),
                                );
                                ui.add_space(4.0);
                                ui.label(
                                    egui::RichText::new("Modal sheet surface (24 px radius)")
                                        .font(font_regular(BODY_SMALL_SIZE))
                                        .color(p.on_surface_variant),
                                );
                                ui.add_space(8.0);
                                ui.horizontal(|ui| {
                                    let _ = filled_button(ui, &p, "Unlock", true);
                                    let _ = text_button(ui, &p, "Cancel", true);
                                });
                            });
                        });

                        ui.add_space(SPACE_3);
                        section_heading(ui, &p, "Snackbar & Semantic Status Badges");
                        let _ = m3_snackbar_inline(
                            ui,
                            &p,
                            "Delivered to 2 receivers",
                            StatusTone::Success,
                        );
                        ui.add_space(SPACE_2);
                        ui.horizontal(|ui| {
                            let _ = status_badge(ui, &p, "Neutral", StatusTone::Neutral);
                            let _ = status_badge(ui, &p, "Ready", StatusTone::Success);
                            let _ = status_badge(ui, &p, "Expiring", StatusTone::Warning);
                            let _ = status_badge(ui, &p, "Failed", StatusTone::Error);
                        });

                        ui.add_space(SPACE_3);
                        section_heading(ui, &p, "Countdown (Primary & <=5s Warning) & Loading");
                        ui.horizontal(|ui| {
                            let half = (col_w - 12.0) * 0.5;
                            ui.allocate_ui(egui::vec2(half, 34.0), |ui| {
                                countdown_bar(ui, &p, 24, 30, "Clears in");
                            });
                            ui.allocate_ui(egui::vec2(half, 34.0), |ui| {
                                countdown_bar(ui, &p, 4, 30, "Clears in");
                            });
                        });
                        ui.add_space(8.0);
                        indeterminate_bar(ui, &p, true);

                        ui.add_space(SPACE_3);
                        section_heading(ui, &p, "Collapsible Output & Alerts");
                        let _ = collapsible_output_box(
                            ui,
                            &p,
                            "Output",
                            &output_lines,
                            &mut output_filter,
                            &mut output_expanded,
                        );
                        ui.add_space(SPACE_2);
                        let _ = warning_alert(
                            ui,
                            &p,
                            "Configure PIN_VAULT_WRAP for headless Linux.",
                        );
                        ui.add_space(6.0);
                        let _ = error_alert(ui, &p, "Incorrect PIN. 2 attempts left.");
                });
                metrics.track("right", right.response.rect);
            });
        });
}

#[test]
fn human_outer_layer_names_map_all_known_backends() {
    assert_eq!(human_outer_layer_name("windows-dpapi"), "Windows DPAPI");
    assert_eq!(human_outer_layer_name("wsl-dpapi"), "WSL DPAPI");
    assert_eq!(human_outer_layer_name("macos-keychain"), "macOS Keychain");
    assert_eq!(
        human_outer_layer_name("PIN_VAULT_WRAP"),
        "Custom wrapper (PIN_VAULT_WRAP)"
    );
    assert_eq!(
        human_outer_layer_name("headless-linux"),
        "Headless Linux (setup required)"
    );
    assert_eq!(human_outer_layer_name("custom-other"), "custom-other");
}

#[test]
fn wave1_component_gallery_rasterizes_light_and_dark() {
    let dump_dir = std::env::var_os("PIN_VAULT_DUMP_PNG_DIR").map(PathBuf::from);
    let ppp = if dump_dir.is_some() { 2.0 } else { 1.0 };

    for (pref, file_name) in [
        (ThemePreference::Light, "gallery-light.png"),
        (ThemePreference::Dark, "gallery-dark.png"),
    ] {
        let ctx = egui::Context::default();
        configure_system_fonts(&ctx);
        let clear = ThemePalette::resolve(pref, pref == ThemePreference::Dark).surface;
        let metrics = std::cell::RefCell::new(GalleryMetrics::default());

        let frame = raster::render_egui_frame_with_events(
            &ctx,
            GALLERY_W,
            GALLERY_H,
            ppp,
            clear,
            4,
            |idx| {
                if idx >= 2 {
                    if let Some(pos) = metrics.borrow().hover_target {
                        return vec![egui::Event::PointerMoved(pos)];
                    }
                }
                Vec::new()
            },
            |c, idx| {
                let mut m = metrics.borrow_mut();
                m.max_x = 0.0;
                m.max_y = 0.0;
                render_gallery_ui(c, pref, idx, &mut m);
            },
        );

        let m = metrics.borrow();
        assert!(
            m.max_x <= GALLERY_W - 8.0,
            "{file_name} overflowed horizontally ({}): max_x={} > {}",
            m.wide_label,
            m.max_x,
            GALLERY_W - 8.0
        );
        assert!(
            m.max_y <= GALLERY_H - 8.0,
            "{file_name} overflowed vertically: max_y={} > {}",
            m.max_y,
            GALLERY_H - 8.0
        );

        if let Some(dir) = &dump_dir {
            frame
                .write_png(&dir.join(file_name))
                .expect("write gallery PNG");
        }

        assert_eq!(frame.width, (GALLERY_W * ppp) as usize);
        assert_eq!(frame.height, (GALLERY_H * ppp) as usize);
        let non_clear_pixels = frame
            .rgba
            .chunks_exact(4)
            .filter(|px| px[0] != clear.r() || px[1] != clear.g() || px[2] != clear.b())
            .count();
        assert!(
            non_clear_pixels > 100_000,
            "{file_name} rendered too few non-background pixels: {non_clear_pixels}"
        );

        let png = frame.to_png_bytes();
        assert_eq!(&png[0..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
    }
}
