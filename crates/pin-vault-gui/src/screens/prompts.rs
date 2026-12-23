//! Zone B: Mode 2 (`--prompt-pin`, S6) and Mode 3 (`--unlock-on-logon`, S7) compact prompt surfaces.

use std::io::Write;
use std::time::Duration;

use eframe::egui::{self, Align, CornerRadius, Id, InnerResponse, Layout, Margin, RichText};
use pin_vault_core::OuterLayer;

use crate::layout_report::FrameLayoutReport;
use crate::kit::icons::draw_brand_emblem;
use crate::kit::primitives::{
    alert_banner, clear_sensitive_memory, collapsible_output_box, field_error, ghost_button,
    indeterminate_bar, live_delivery_list, primary_button, status_badge, tactile_pin_field,
    tonal_button, AlertTone, BadgeTone, DeliveryRow, DeliveryRowState,
};
use crate::kit::tokens::{
    font_body_md, font_body_sm, font_title_md, Palette, RADIUS_MD, SPACE_LG, SPACE_MD, SPACE_SM,
    SPACE_XS,
};
use crate::state::{LogonDeliveryStatus, LogonPhase, LogonState, PinPromptState, SecretDeliverer};

const PROMPT_PIN_MAX_WIDTH: f32 = 368.0;
const LOGON_UNLOCK_MAX_WIDTH: f32 = 428.0;

fn header_row(
    ui: &mut egui::Ui,
    palette: &Palette,
    title: &str,
    badge: Option<(&str, BadgeTone)>,
) {
    ui.horizontal_wrapped(|ui| {
        draw_brand_emblem(ui, 22.0, palette);
        ui.label(
            RichText::new(title)
                .font(font_title_md())
                .color(palette.on_surface),
        );
        if let Some((text, tone)) = badge {
            status_badge(ui, palette, text, tone);
        }
    });
}

fn compact_surface<R>(
    ctx: &egui::Context,
    palette: &Palette,
    scroll_id: &str,
    max_width: f32,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> InnerResponse<R> {
    let outer_frame = egui::Frame::NONE
        .fill(palette.surface)
        .inner_margin(Margin::same(SPACE_SM as i8));

    egui::CentralPanel::default()
        .frame(outer_frame)
        .show(ctx, |ui| {
            let panel_w = ui.available_width();
            egui::ScrollArea::vertical()
                .id_salt(scroll_id)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let avail_w = ui.available_width().min(panel_w);
                    ui.set_max_width(avail_w);
                    let safe_w = (avail_w - SPACE_LG).max(200.0).min(avail_w);
                    let card_w = safe_w.min(max_width);
                    let pad = ((safe_w - card_w) * 0.5)
                        .max(0.0)
                        .floor()
                        .min(f32::from(i8::MAX)) as i8;

                    egui::Frame::NONE
                        .fill(palette.surface_container_lowest)
                        .shadow(palette.card_shadow())
                        .corner_radius(CornerRadius::same(RADIUS_MD))
                        .outer_margin(Margin {
                            left: pad,
                            right: pad,
                            top: 0,
                            bottom: 0,
                        })
                        .inner_margin(Margin::symmetric(SPACE_MD as i8, SPACE_MD as i8))
                        .show(ui, |ui| {
                            let inner_w = (card_w - SPACE_MD * 2.0).max(160.0);
                            ui.set_max_width(inner_w);
                            ui.set_min_width(inner_w);
                            ui.spacing_mut().item_spacing.y = SPACE_SM;
                            body(ui)
                        })
                        .inner
                })
                .inner
        })
}

