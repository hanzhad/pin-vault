use std::io::Write;
use std::time::Duration;

use eframe::egui::{self, Color32, CornerRadius, Margin, Stroke};
use pin_vault_core::OuterLayer;

use crate::app::FrameLayoutReport;
use crate::icon::draw_brand_emblem;
use crate::state::{LogonDeliveryStatus, LogonPhase, LogonState, PinPromptState, SecretDeliverer};
use crate::theme::{
    ThemePalette, BODY_MEDIUM_SIZE, BODY_SMALL_SIZE, LABEL_LARGE_SIZE, RADIUS_LARGE, RADIUS_PILL,
    RADIUS_SMALL, SPACE_1, SPACE_2, SPACE_3, TITLE_MEDIUM_SIZE,
};
use crate::widgets::{
    clear_egui_sensitive_memory, collapsible_output_box, filled_button, indeterminate_bar,
    status_badge, tactile_pin_field, tonal_button, StatusTone,
};

fn text_btn(ui: &mut egui::Ui, p: &ThemePalette, label: &str, enabled: bool) -> egui::Response {
    let fg = if enabled { p.on_surface_variant } else { p.on_surface_muted };
    let btn = egui::Button::new(egui::RichText::new(label).size(LABEL_LARGE_SIZE).color(fg))
        .fill(Color32::TRANSPARENT)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(RADIUS_PILL))
        .min_size(egui::vec2(0.0, 40.0));
    ui.add_enabled(enabled, btn)
}

fn header_row(ui: &mut egui::Ui, p: &ThemePalette, title: &str, badge: Option<(&str, StatusTone)>) {
    ui.horizontal_wrapped(|ui| {
        draw_brand_emblem(ui, 22.0, p);
        ui.label(egui::RichText::new(title).size(TITLE_MEDIUM_SIZE).strong().color(p.on_surface));
        if let Some((txt, tone)) = badge {
            status_badge(ui, p, txt, tone);
        }
    });
}

fn compact_panel<R>(
    ctx: &egui::Context,
    p: &ThemePalette,
    id: &str,
    max_w: f32,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    let fill = if p.is_dark { p.surface_container_high } else { p.surface_container_lowest };
    let stroke = if p.is_dark { Stroke::new(1.0_f32, p.outline_variant) } else { Stroke::NONE };
    let frame = egui::Frame::NONE.fill(p.surface).inner_margin(Margin::same(8));
    egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
        let panel_w = ui.available_width();
        egui::ScrollArea::vertical().id_salt(id).auto_shrink([false, false]).show(ui, |ui| {
            let avail_w = ui.available_width().min(panel_w);
            ui.set_max_width(avail_w);
            let pad = (((avail_w - avail_w.min(max_w).max(200.0)) * 0.5).max(0.0).round()).min(i8::MAX as f32) as i8;
            egui::Frame::NONE
                .fill(fill)
                .stroke(stroke)
                .corner_radius(CornerRadius::same(RADIUS_LARGE))
                .outer_margin(Margin { left: pad, right: pad, top: 0, bottom: 0 })
                .inner_margin(Margin::symmetric(16, 12))
                .show(ui, |ui| {
                    let w = ui.available_width();
                    if w.is_finite() { ui.set_max_width(w); ui.set_min_width(w); }
                    ui.spacing_mut().item_spacing.y = SPACE_2;
                    body(ui)
                })
                .inner
        })
        .inner
    })
}

fn toggle_rect_beside(ui: &egui::Ui, pin_rect: egui::Rect) -> egui::Rect {
    let left = pin_rect.right() + ui.spacing().item_spacing.x.max(2.0);
    egui::Rect::from_min_max(egui::pos2(left, pin_rect.top()), egui::pos2(left + 36.0, pin_rect.bottom()))
}

