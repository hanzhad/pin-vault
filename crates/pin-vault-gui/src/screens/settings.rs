//! Zone B: Vault Settings screen (S5) using Tactile Vault primitives.

use std::time::Instant;

use eframe::egui::{self, Align, Layout, Margin, RichText};

use crate::errors::{friendly_error_message, OuterLayerStatus};
use crate::kit::icons::Icon;
use crate::kit::primitives::{
    alert_banner, countdown_bar, filter_chip, ghost_button, ghost_button_with_icon, primary_button,
    secondary_button_with_icon, status_badge, tonal_card, value_box, AlertTone, BadgeTone,
};
use crate::kit::tokens::{
    font_body_md, font_body_sm, font_headline_sm, font_label_md, font_title_md, font_title_sm,
    Palette, ThemePreference, SETTINGS_MAX_WIDTH, SPACE_LG, SPACE_MD, SPACE_SM, SPACE_XS,
};
use crate::state::{
    ManagerView, StatusBanner, UpdateCheckStatus, VaultUiState, SECRET_AUTO_CLEAR_DURATION,
};
use crate::update_check::{current_app_version, format_display_version, launch_updater};

/// Render the Vault Settings screen (S5) inside a full `CentralPanel`.
pub fn render_vault_settings_panel(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    p: &Palette,
    outer_status: &OuterLayerStatus,
    now: Instant,
    dialog_focus_armed: &mut bool,
) {
    let frame = egui::Frame::NONE
        .fill(p.surface)
        .inner_margin(Margin::symmetric(SPACE_LG as i8, SPACE_MD as i8));
    egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
        render_vault_settings(ui, state, p, outer_status, now, dialog_focus_armed);
    });
}

/// Render the centered 640 px Vault Settings (S5) column into an existing `egui::Ui`.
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
            let col_w = (available_w - 14.0).clamp(240.0, SETTINGS_MAX_WIDTH);
            let side_pad = ((available_w - col_w) * 0.5).max(0.0);

            ui.horizontal(|ui| {
                if side_pad > 0.0 {
                    ui.add_space(side_pad);
                }
                ui.vertical(|ui| {
                    ui.set_min_width(col_w);
                    ui.set_max_width(col_w);

                    render_header(ui, state, p);
                    ui.add_space(SPACE_SM);

                    render_vault_location_group(ui, state, p, outer_status);
                    ui.add_space(SPACE_SM);

                    render_security_pin_group(ui, state, p, now, dialog_focus_armed);
                    ui.add_space(SPACE_SM);

                    render_preferences_updates_group(ui, state, p);
                    ui.add_space(SPACE_SM);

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
                });
            });
        });
}

fn render_header(ui: &mut egui::Ui, state: &mut VaultUiState, p: &Palette) {
    ui.horizontal(|ui| {
        if ghost_button_with_icon(ui, p, Icon::ArrowBack, "Back to vault", true).clicked() {
            state.view = ManagerView::Entries;
        }
        ui.add_space(SPACE_SM);
        ui.label(
            RichText::new("Settings")
                .font(font_headline_sm())
                .color(p.on_surface),
        );
    });
}