fn render_logon_delivery_and_output(
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    palette: &Palette,
    state: &mut LogonState,
) {
    if !state.delivery_statuses.is_empty() {
        let rows: Vec<DeliveryRow<'_>> = state
            .delivery_statuses
            .iter()
            .map(|(label, status)| match status {
                LogonDeliveryStatus::Delivering => DeliveryRow {
                    label: label.as_str(),
                    detail: None,
                    state: DeliveryRowState::Delivering,
                },
                LogonDeliveryStatus::Delivered => DeliveryRow {
                    label: label.as_str(),
                    detail: None,
                    state: DeliveryRowState::Delivered,
                },
                LogonDeliveryStatus::Skipped => DeliveryRow {
                    label: label.as_str(),
                    detail: None,
                    state: DeliveryRowState::Skipped,
                },
                LogonDeliveryStatus::Failed(msg) => DeliveryRow {
                    label: label.as_str(),
                    detail: Some(msg.as_str()),
                    state: DeliveryRowState::Failed,
                },
            })
            .collect();
        live_delivery_list(ui, palette, &rows);
    }

    if !state.output_buffer.lines().is_empty() {
        if let Some(copied) = collapsible_output_box(
            ui,
            palette,
            Id::new("logon_output_box"),
            "Output",
            state.output_buffer.lines(),
            &mut state.output_filter,
            &mut state.output_expanded,
        ) {
            ctx.copy_text(copied);
        }
    }
}

/// Render Mode 2 (`--prompt-pin`, surface `S6`) using Tactile Vault kit primitives.
pub fn render_prompt_pin_ui(
    ctx: &egui::Context,
    state: &mut PinPromptState,
    palette: &Palette,
    focus_armed: &mut bool,
    writer: &mut dyn Write,
    report: &mut FrameLayoutReport,
) {
    if ctx.input(|i| i.viewport().close_requested()) {
        state.cancel();
        clear_sensitive_memory(ctx);
    }

    let resp = compact_surface(
        ctx,
        palette,
        "prompt_pin_scroll",
        PROMPT_PIN_MAX_WIDTH,
        |ui| {
            let count_lbl = state.entries.map(|n| {
                if n == 1 {
                    "1 entry".to_owned()
                } else {
                    format!("{n} entries")
                }
            });
            header_row(
                ui,
                palette,
                &state.title,
                count_lbl.as_deref().map(|s| (s, BadgeTone::Neutral)),
            );

            let take_focus = std::mem::take(focus_armed);
            let pin_resp = tactile_pin_field(
                ui,
                palette,
                Id::new("prompt_pin_input"),
                &mut state.pin_input,
                &mut state.pin_revealed,
                "Enter Vault PIN",
                take_focus,
                state.error.is_some(),
            );
            report.record_control(ui, "prompt:pin_input", pin_resp.rect, false);
            let enter = pin_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));

            field_error(ui, palette, state.error.as_deref());

            ui.add_space(SPACE_XS);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let unlock = primary_button(ui, palette, "Unlock", true);
                report.record_control(ui, "prompt:Unlock", unlock.rect, false);
                if unlock.clicked() || enter {
                    state.submit(writer);
                    let _ = writer.flush();
                    clear_sensitive_memory(ctx);
                    *focus_armed = true;
                }

                let cancel = ghost_button(ui, palette, "Cancel", true);
                report.record_control(ui, "prompt:Cancel", cancel.rect, false);
                if cancel.clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    state.cancel();
                    clear_sensitive_memory(ctx);
                }
            });
        },
    );

    report.central_rect = Some(resp.response.rect);
    report.record_panel("prompt_central", resp.response.rect);
}

