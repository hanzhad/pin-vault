use std::io::Write;
use std::time::Duration;

use eframe::egui::{self, Color32, CornerRadius, Margin, Stroke};
use pin_vault_core::OuterLayer;

use crate::app::FrameLayoutReport;
use crate::icon::draw_brand_emblem;
use crate::state::{LogonPhase, LogonState, PinPromptState, SecretDeliverer};
use crate::theme::{
    ThemePalette, BODY_SIZE, CONTROL_HEIGHT, CORNER_RADIUS, SECTION_HEADING_SIZE, SPACE_SM,
    SPACE_XS,
};
use crate::widgets::{
    badge_pill, clear_egui_sensitive_memory, error_alert, info_alert, show_sensitive_singleline,
};

fn primary_button(ui: &mut egui::Ui, palette: &ThemePalette, text: &str) -> egui::Response {
    ui.add(
        egui::Button::new(egui::RichText::new(text).color(Color32::WHITE).strong())
            .fill(palette.accent_primary)
            .stroke(Stroke::new(1.0_f32, palette.accent_primary)),
    )
}

fn prompt_error_alert(ui: &mut egui::Ui, palette: &ThemePalette, message: &str) {
    egui::Frame::NONE
        .fill(palette.danger_bg)
        .stroke(Stroke::new(1.0_f32, palette.danger))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(8, 4))
        .show(ui, |ui| {
            let max_w = ui.available_width();
            if max_w.is_finite() {
                ui.set_max_width(max_w);
                ui.set_min_width(max_w);
            }
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    egui::RichText::new("Error:")
                        .size(BODY_SIZE)
                        .strong()
                        .color(palette.danger_fg),
                );
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(message)
                            .size(BODY_SIZE)
                            .color(palette.danger_fg),
                    )
                    .wrap(),
                );
            });
        });
}

fn prompt_card<R>(
    ui: &mut egui::Ui,
    palette: &ThemePalette,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    egui::Frame::NONE
        .fill(palette.bg_card)
        .stroke(Stroke::new(1.0_f32, palette.border_subtle))
        .corner_radius(CornerRadius::same(CORNER_RADIUS as u8))
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = SPACE_XS;
            let max_w = ui.available_width();
            if max_w.is_finite() {
                ui.set_max_width(max_w);
                ui.set_min_width(max_w);
            }
            add_contents(ui)
        })
}

