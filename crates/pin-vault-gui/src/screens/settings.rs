//! Zone B: Option C Settings & security sheet (`S5`) composed from `kit` primitives.

use std::time::Instant;

use eframe::egui::{self, Align, Id, Layout, Margin, RichText};

use crate::errors::{friendly_error_message, OuterLayerStatus};
use crate::kit::icons::Icon;
use crate::kit::primitives::{
    alert_banner, countdown_bar, disclosure_card, elevated_button, floating_sheet, ghost_button,
    ghost_button_with_icon, primary_button, secondary_button_with_icon, segmented_control,
    status_badge, surface_panel, value_box, AlertTone, BadgeTone,
};
use crate::kit::tokens::{
    font_body_sm, font_label_md, font_title_md, font_title_sm, Palette, ThemePreference,
    RADIUS_MD, SHEET_MAX_WIDTH, SPACE_COMPACT, SPACE_LG, SPACE_MD, SPACE_SM, SPACE_XS,
};
use crate::state::{
    ManagerView, StatusBanner, UpdateCheckStatus, VaultUiState, SECRET_AUTO_CLEAR_DURATION,
};
use crate::update_check::{current_app_version, format_display_version};

const CHANGE_PIN_OPEN_KEY: &str = "settings_change_pin_open";
const DEVICE_PROTECTION_OPEN_KEY: &str = "settings_device_protection_open";

/// Render the Option C Settings & security floating sheet (`S5`) over the current canvas.
pub fn render_vault_settings_panel(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    p: &Palette,
    outer_status: &OuterLayerStatus,
    now: Instant,
    dialog_focus_armed: &mut bool,
) {
    let backdrop = egui::Frame::NONE
        .fill(p.surface)
        .inner_margin(Margin::symmetric(SPACE_LG as i8, SPACE_MD as i8));
    egui::CentralPanel::default().frame(backdrop).show(ctx, |_ui| {});

    let outcome = floating_sheet(
        ctx,
        p,
        Id::new("settings_security_sheet"),
        "Settings & security",
        "Manage appearance, vault PIN, and local storage preferences.",
        SHEET_MAX_WIDTH,
        true,
        |ui| {
            render_settings_body(ui, state, p, outer_status, now, dialog_focus_armed);
        },
    );

    if outcome.closed {
        state.view = ManagerView::Entries;
    }
}

/// Render the centered Option C Settings & security rows into an existing `egui::Ui`.
pub fn render_vault_settings(
    ui: &mut egui::Ui,
    state: &mut VaultUiState,
    p: &Palette,
    outer_status: &OuterLayerStatus,
    now: Instant,
    dialog_focus_armed: &mut bool,
) {
    let available_w = ui.available_width();
    egui::ScrollArea::vertical()
        .id_salt("settings_scroll")
        .min_scrolled_height(24.0)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let col_w = (available_w - SPACE_MD).clamp(240.0, SHEET_MAX_WIDTH);
            let side_pad = ((available_w - col_w) * 0.5).max(0.0);

            ui.horizontal(|ui| {
                if side_pad > 0.0 {
                    ui.add_space(side_pad);
                }
                ui.vertical(|ui| {
                    ui.set_min_width(col_w);
                    ui.set_max_width(col_w);
                    render_settings_header_inline(ui, state, p);
                    ui.add_space(SPACE_COMPACT);
                    render_settings_body(ui, state, p, outer_status, now, dialog_focus_armed);
                });
            });
        });
}

fn render_settings_header_inline(ui: &mut egui::Ui, state: &mut VaultUiState, p: &Palette) {
    ui.horizontal(|ui| {
        if ghost_button_with_icon(ui, p, Icon::ArrowBack, "Back to vault", true).clicked() {
            state.view = ManagerView::Entries;
        }
        ui.add_space(SPACE_SM);
        ui.vertical(|ui| {
            ui.label(
                RichText::new("Settings & security")
                    .font(font_title_md())
                    .color(p.on_surface),
            );
            ui.label(
                RichText::new("Manage appearance, vault PIN, and local storage preferences.")
                    .font(font_body_sm())
                    .color(p.on_surface_variant),
            );
        });
    });
}

fn render_settings_body(
    ui: &mut egui::Ui,
    state: &mut VaultUiState,
    p: &Palette,
    outer_status: &OuterLayerStatus,
    now: Instant,
    dialog_focus_armed: &mut bool,
) {
    ui.spacing_mut().item_spacing.y = SPACE_COMPACT;

    render_appearance_row(ui, state, p);
    render_security_disclosure(ui, state, p, dialog_focus_armed);
    render_vault_location_row(ui, state, p);
    render_updates_row(ui, state, p);
    render_device_protection_disclosure(ui, state, p, outer_status, now);

    ui.add(
        egui::Label::new(
            RichText::new(
                "Local-only vault. No network ports, no background servers, and no plaintext secrets on disk.",
            )
            .font(font_body_sm())
            .color(p.on_surface_variant),
        )
        .wrap(),
    );
}

