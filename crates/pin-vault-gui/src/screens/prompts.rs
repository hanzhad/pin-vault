//! Zone B: Option C companion utility windows (`--prompt-pin` S6 and `--unlock-on-logon` S7).

use std::io::Write;
use std::time::Duration;

use eframe::egui::{self, Align, CornerRadius, Id, InnerResponse, Layout, Margin, RichText};
use pin_vault_core::OuterLayer;

use crate::kit::icons::draw_brand_emblem;
use crate::kit::primitives::{
    alert_banner, clear_sensitive_memory, collapsible_output_box, delivery_status_row,
    field_error, ghost_button, indeterminate_bar, primary_button, status_badge, tactile_pin_field,
    tonal_button, AlertTone, BadgeTone, DeliveryRowState,
};
use crate::kit::tokens::{
    font_body_md, font_body_sm, font_headline_sm, Palette, COMPANION_WINDOW_WIDTH, RADIUS_LG,
    RADIUS_MD, SPACE_COMPACT, SPACE_LG, SPACE_MD, SPACE_SM, SPACE_XS,
};
use crate::layout_report::FrameLayoutReport;
use crate::state::{LogonDeliveryStatus, LogonPhase, LogonState, PinPromptState, SecretDeliverer};

fn header_row(
    ui: &mut egui::Ui,
    palette: &Palette,
    title: &str,
    subtitle: Option<&str>,
    badge: Option<(&str, BadgeTone)>,
    compact: bool,
) {
    let emblem_size = if compact { 22.0 } else { 32.0 };

    if compact {
        ui.horizontal_wrapped(|ui| {
            draw_brand_emblem(ui, emblem_size, palette);
            ui.label(
                RichText::new(title)
                    .font(font_headline_sm())
                    .color(palette.on_surface),
            );
            if let Some((text, tone)) = badge {
                status_badge(ui, palette, text, tone);
            }
            if let Some(sub) = subtitle {
                if !sub.is_empty() {
                    ui.label(
                        RichText::new(sub)
                            .font(font_body_sm())
                            .color(palette.on_surface_variant),
                    );
                }
            }
        });
        return;
    }

    let text_max_w = (ui.available_width() - emblem_size - SPACE_COMPACT).max(120.0);

    ui.horizontal(|ui| {
        draw_brand_emblem(ui, emblem_size, palette);
        ui.add_space(SPACE_SM);
        ui.vertical(|ui| {
            ui.set_max_width(text_max_w);
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(title)
                        .font(font_headline_sm())
                        .color(palette.on_surface),
                );
                if let Some((text, tone)) = badge {
                    status_badge(ui, palette, text, tone);
                }
            });
            if let Some(sub) = subtitle {
                if !sub.is_empty() {
                    ui.add(
                        egui::Label::new(
                            RichText::new(sub)
                                .font(font_body_sm())
                                .color(palette.on_surface_variant),
                        )
                        .wrap(),
                    );
                }
            }
        });
    });
}