/// Render Mode 2 (`--prompt-pin`) inside a scrollable themed panel and record layout telemetry.
pub fn render_prompt_pin_ui(
    ctx: &egui::Context,
    state: &mut PinPromptState,
    palette: &ThemePalette,
    focus_armed: &mut bool,
    writer: &mut dyn Write,
    report: &mut FrameLayoutReport,
) {
    let frame = egui::Frame::NONE
        .fill(palette.bg_canvas)
        .inner_margin(Margin::same(6));

    let resp = egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
        let panel_w = ui.available_width();
        egui::ScrollArea::vertical()
            .id_salt("prompt_pin_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_max_width(ui.available_width().min(panel_w));
                prompt_card(ui, palette, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        draw_brand_emblem(ui, 18.0, palette);
                        ui.label(
                            egui::RichText::new(&state.title)
                                .size(SECTION_HEADING_SIZE)
                                .strong()
                                .color(palette.text_primary),
                        );
                        if let Some(count) = state.entries {
                            let label = if count == 1 {
                                "1 entry".to_string()
                            } else {
                                format!("{count} entries")
                            };
                            badge_pill(ui, &label, palette.bg_elevated, palette.text_secondary);
                        }
                    });

                    ui.label(
                        egui::RichText::new("Enter Vault PIN:")
                            .size(BODY_SIZE)
                            .strong()
                            .color(palette.text_secondary),
                    );

                    let take_focus = std::mem::take(focus_armed);
                    let mut enter_pressed = false;
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), CONTROL_HEIGHT),
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            let toggle_label = if state.pin_revealed { "Hide" } else { "Show" };
                            let toggle_resp = ui.button(toggle_label);
                            report.record_control(
                                ui,
                                "prompt:pin_reveal_toggle",
                                toggle_resp.rect,
                                false,
                            );
                            if toggle_resp.clicked() {
                                state.pin_revealed = !state.pin_revealed;
                            }

                            let input_w = (ui.available_width() - 2.0).max(60.0);
                            let pin_resp = show_sensitive_singleline(
                                ui,
                                egui::Id::new("prompt_pin_input"),
                                &mut state.pin_input,
                                "Vault PIN",
                                take_focus,
                                !state.pin_revealed,
                                Some(input_w),
                            );
                            report.record_control(ui, "prompt:pin_input", pin_resp.rect, false);
                            if pin_resp.lost_focus()
                                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                            {
                                enter_pressed = true;
                            }
                        },
                    );

                    ui.horizontal_wrapped(|ui| {
                        let unlock_resp = primary_button(ui, palette, "Unlock");
                        report.record_control(ui, "prompt:Unlock", unlock_resp.rect, false);
                        if unlock_resp.clicked() || enter_pressed {
                            state.submit(writer);
                            let _ = writer.flush();
                            clear_egui_sensitive_memory(ctx);
                            *focus_armed = true;
                        }

                        let cancel_resp = ui.button("Cancel");
                        report.record_control(ui, "prompt:Cancel", cancel_resp.rect, false);
                        if cancel_resp.clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                            state.cancel();
                            clear_egui_sensitive_memory(ctx);
                        }
                    });

                    if let Some(ref err) = state.error {
                        prompt_error_alert(ui, palette, err);
                    }
                });
            });
    });

    report.central_rect = Some(resp.response.rect);
    report.record_panel("prompt_central", resp.response.rect);
}