fn load_open_flag(ctx: &egui::Context, key: &'static str) -> bool {
    ctx.data(|d| d.get_temp::<bool>(Id::new(key)).unwrap_or(false))
}

fn store_open_flag(ctx: &egui::Context, key: &'static str, value: bool) {
    ctx.data_mut(|d| d.insert_temp(Id::new(key), value));
}

fn detect_wsl_distro(path: &std::path::Path) -> Option<String> {
    let raw = path.to_string_lossy();
    let trimmed = raw
        .strip_prefix(r"\\wsl.localhost\")
        .or_else(|| raw.strip_prefix(r"\\wsl$\"))?;
    let distro = trimmed.split(['\\', '/']).next()?;
    if distro.is_empty() {
        None
    } else {
        Some(distro.to_owned())
    }
}

fn render_appearance_row(ui: &mut egui::Ui, state: &mut VaultUiState, p: &Palette) {
    surface_panel(
        ui,
        p.field_fill(),
        RADIUS_MD,
        Margin::symmetric(SPACE_MD as i8, SPACE_COMPACT as i8),
        |ui| {
            ui.label(
                RichText::new("Appearance")
                    .font(font_title_md())
                    .color(p.on_surface),
            );
            ui.label(
                RichText::new("Theme mode for this window")
                    .font(font_body_sm())
                    .color(p.on_surface_variant),
            );
            ui.add_space(SPACE_SM);

            let selected_idx = match state.theme {
                ThemePreference::System => 0,
                ThemePreference::Light => 1,
                ThemePreference::Dark => 2,
            };
            if let Some(next) =
                segmented_control(ui, p, &["System", "Light", "Dark"], selected_idx)
            {
                state.theme = match next {
                    0 => ThemePreference::System,
                    1 => ThemePreference::Light,
                    _ => ThemePreference::Dark,
                };
            }
        },
    );
}

fn render_security_disclosure(
    ui: &mut egui::Ui,
    state: &mut VaultUiState,
    p: &Palette,
    dialog_focus_armed: &mut bool,
) {
    let mut expanded = load_open_flag(ui.ctx(), CHANGE_PIN_OPEN_KEY);
    let can_repin = !state.entries.is_empty();

    disclosure_card(
        ui,
        p,
        Id::new("settings_security_disclosure"),
        Icon::Key,
        "Security",
        "Change PIN",
        &mut expanded,
        |ui| {
            let caption = if can_repin {
                "Re-encrypt all stored entries with a new PIN."
            } else {
                "Add an entry before changing the vault PIN."
            };
            ui.add(
                egui::Label::new(
                    RichText::new(caption)
                        .font(font_body_sm())
                        .color(p.on_surface_variant),
                )
                .wrap(),
            );
            ui.add_space(SPACE_SM);
            if secondary_button_with_icon(ui, p, Icon::Key, "Change PIN", can_repin).clicked() {
                state.open_repin_dialog();
                *dialog_focus_armed = true;
            }
        },
    );

    store_open_flag(ui.ctx(), CHANGE_PIN_OPEN_KEY, expanded);
}

fn render_vault_location_row(ui: &mut egui::Ui, state: &mut VaultUiState, p: &Palette) {
    surface_panel(
        ui,
        p.field_fill(),
        RADIUS_MD,
        Margin::symmetric(SPACE_MD as i8, SPACE_COMPACT as i8),
        |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Vault location")
                        .font(font_title_md())
                        .color(p.on_surface),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ghost_button_with_icon(ui, p, Icon::Refresh, "Reload", true).clicked() {
                        match state.refresh() {
                            Ok(()) => {
                                state.status_banner = Some(StatusBanner::success(
                                    "Reloaded entry metadata from disk.",
                                ));
                            }
                            Err(err) => {
                                state.status_banner =
                                    Some(StatusBanner::error(friendly_error_message(&err)));
                            }
                        }
                    }
                });
            });
            ui.add_space(SPACE_XS);

            let path_text = state.vault_dir.display().to_string();
            let _ = value_box(ui, p, &path_text, true, &[]);

            if let Some(distro) = detect_wsl_distro(&state.vault_dir) {
                ui.add_space(SPACE_SM);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("WSL Distro")
                            .font(font_label_md())
                            .color(p.on_surface_variant),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        status_badge(ui, p, &distro, BadgeTone::Neutral);
                    });
                });
            }
        },
    );
}