fn render_logon_output(ctx: &egui::Context, ui: &mut egui::Ui, p: &ThemePalette, state: &mut LogonState) {
    let row_fill = if p.is_dark { p.surface_container } else { p.surface_container_low };
    for (label, status) in &state.delivery_statuses {
        egui::Frame::NONE
            .fill(row_fill)
            .corner_radius(CornerRadius::same(RADIUS_SMALL))
            .inner_margin(Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(label).size(BODY_SMALL_SIZE).color(p.on_surface));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (txt, tone) = match status {
                            LogonDeliveryStatus::Delivering => ("Delivering", StatusTone::Neutral),
                            LogonDeliveryStatus::Delivered => ("Delivered", StatusTone::Success),
                            LogonDeliveryStatus::Skipped => ("Skipped", StatusTone::Neutral),
                            LogonDeliveryStatus::Failed(_) => ("Failed", StatusTone::Error),
                        };
                        status_badge(ui, p, txt, tone);
                    });
                });
            });
    }
    if !state.output_buffer.lines().is_empty() {
        if let Some(copied) = collapsible_output_box(
            ui, p, "Output", state.output_buffer.lines(), &mut state.output_filter, &mut state.output_expanded,
        ) {
            ctx.copy_text(copied);
        }
    }
}

/// Render Mode 2 (`--prompt-pin`, surface `S6`) with Material 3 framing and layout telemetry.
pub fn render_prompt_pin_ui(
    ctx: &egui::Context,
    state: &mut PinPromptState,
    palette: &ThemePalette,
    focus_armed: &mut bool,
    writer: &mut dyn Write,
    report: &mut FrameLayoutReport,
) {
    let resp = compact_panel(ctx, palette, "prompt_pin_scroll", 380.0, |ui| {
        let count_lbl = state.entries.map(|n| if n == 1 { "1 entry".into() } else { format!("{n} entries") });
        header_row(ui, palette, &state.title, count_lbl.as_deref().map(|s| (s, StatusTone::Neutral)));

        let take_focus = std::mem::take(focus_armed);
        let pin_resp = tactile_pin_field(
            ui, palette, egui::Id::new("prompt_pin_input"),
            &mut state.pin_input, &mut state.pin_revealed, "Enter Vault PIN", take_focus, state.error.is_some(),
        );
        report.record_control(ui, "prompt:pin_input", pin_resp.rect, false);
        report.record_control(ui, "prompt:pin_reveal_toggle", toggle_rect_beside(ui, pin_resp.rect), false);
        let enter = pin_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));

        if let Some(ref err) = state.error {
            ui.add(egui::Label::new(egui::RichText::new(err).size(BODY_SMALL_SIZE).color(palette.error)).wrap());
        }

        ui.add_space(SPACE_1);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let unlock = filled_button(ui, palette, "Unlock", true);
            report.record_control(ui, "prompt:Unlock", unlock.rect, false);
            if unlock.clicked() || enter {
                state.submit(writer);
                let _ = writer.flush();
                clear_egui_sensitive_memory(ctx);
                *focus_armed = true;
            }
            let cancel = text_btn(ui, palette, "Cancel", true);
            report.record_control(ui, "prompt:Cancel", cancel.rect, false);
            if cancel.clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                state.cancel();
                clear_egui_sensitive_memory(ctx);
            }
        });
    });

    report.central_rect = Some(resp.response.rect);
    report.record_panel("prompt_central", resp.response.rect);
}