fn render_vault_location_group(
    ui: &mut egui::Ui,
    state: &mut VaultUiState,
    p: &Palette,
    outer_status: &OuterLayerStatus,
) {
    tonal_card(ui, p, |ui| {
        ui.label(
            RichText::new("Vault & Location")
                .font(font_title_md())
                .color(p.on_surface),
        );
        ui.add_space(SPACE_SM);

        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Vault location")
                    .font(font_label_md())
                    .color(p.on_surface_variant),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ghost_button_with_icon(ui, p, Icon::Refresh, "Reload from disk", true).clicked()
                {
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

        ui.add_space(SPACE_SM);

        let row_w = ui.available_width();
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_max_width((row_w - 132.0).max(120.0));
                ui.label(
                    RichText::new("Device protection")
                        .font(font_label_md())
                        .color(p.on_surface_variant),
                );
                ui.add(
                    egui::Label::new(
                        RichText::new(&outer_status.layer_name)
                            .font(font_body_md())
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
    });
}

fn render_security_pin_group(
    ui: &mut egui::Ui,
    state: &mut VaultUiState,
    p: &Palette,
    now: Instant,
    dialog_focus_armed: &mut bool,
) {
    tonal_card(ui, p, |ui| {
        ui.label(
            RichText::new("Security & PIN")
                .font(font_title_md())
                .color(p.on_surface),
        );
        ui.add_space(SPACE_SM);

        let can_repin = !state.entries.is_empty();
        let row_w = ui.available_width();
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_max_width((row_w - 156.0).max(120.0));
                ui.label(
                    RichText::new("Vault PIN")
                        .font(font_title_sm())
                        .color(p.on_surface),
                );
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
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if secondary_button_with_icon(ui, p, Icon::Key, "Change PIN", can_repin).clicked() {
                    state.open_repin_dialog();
                    *dialog_focus_armed = true;
                }
            });
        });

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
    });
}

fn render_preferences_updates_group(
    ui: &mut egui::Ui,
    state: &mut VaultUiState,
    p: &Palette,
) {
    tonal_card(ui, p, |ui| {
        ui.label(
            RichText::new("Preferences & Updates")
                .font(font_title_md())
                .color(p.on_surface),
        );
        ui.add_space(SPACE_SM);

        ui.label(
            RichText::new("Appearance")
                .font(font_label_md())
                .color(p.on_surface_variant),
        );
        ui.add_space(SPACE_XS);

        ui.horizontal(|ui| {
            for (pref, label) in [
                (ThemePreference::System, "System"),
                (ThemePreference::Light, "Light"),
                (ThemePreference::Dark, "Dark"),
            ] {
                if filter_chip(ui, p, label, state.theme == pref).clicked() {
                    state.theme = pref;
                }
            }
        });

        ui.add_space(SPACE_SM);

        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!(
                    "Version {}",
                    format_display_version(current_app_version())
                ))
                .font(font_body_sm())
                .color(p.on_surface_variant),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(ref ver) = state.available_update {
                    let update_label = format!("Update to {}", format_display_version(ver));
                    if primary_button(ui, p, &update_label, true).clicked() {
                        if let Err(err) = launch_updater() {
                            state.status_banner = Some(StatusBanner::error(err));
                        }
                    }
                    ui.add_space(SPACE_SM);
                }
                let checking = state.is_checking_for_updates();
                let check_label = if checking {
                    "Checking..."
                } else {
                    "Check for updates"
                };
                if ghost_button_with_icon(ui, p, Icon::Refresh, check_label, !checking).clicked() {
                    state.start_manual_update_check();
                }
            });
        });

        match state.update_check_status {
            UpdateCheckStatus::Idle => {}
            UpdateCheckStatus::Checking => {
                ui.add_space(SPACE_XS);
                ui.label(
                    RichText::new("Checking for updates...")
                        .font(font_body_sm())
                        .color(p.on_surface_variant),
                );
            }
            UpdateCheckStatus::UpToDate => {
                ui.add_space(SPACE_XS);
                ui.label(
                    RichText::new("You are up to date.")
                        .font(font_body_sm())
                        .color(p.success),
                );
            }
            UpdateCheckStatus::UpdateAvailable(ref ver) => {
                ui.add_space(SPACE_XS);
                ui.label(
                    RichText::new(format!("Update {} available.", format_display_version(ver)))
                        .font(font_body_sm())
                        .color(p.primary),
                );
            }
            UpdateCheckStatus::Failed => {
                ui.add_space(SPACE_XS);
                ui.label(
                    RichText::new("Update check failed.")
                        .font(font_body_sm())
                        .color(p.error),
                );
            }
        }
    });
}