/// Render Mode 3 (`--unlock-on-logon`, surface `S7`) using Tactile Vault kit primitives.
#[allow(clippy::too_many_arguments)]
pub fn render_logon_unlock_ui(
    ctx: &egui::Context,
    state: &mut LogonState,
    palette: &Palette,
    focus_armed: &mut bool,
    outer: &dyn OuterLayer,
    deliverer: &dyn SecretDeliverer,
    report: &mut FrameLayoutReport,
) {
    if state.poll_worker() && matches!(state.phase, LogonPhase::PromptPin { .. }) {
        *focus_armed = true;
    }

    let running = state.is_unlocking();
    if running {
        ctx.request_repaint_after(Duration::from_millis(33));
    }

    if ctx.input(|i| i.viewport().close_requested()) {
        if running {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        } else {
            state.dismiss_or_cancel();
            clear_sensitive_memory(ctx);
        }
    }

    let resp = compact_surface(
        ctx,
        palette,
        "logon_unlock_scroll",
        LOGON_UNLOCK_MAX_WIDTH,
        |ui| match state.phase.clone() {
            LogonPhase::EmptyNotice { .. } => {
                header_row(ui, palette, "PinVault", None);
                ui.add(
                    egui::Label::new(
                        RichText::new("Vault is empty — nothing to unlock.")
                            .font(font_body_md())
                            .color(palette.on_surface_variant),
                    )
                    .wrap(),
                );
                ui.add_space(SPACE_XS);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let close = tonal_button(ui, palette, "Close", true);
                    report.record_control(ui, "logon:Close", close.rect, false);
                    if close.clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        state.dismiss_or_cancel();
                    }
                });
                ctx.request_repaint_after(Duration::from_millis(200));
            }
            LogonPhase::PromptPin {
                attempts_used,
                max_attempts,
                error,
            } => {
                let attempt = attempts_used.saturating_add(1).min(max_attempts);
                let entries = if state.entries.len() == 1 {
                    "1 entry".to_owned()
                } else {
                    format!("{} entries", state.entries.len())
                };
                let badge = format!("{entries} · Attempt {attempt} of {max_attempts}");
                let tone = if attempts_used > 0 {
                    BadgeTone::Warning
                } else {
                    BadgeTone::Neutral
                };
                header_row(ui, palette, "Unlock PinVault", Some((&badge, tone)));

                let take_focus = !running && std::mem::take(focus_armed);
                let mut enter = false;
                ui.add_enabled_ui(!running, |ui| {
                    let pin_resp = tactile_pin_field(
                        ui,
                        palette,
                        Id::new("logon_pin_input"),
                        &mut state.pin_input,
                        &mut state.pin_revealed,
                        "Vault PIN",
                        take_focus,
                        error.is_some() && !running,
                    );
                    report.record_control(ui, "logon:pin_input", pin_resp.rect, false);
                    if !running
                        && pin_resp.lost_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                    {
                        enter = true;
                    }
                });

                if !running {
                    field_error(ui, palette, error.as_deref());
                }

                if running {
                    indeterminate_bar(ui, palette, true);
                    ui.label(
                        RichText::new(state.progress_message.as_deref().unwrap_or("Unlocking..."))
                            .font(font_body_sm())
                            .color(palette.on_surface_variant),
                    );
                    render_logon_delivery_and_output(ctx, ui, palette, state);
                }

                ui.add_space(SPACE_XS);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let unlock = primary_button(
                        ui,
                        palette,
                        if running { "Unlocking..." } else { "Unlock" },
                        !running,
                    );
                    report.record_control(ui, "logon:Unlock", unlock.rect, running);
                    if !running && (unlock.clicked() || enter) {
                        if state.has_async_outer() {
                            let started = state.submit_pin_async(Some(ctx.clone()));
                            clear_sensitive_memory(ctx);
                            if !started {
                                *focus_armed = true;
                            }
                        } else {
                            state.submit_pin(outer, deliverer);
                            clear_sensitive_memory(ctx);
                            *focus_armed = true;
                        }
                    }

                    let cancel = ghost_button(ui, palette, "Cancel", !running);
                    report.record_control(ui, "logon:Cancel", cancel.rect, running);
                    if !running
                        && (cancel.clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)))
                    {
                        state.dismiss_or_cancel();
                        clear_sensitive_memory(ctx);
                    }
                });
            }
            LogonPhase::Error { title, message, .. } => {
                header_row(ui, palette, &title, Some(("Error", BadgeTone::Error)));
                alert_banner(ui, palette, AlertTone::Error, &message);
                render_logon_delivery_and_output(ctx, ui, palette, state);
                ui.add_space(SPACE_SM);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let dismiss = tonal_button(ui, palette, "Dismiss", true);
                    report.record_control(ui, "logon:Dismiss", dismiss.rect, true);
                    if dismiss.clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        state.dismiss_or_cancel();
                    }
                });
            }
            LogonPhase::Done => {
                header_row(
                    ui,
                    palette,
                    state
                        .last_batch_summary
                        .as_deref()
                        .unwrap_or("Vault unlocked."),
                    Some(("Unlocked", BadgeTone::Success)),
                );
            }
        },
    );

    report.central_rect = Some(resp.response.rect);
    report.record_panel("logon_central", resp.response.rect);
}