/// Render Mode 3 (`--unlock-on-logon`, surface `S7`) with Material 3 framing and async worker state.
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
    if state.poll_worker() && matches!(state.phase, LogonPhase::PromptPin { .. }) {
        *focus_armed = true;
    }
    let running = state.is_unlocking();
    if running { ctx.request_repaint_after(Duration::from_millis(33)); }

    let resp = compact_panel(ctx, palette, "logon_unlock_scroll", 440.0, |ui| match state.phase.clone() {
        LogonPhase::EmptyNotice { .. } => {
            header_row(ui, palette, "PinVault", None);
            ui.add(egui::Label::new(egui::RichText::new("Vault is empty — nothing to unlock.").size(BODY_MEDIUM_SIZE).color(palette.on_surface_variant)).wrap());
            ui.add_space(SPACE_1);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let close = tonal_button(ui, palette, "Close", true);
                report.record_control(ui, "logon:Close", close.rect, false);
                if close.clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    state.dismiss_or_cancel();
                }
            });
            ctx.request_repaint_after(Duration::from_millis(200));
        }
        LogonPhase::PromptPin { attempts_used, max_attempts, error } => {
            let attempt = attempts_used.saturating_add(1).min(max_attempts);
            let entries = if state.entries.len() == 1 { "1 entry".into() } else { format!("{} entries", state.entries.len()) };
            let badge = format!("{entries} · Attempt {attempt} of {max_attempts}");
            let tone = if attempts_used > 0 { StatusTone::Warning } else { StatusTone::Neutral };
            header_row(ui, palette, "Unlock PinVault", Some((&badge, tone)));

            let take_focus = !running && std::mem::take(focus_armed);
            let mut enter = false;
            ui.add_enabled_ui(!running, |ui| {
                let pin_resp = tactile_pin_field(
                    ui, palette, egui::Id::new("logon_pin_input"),
                    &mut state.pin_input, &mut state.pin_revealed, "Vault PIN", take_focus, error.is_some() && !running,
                );
                report.record_control(ui, "logon:pin_input", pin_resp.rect, false);
                report.record_control(ui, "logon:pin_reveal_toggle", toggle_rect_beside(ui, pin_resp.rect), false);
                if !running && pin_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    enter = true;
                }
            });

            if !running {
                if let Some(ref err) = error {
                    ui.add(egui::Label::new(egui::RichText::new(err).size(BODY_SMALL_SIZE).color(palette.error)).wrap());
                }
            }
            if running {
                indeterminate_bar(ui, palette, true);
                ui.label(egui::RichText::new(state.progress_message.as_deref().unwrap_or("Unlocking...")).size(BODY_SMALL_SIZE).color(palette.on_surface_muted));
                render_logon_output(ctx, ui, palette, state);
            }

            ui.add_space(SPACE_1);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let unlock = filled_button(ui, palette, if running { "Unlocking..." } else { "Unlock" }, !running);
                report.record_control(ui, "logon:Unlock", unlock.rect, false);
                if !running && (unlock.clicked() || enter) {
                    if state.has_async_outer() {
                        let started = state.submit_pin_async(Some(ctx.clone()));
                        clear_egui_sensitive_memory(ctx);
                        if !started { *focus_armed = true; }
                    } else {
                        state.submit_pin(outer, deliverer);
                        clear_egui_sensitive_memory(ctx);
                        *focus_armed = true;
                    }
                }
                let cancel = text_btn(ui, palette, "Cancel", !running);
                report.record_control(ui, "logon:Cancel", cancel.rect, false);
                if !running && (cancel.clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape))) {
                    state.dismiss_or_cancel();
                    clear_egui_sensitive_memory(ctx);
                }
            });
        }
        LogonPhase::Error { title, message, .. } => {
            header_row(ui, palette, &title, Some(("Error", StatusTone::Error)));
            egui::Frame::NONE
                .fill(palette.error_container)
                .corner_radius(CornerRadius::same(RADIUS_SMALL))
                .inner_margin(Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    let w = ui.available_width();
                    if w.is_finite() { ui.set_max_width(w); ui.set_min_width(w); }
                    ui.add(egui::Label::new(egui::RichText::new(&message).size(BODY_SMALL_SIZE).color(palette.on_error_container)).wrap());
                });
            render_logon_output(ctx, ui, palette, state);
            ui.add_space(SPACE_3);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let dismiss = tonal_button(ui, palette, "Dismiss", true);
                report.record_control(ui, "logon:Dismiss", dismiss.rect, true);
                if dismiss.clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    state.dismiss_or_cancel();
                }
            });
        }
        LogonPhase::Done => {
            header_row(ui, palette, state.last_batch_summary.as_deref().unwrap_or("Vault unlocked."), Some(("Unlocked", StatusTone::Success)));
        }
    });

    report.central_rect = Some(resp.response.rect);
    report.record_panel("logon_central", resp.response.rect);
}