fn compact_surface<R>(
    ctx: &egui::Context,
    palette: &Palette,
    scroll_id: &str,
    body: impl FnOnce(&mut egui::Ui, bool) -> R,
) -> InnerResponse<R> {
    let compact = ctx.screen_rect().height() <= 240.0;
    let tight_y = ctx.screen_rect().height() <= 320.0;
    let outer_pad = SPACE_SM;
    let inner_pad_x = if compact { SPACE_COMPACT } else { SPACE_LG };
    let inner_pad_y = if compact {
        SPACE_XS
    } else if tight_y {
        SPACE_SM
    } else {
        SPACE_MD
    };
    let radius = if compact { RADIUS_MD } else { RADIUS_LG };

    let outer_frame = egui::Frame::NONE
        .fill(palette.surface_container_low)
        .inner_margin(Margin::same(outer_pad as i8));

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
                    let card_w = safe_w.min(COMPANION_WINDOW_WIDTH);
                    let side_pad = ((safe_w - card_w) * 0.5)
                        .max(0.0)
                        .floor()
                        .min(f32::from(i8::MAX)) as i8;

                    egui::Frame::NONE
                        .fill(palette.focus_card_fill())
                        .shadow(palette.card_shadow())
                        .corner_radius(CornerRadius::same(radius))
                        .outer_margin(Margin {
                            left: side_pad,
                            right: side_pad,
                            top: 0,
                            bottom: 0,
                        })
                        .inner_margin(Margin::symmetric(inner_pad_x as i8, inner_pad_y as i8))
                        .show(ui, |ui| {
                            let inner_w = (card_w - inner_pad_x * 2.0).max(160.0);
                            ui.set_max_width(inner_w);
                            ui.set_min_width(inner_w);
                            ui.spacing_mut().item_spacing.y = if compact { 2.0 } else { SPACE_SM };
                            body(ui, compact)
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
        for (label, status) in &state.delivery_statuses {
            let (detail, row_state) = match status {
                LogonDeliveryStatus::Delivering => (None, DeliveryRowState::Delivering),
                LogonDeliveryStatus::Delivered => (None, DeliveryRowState::Delivered),
                LogonDeliveryStatus::Skipped => (None, DeliveryRowState::Skipped),
                LogonDeliveryStatus::Failed(msg) => (Some(msg.as_str()), DeliveryRowState::Failed),
            };
            delivery_status_row(ui, palette, label.as_str(), detail, row_state);
        }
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

/// Render Mode 2 (`--prompt-pin`, surface `S6`) as a chrome-free Option C utility window.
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

    let resp = compact_surface(ctx, palette, "prompt_pin_scroll", |ui, compact| {
        let subtitle = state.entries.map(|n| {
            if n == 1 {
                "1 entry requested".to_owned()
            } else {
                format!("{n} entries requested")
            }
        });
        header_row(
            ui,
            palette,
            &state.title,
            subtitle.as_deref(),
            None,
            compact,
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
    });

    report.central_rect = Some(resp.response.rect);
    report.record_panel("prompt_central", resp.response.rect);
}

/// Render Mode 3 (`--unlock-on-logon`, surface `S7`) as a chrome-free Option C utility window.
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
        |ui, compact| match state.phase.clone() {
            LogonPhase::EmptyNotice { .. } => {
                header_row(ui, palette, "PinVault", None, None, compact);
                ui.add(
                    egui::Label::new(
                        RichText::new("Vault is empty — nothing to unlock.")
                            .font(font_body_md())
                            .color(palette.on_surface_variant),
                    )
                    .wrap(),
                );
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
                let subtitle = format!("{entries} · Attempt {attempt} of {max_attempts}");
                let tone = if attempts_used > 0 {
                    BadgeTone::Warning
                } else {
                    BadgeTone::Neutral
                };
                header_row(
                    ui,
                    palette,
                    "Unlock PinVault",
                    None,
                    Some((&subtitle, tone)),
                    compact,
                );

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

                    let skip = ghost_button(ui, palette, "Skip", !running);
                    report.record_control(ui, "logon:Cancel", skip.rect, running);
                    if !running
                        && (skip.clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)))
                    {
                        state.dismiss_or_cancel();
                        clear_sensitive_memory(ctx);
                    }
                });
            }
            LogonPhase::Error { title, message, .. } => {
                header_row(
                    ui,
                    palette,
                    &title,
                    None,
                    Some(("Error", BadgeTone::Error)),
                    compact,
                );
                alert_banner(ui, palette, AlertTone::Error, &message);
                render_logon_delivery_and_output(ctx, ui, palette, state);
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
                    None,
                    Some(("Unlocked", BadgeTone::Success)),
                    compact,
                );
            }
        },
    );

    report.central_rect = Some(resp.response.rect);
    report.record_panel("logon_central", resp.response.rect);
}