fn render_updates_row(ui: &mut egui::Ui, state: &mut VaultUiState, p: &Palette) {
    let version = format_display_version(current_app_version());
    let (status_text, status_color) = match state.update_check_status {
        UpdateCheckStatus::Idle => (format!("Version {version}"), p.on_surface_variant),
        UpdateCheckStatus::Checking => ("Checking for updates...".to_owned(), p.on_surface_variant),
        UpdateCheckStatus::UpToDate => (format!("Up to date · v{version}"), p.success),
        UpdateCheckStatus::UpdateAvailable(ref ver) => (
            format!("Update {} available", format_display_version(ver)),
            p.primary,
        ),
        UpdateCheckStatus::Failed => ("Update check failed.".to_owned(), p.error),
    };
    let checking = state.is_checking_for_updates();

    surface_panel(
        ui,
        p.field_fill(),
        RADIUS_MD,
        Margin::symmetric(SPACE_MD as i8, SPACE_COMPACT as i8),
        |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("Updates")
                            .font(font_title_md())
                            .color(p.on_surface),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(&status_text)
                                .font(font_body_sm())
                                .color(status_color),
                        )
                        .wrap(),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(ref ver) = state.available_update {
                        let label = format!("Update to {}", format_display_version(ver));
                        if primary_button(ui, p, &label, true).clicked() {
                            state.pending_update_launch = Some(false);
                        }
                        ui.add_space(SPACE_SM);
                    }
                    let check_label = if checking { "Checking..." } else { "Check" };
                    if elevated_button(ui, p, None, check_label, !checking).clicked() {
                        state.start_manual_update_check();
                    }
                });
            });
        },
    );
}

fn render_device_protection_disclosure(
    ui: &mut egui::Ui,
    state: &mut VaultUiState,
    p: &Palette,
    outer_status: &OuterLayerStatus,
    now: Instant,
) {
    let mut expanded = load_open_flag(ui.ctx(), DEVICE_PROTECTION_OPEN_KEY);
    let summary = if outer_status.ready {
        "Active"
    } else {
        "Setup needed"
    };

    disclosure_card(
        ui,
        p,
        Id::new("settings_device_protection_disclosure"),
        Icon::ShieldLock,
        "Device protection",
        summary,
        &mut expanded,
        |ui| {
            let row_w = ui.available_width();
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_max_width((row_w - 132.0).max(120.0));
                    ui.add(
                        egui::Label::new(
                            RichText::new(&outer_status.layer_name)
                                .font(font_body_sm())
                                .color(p.on_surface),
                        )
                        .wrap(),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (label, tone) = if outer_status.ready {
                        ("Ready", BadgeTone::Success)
                    } else {
                        ("Setup required", BadgeTone::Warning)
                    };
                    status_badge(ui, p, label, tone);
                });
            });

            if !outer_status.ready {
                ui.add_space(SPACE_SM);
                let msg = match outer_status.guidance {
                    Some(ref guidance) if !guidance.is_empty() => {
                        format!("{}. {guidance}", outer_status.summary)
                    }
                    _ => outer_status.summary.clone(),
                };
                alert_banner(ui, p, AlertTone::Warning, &msg);
            }

            ui.add_space(SPACE_SM);

            let total_secs = SECRET_AUTO_CLEAR_DURATION.as_secs();
            if let Some(ref view) = state.viewed_secret {
                let rem = view.remaining_secs(now);
                countdown_bar(ui, p, rem, total_secs, "Decrypted secret in memory");
                ui.add_space(SPACE_XS);
            }
            if let Some(clip_rem) = state.clipboard_remaining_secs(now) {
                countdown_bar(ui, p, clip_rem, total_secs, "Clipboard auto-clear");
                ui.add_space(SPACE_XS);
            }

            let active_hygiene = state.viewed_secret.is_some() || state.clipboard_dirty;
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Memory & clipboard hygiene")
                        .font(font_title_sm())
                        .color(p.on_surface),
                );
                let (badge_text, badge_tone) = if active_hygiene {
                    ("Active", BadgeTone::Warning)
                } else {
                    ("Clean", BadgeTone::Success)
                };
                status_badge(ui, p, badge_text, badge_tone);

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ghost_button(ui, p, "Clear now", active_hygiene).clicked() {
                        state.wipe_clipboard_now();
                    }
                });
            });
        },
    );

    store_open_flag(ui.ctx(), DEVICE_PROTECTION_OPEN_KEY, expanded);
}