/// Render Mode 3 (`--unlock-on-logon`) inside a scrollable themed panel and record layout telemetry.
#[allow(clippy::too_many_arguments)]
pub fn render_logon_unlock_ui(
    ctx: &egui::Context,
    state: &mut LogonState,
    palette: &ThemePalette,
    focus_armed: &mut bool,
    outer: &dyn OuterLayer,
    deliverer: &dyn SecretDeliverer,
    report: &mut FrameLayoutReport,
) {
    let frame = egui::Frame::NONE
        .fill(palette.bg_canvas)
        .inner_margin(Margin::same(6));

    let resp = egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
        let panel_w = ui.available_width();
        egui::ScrollArea::vertical()
            .id_salt("logon_unlock_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_max_width(ui.available_width().min(panel_w));
                prompt_card(ui, palette, |ui| match state.phase.clone() {
                    LogonPhase::EmptyNotice { .. } => {
                        ui.horizontal_wrapped(|ui| {
                            draw_brand_emblem(ui, 18.0, palette);
                            badge_pill(ui, "Logon Unlock", palette.info_bg, palette.info_fg);
                            ui.label(
                                egui::RichText::new("PinVault")
                                    .size(SECTION_HEADING_SIZE)
                                    .strong()
                                    .color(palette.text_primary),
                            );
                        });
                        info_alert(ui, palette, "Vault is empty — nothing to unlock.");
                        let close_resp = ui.button("Close");
                        report.record_control(ui, "logon:Close", close_resp.rect, false);
                        if close_resp.clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                            state.dismiss_or_cancel();
                        }
                        ctx.request_repaint_after(Duration::from_millis(200));
                    }
                    LogonPhase::PromptPin {
                        attempts_used,
                        max_attempts,
                        error,
                    } => {
                        let attempt_num = attempts_used.saturating_add(1).min(max_attempts);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            draw_brand_emblem(ui, 18.0, palette);
                            ui.label(
                                egui::RichText::new("Unlock Vault")
                                    .size(BODY_SIZE)
                                    .strong()
                                    .color(palette.text_primary),
                            );
                            badge_pill(
                                ui,
                                &format!("Attempt {attempt_num} of {max_attempts}"),
                                if attempts_used > 0 {
                                    palette.warning_bg
                                } else {
                                    palette.bg_elevated
                                },
                                if attempts_used > 0 {
                                    palette.warning_fg
                                } else {
                                    palette.text_secondary
                                },
                            );
                            let entry_label = if state.entries.len() == 1 {
                                "1 entry".to_string()
                            } else {
                                format!("{} entries", state.entries.len())
                            };
                            badge_pill(
                                ui,
                                &entry_label,
                                palette.bg_elevated,
                                palette.text_secondary,
                            );
                        });

                        ui.label(
                            egui::RichText::new("Enter Vault PIN:")
                                .size(BODY_SIZE)
                                .strong()
                                .color(palette.text_secondary),
                        );

                        let take_focus = std::mem::take(focus_armed);
                        let mut enter_pressed = false;
                        ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), CONTROL_HEIGHT),
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                let toggle_label = if state.pin_revealed { "Hide" } else { "Show" };
                                let toggle_resp = ui.button(toggle_label);
                                report.record_control(
                                    ui,
                                    "logon:pin_reveal_toggle",
                                    toggle_resp.rect,
                                    false,
                                );
                                if toggle_resp.clicked() {
                                    state.pin_revealed = !state.pin_revealed;
                                }

                                let input_w = (ui.available_width() - 2.0).max(60.0);
                                let pin_resp = show_sensitive_singleline(
                                    ui,
                                    egui::Id::new("logon_pin_input"),
                                    &mut state.pin_input,
                                    "Vault PIN",
                                    take_focus,
                                    !state.pin_revealed,
                                    Some(input_w),
                                );
                                report.record_control(ui, "logon:pin_input", pin_resp.rect, false);
                                if pin_resp.lost_focus()
                                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                {
                                    enter_pressed = true;
                                }
                            },
                        );

                        ui.horizontal_wrapped(|ui| {
                            let unlock_resp = primary_button(ui, palette, "Unlock");
                            report.record_control(ui, "logon:Unlock", unlock_resp.rect, false);
                            if unlock_resp.clicked() || enter_pressed {
                                state.submit_pin(outer, deliverer);
                                clear_egui_sensitive_memory(ctx);
                                *focus_armed = true;
                            }

                            let cancel_resp = ui.button("Cancel");
                            report.record_control(ui, "logon:Cancel", cancel_resp.rect, false);
                            if cancel_resp.clicked()
                                || ui.input(|i| i.key_pressed(egui::Key::Escape))
                            {
                                state.dismiss_or_cancel();
                                clear_egui_sensitive_memory(ctx);
                            }
                        });

                        if let Some(ref err) = error {
                            prompt_error_alert(ui, palette, err);
                        }
                    }
                    LogonPhase::Error { title, message, .. } => {
                        ui.horizontal_wrapped(|ui| {
                            draw_brand_emblem(ui, 18.0, palette);
                            badge_pill(ui, "Error", palette.danger_bg, palette.danger_fg);
                            ui.label(
                                egui::RichText::new(title)
                                    .size(SECTION_HEADING_SIZE)
                                    .strong()
                                    .color(palette.text_primary),
                            );
                        });
                        ui.add_space(SPACE_SM);
                        error_alert(ui, palette, &message);
                        ui.add_space(SPACE_SM);
                        let dismiss_resp = ui.button("Dismiss");
                        report.record_control(ui, "logon:Dismiss", dismiss_resp.rect, true);
                        if dismiss_resp.clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape))
                        {
                            state.dismiss_or_cancel();
                        }
                    }
                    LogonPhase::Done => {
                        ui.horizontal_wrapped(|ui| {
                            draw_brand_emblem(ui, 18.0, palette);
                            badge_pill(ui, "Unlocked", palette.success_bg, palette.success_fg);
                            ui.label(
                                egui::RichText::new("Vault unlocked.")
                                    .size(BODY_SIZE)
                                    .color(palette.text_primary),
                            );
                        });
                    }
                });
            });
    });

    report.central_rect = Some(resp.response.rect);
    report.record_panel("logon_central", resp.response.rect);
}
