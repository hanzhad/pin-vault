use std::time::Instant;

use eframe::egui::{self, Color32, Stroke};
use pin_vault_core::OuterLayer;

use crate::app::FrameLayoutReport;
use crate::s3_dialogs::{m3_modal_sheet, text_btn};
use crate::state::{
    ActiveDialog, DialogStep, LogonDeliveryStatus, ReceiverPreset, SecretDeliverer, UnlockScope,
    VaultUiState, MIN_NEW_PIN_CHARS,
};
use crate::theme::{
    ThemePalette, BODY_SIZE, BODY_SMALL_SIZE, CAPTION_SIZE, CONTROL_HEIGHT, RADIUS_SMALL,
    SPACE_1, SPACE_2, SPACE_SM, SPACE_XS, TITLE_MEDIUM_SIZE,
};
use crate::widgets::{
    clear_egui_sensitive_memory, collapsible_output_box, error_alert, filled_button, filter_chip,
    indeterminate_bar, show_sensitive_singleline, status_badge, tactile_pin_field, warning_alert,
    StatusTone,
};

fn modal_bounds(ctx: &egui::Context) -> (f32, f32, f32, egui::Rect, egui::Pos2) {
    let screen = ctx.screen_rect();
    let avail = ctx.available_rect();
    let max_w = (screen.width() - 32.0).clamp(240.0, 560.0);
    let max_h = (avail.height() - 24.0).max(160.0);
    let scroll_max_h = (max_h - 170.0).max(80.0);
    let top_pos = egui::pos2(screen.center().x, avail.top() + 8.0);
    (max_w, max_h, scroll_max_h, screen, top_pos)
}

fn primary_button(ui: &mut egui::Ui, palette: &ThemePalette, text: &str) -> egui::Response {
    ui.add(
        egui::Button::new(egui::RichText::new(text).color(Color32::WHITE).strong())
            .fill(palette.accent_primary)
            .stroke(Stroke::new(1.0_f32, palette.accent_primary)),
    )
}

fn danger_button(ui: &mut egui::Ui, palette: &ThemePalette, text: &str) -> egui::Response {
    ui.add(
        egui::Button::new(egui::RichText::new(text).color(palette.danger_fg).strong())
            .fill(palette.danger_bg)
            .stroke(Stroke::new(1.0_f32, palette.danger)),
    )
}

fn field_label(ui: &mut egui::Ui, palette: &ThemePalette, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .size(BODY_SIZE)
            .strong()
            .color(palette.text_secondary),
    );
}

#[allow(clippy::too_many_arguments)]
fn render_pin_row(
    ui: &mut egui::Ui,
    id: egui::Id,
    pin_buf: &mut String,
    hint: &str,
    auto_focus: bool,
    revealed: &mut bool,
    report: &mut FrameLayoutReport,
    control_label: &str,
    inside_scroll: bool,
) -> egui::Response {
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), CONTROL_HEIGHT),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            let toggle_label = if *revealed { "Hide" } else { "Show" };
            let toggle_resp = ui.button(toggle_label);
            report.record_control(
                ui,
                &format!("{control_label}:toggle"),
                toggle_resp.rect,
                inside_scroll,
            );
            if toggle_resp.clicked() {
                *revealed = !*revealed;
            }
            let input_w = (ui.available_width() - 2.0).max(60.0);
            let input_resp = show_sensitive_singleline(
                ui,
                id,
                pin_buf,
                hint,
                auto_focus,
                !*revealed,
                Some(input_w),
            );
            report.record_control(ui, control_label, input_resp.rect, inside_scroll);
            input_resp
        },
    )
    .inner
}

fn render_live_statuses(ui: &mut egui::Ui, p: &ThemePalette, rows: &[(String, LogonDeliveryStatus)]) {
    let fill = if p.is_dark { p.surface_container } else { p.surface_container_low };
    for (lbl, st) in rows {
        egui::Frame::NONE
            .fill(fill)
            .corner_radius(egui::CornerRadius::same(RADIUS_SMALL))
            .inner_margin(egui::Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(lbl).size(BODY_SMALL_SIZE).color(p.on_surface));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (txt, tone) = match st {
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
}

#[allow(clippy::too_many_arguments)]
fn render_unlock_dialog(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    p: &ThemePalette,
    outer: &dyn OuterLayer,
    deliverer: &dyn SecretDeliverer,
    take_focus: bool,
    dialog_focus_armed: &mut bool,
    report: &mut FrameLayoutReport,
) {
    let busy = state.is_dialog_busy();
    let busy_msg = state.dialog_busy_message().map(str::to_string);
    let available_tags = state.available_tags();
    let entry_count = state.entries.len();
    let (mut submit, mut close) = (false, false);

    let esc = m3_modal_sheet(ctx, p, "modal:Unlock", 420.0, busy, report, |ui, scroll_h, report| {
        if state.unlock_live.summary.is_some() {
            ui.label(egui::RichText::new("Unlock summary").size(TITLE_MEDIUM_SIZE).strong().color(p.on_surface));
            if let Some(ref s) = state.unlock_live.summary {
                ui.horizontal_wrapped(|ui| {
                    status_badge(ui, p, &format!("Delivered {}", s.delivered_count()), StatusTone::Success);
                    if s.skipped_count() > 0 {
                        status_badge(ui, p, &format!("Skipped {}", s.skipped_count()), StatusTone::Neutral);
                    }
                    if s.failed_count() > 0 {
                        status_badge(ui, p, &format!("Failed {}", s.failed_count()), StatusTone::Error);
                    }
                });
            }
            egui::ScrollArea::vertical().id_salt("s4b_summary_scroll").max_height(scroll_h).auto_shrink([false, true]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = SPACE_1;
                render_live_statuses(ui, p, &state.unlock_live.statuses);
                if let Some(copied) = collapsible_output_box(
                    ui,
                    p,
                    "s4b_out",
                    state.unlock_live.output.lines(),
                    &mut state.unlock_live.output_filter,
                    &mut state.unlock_live.output_expanded,
                ) {
                    ctx.copy_text(copied);
                }
            });
            ui.add_space(SPACE_2);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let done = filled_button(ui, p, "Done", true);
                report.record_control(ui, "modal:unlock:Done", done.rect, false);
                if done.clicked() { close = true; }
            });
            return;
        }

        let (title, submit_lbl) = match &state.active_dialog {
            ActiveDialog::Unlock { scope: UnlockScope::Selected(n), .. } => (format!("Unlock \"{n}\""), "Unlock & deliver"),
            ActiveDialog::Unlock { scope: UnlockScope::EntryTarget { entry, target }, .. } => (format!("Deliver \"{entry}\" → {target}"), "Deliver"),
            _ => ("Unlock vault".to_string(), "Unlock"),
        };
        ui.label(egui::RichText::new(title).size(TITLE_MEDIUM_SIZE).strong().color(p.on_surface));

        egui::ScrollArea::vertical().id_salt("s4a_unlock_scroll").max_height(scroll_h).auto_shrink([false, true]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = SPACE_2;
            let entries = &state.entries;
            let target_in = &mut state.unlock_live.target_input;
            let pin_rev = &mut state.dialog_pin_revealed;
            if let ActiveDialog::Unlock { ref mut scope, ref mut tag_input, ref mut pin, ref error } = state.active_dialog {
                let is_batch = matches!(scope, UnlockScope::All | UnlockScope::ByTag | UnlockScope::ByTarget);
                if is_batch {
                    ui.add_enabled_ui(!busy, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            if filter_chip(ui, p, &format!("All ({entry_count})"), matches!(scope, UnlockScope::All)).clicked() {
                                *scope = UnlockScope::All;
                            }
                            if filter_chip(ui, p, "By tag", matches!(scope, UnlockScope::ByTag)).clicked() {
                                *scope = UnlockScope::ByTag;
                            }
                            if filter_chip(ui, p, "By target", matches!(scope, UnlockScope::ByTarget)).clicked() {
                                *scope = UnlockScope::ByTarget;
                            }
                        });
                    });
                }
                match scope {
                    UnlockScope::ByTag => {
                        ui.add_enabled_ui(!busy, |ui| {
                            let r = ui.add(egui::TextEdit::singleline(tag_input).hint_text("Tag name").desired_width(f32::INFINITY));
                            report.record_control(ui, "modal:unlock:tag", r.rect, true);
                            if !available_tags.is_empty() {
                                ui.horizontal_wrapped(|ui| {
                                    for t in available_tags.iter().take(6) {
                                        if filter_chip(ui, p, t, tag_input.trim() == t.as_str()).clicked() {
                                            *tag_input = t.clone();
                                        }
                                    }
                                });
                            }
                        });
                        let matched = entries.iter().filter(|e| !tag_input.trim().is_empty() && e.matches_tag(tag_input.trim())).count();
                        status_badge(ui, p, &format!("Matches: {matched} entries"), StatusTone::Neutral);
                    }
                    UnlockScope::ByTarget => {
                        ui.add_enabled_ui(!busy, |ui| {
                            let r = ui.add(egui::TextEdit::singleline(target_in).hint_text("Receiver target name").desired_width(f32::INFINITY));
                            report.record_control(ui, "modal:unlock:target", r.rect, true);
                        });
                        let t = target_in.trim();
                        let matched = entries.iter().filter(|e| !t.is_empty() && e.receivers.iter().any(|r| r.target == t)).count();
                        status_badge(ui, p, &format!("Matches: {matched} entries"), StatusTone::Neutral);
                    }
                    UnlockScope::Selected(name) => {
                        let has_recv = entries.iter().find(|e| e.name == *name).is_some_and(|e| e.receiver_present != Some(false));
                        let sub = if has_recv {
                            "Enter PIN to decrypt and deliver to configured receivers."
                        } else {
                            "Verify encrypted payload and run any configured receiver."
                        };
                        ui.label(egui::RichText::new(sub).size(BODY_SMALL_SIZE).color(p.on_surface_variant));
                    }
                    UnlockScope::EntryTarget { target, .. } => {
                        ui.label(egui::RichText::new(format!("Deliver to target \"{target}\" only.")).size(BODY_SMALL_SIZE).color(p.on_surface_variant));
                    }
                    UnlockScope::All => {}
                }

                ui.add_enabled_ui(!busy, |ui| {
                    let pr = tactile_pin_field(ui, p, egui::Id::new("s4_unlock_pin"), pin, pin_rev, "Vault PIN", take_focus, error.is_some());
                    report.record_control(ui, "modal:unlock:pin", pr.rect, true);
                    if pr.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        submit = true;
                    }
                });
                if let Some(ref err) = error {
                    error_alert(ui, p, err);
                }
            }
            if busy {
                indeterminate_bar(ui, p, true);
                ui.label(egui::RichText::new(busy_msg.as_deref().unwrap_or("Unlocking...")).size(BODY_SMALL_SIZE).color(p.on_surface_muted));
                render_live_statuses(ui, p, &state.unlock_live.statuses);
            }
        });

        ui.add_space(SPACE_2);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let lbl = if busy { "Unlocking..." } else { submit_lbl };
            let ok = filled_button(ui, p, lbl, !busy);
            report.record_control(ui, "modal:unlock:Unlock", ok.rect, false);
            let cancel = text_btn(ui, p, "Cancel", !busy);
            report.record_control(ui, "modal:unlock:Cancel", cancel.rect, false);
            if !busy && ok.clicked() { submit = true; }
            if !busy && cancel.clicked() { close = true; }
        });
    });

    if submit && !busy {
        clear_egui_sensitive_memory(ctx);
        if state.has_async_outer() {
            if !state.start_unlock_async(Some(ctx.clone())) {
                *dialog_focus_armed = true;
            }
        } else if state.submit_unlock_dialog(outer, deliverer).is_err() {
            *dialog_focus_armed = true;
        }
    } else if (close || esc) && !busy {
        state.close_dialog();
        clear_egui_sensitive_memory(ctx);
    }
}

#[allow(clippy::too_many_arguments)]
fn render_view_secret_prompt_dialog(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    palette: &ThemePalette,
    outer: &dyn OuterLayer,
    now: Instant,
    take_focus: bool,
    dialog_focus_armed: &mut bool,
    report: &mut FrameLayoutReport,
) {
    let (max_w, max_h, scroll_max_h, screen, top_pos) = modal_bounds(ctx);
    let mut submit = false;
    let mut close = false;

    let win_resp = egui::Window::new("View Secret")
        .collapsible(false)
        .resizable(false)
        .pivot(egui::Align2::CENTER_TOP)
        .fixed_pos(top_pos)
        .constrain_to(screen.shrink(8.0))
        .default_width(max_w)
        .min_width(max_w)
        .max_size(egui::vec2(max_w, max_h))
        .show(ctx, |ui| {
            ui.set_max_width((max_w - 32.0).max(200.0));
            if let ActiveDialog::ViewSecretPrompt {
                ref entry_name,
                ref mut pin,
                ref error,
            } = state.active_dialog
            {
                let mut enter_pressed = false;
                let scroll_w = (ui.available_width() - 14.0).max(160.0);
                egui::ScrollArea::vertical()
                    .id_salt("view_secret_modal_scroll")
                    .max_height(scroll_max_h)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.set_max_width(ui.available_width().min(scroll_w));
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(format!(
                                    "Enter the vault PIN to decrypt '{entry_name}'."
                                ))
                                .size(BODY_SIZE)
                                .color(palette.text_primary),
                            )
                            .wrap(),
                        );
                        ui.add_space(SPACE_SM);
                        field_label(ui, palette, "Vault PIN:");
                        let pin_resp = render_pin_row(
                            ui,
                            egui::Id::new("view_secret_pin_input"),
                            &mut *pin,
                            "Enter vault PIN",
                            take_focus,
                            &mut state.dialog_pin_revealed,
                            report,
                            "modal:view_secret:pin",
                            true,
                        );
                        if pin_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            enter_pressed = true;
                        }
                        if let Some(ref err) = error {
                            ui.add_space(SPACE_XS);
                            error_alert(ui, palette, err);
                        }
                    });

                ui.add_space(SPACE_SM);
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    let decrypt_resp = primary_button(ui, palette, "Decrypt");
                    report.record_control(
                        ui,
                        "modal:view_secret:Decrypt",
                        decrypt_resp.rect,
                        false,
                    );
                    if decrypt_resp.clicked() || enter_pressed {
                        submit = true;
                    }
                    let cancel_resp = ui.button("Cancel");
                    report.record_control(ui, "modal:view_secret:Cancel", cancel_resp.rect, false);
                    if cancel_resp.clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        close = true;
                    }
                });
            }
        });

    if let Some(resp) = win_resp {
        report.record_modal("modal:ViewSecretPrompt", resp.response.rect);
    }

    if submit {
        if state.submit_view_secret_prompt(outer, now).is_err() {
            *dialog_focus_armed = true;
        }
        clear_egui_sensitive_memory(ctx);
    } else if close {
        state.close_dialog();
        clear_egui_sensitive_memory(ctx);
    }
}

#[allow(clippy::too_many_arguments)]
fn render_remove_entry_dialog(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    palette: &ThemePalette,
    outer: &dyn OuterLayer,
    step: DialogStep,
    take_focus: bool,
    dialog_focus_armed: &mut bool,
    report: &mut FrameLayoutReport,
) {
    let (max_w, max_h, scroll_max_h, screen, top_pos) = modal_bounds(ctx);

    match step {
        DialogStep::Form => {
            let mut next = false;
            let mut close = false;
            let win_resp = egui::Window::new("Delete Entry — Step 1 of 2: Confirm")
                .collapsible(false)
                .resizable(false)
                .pivot(egui::Align2::CENTER_TOP)
                .fixed_pos(top_pos)
                .constrain_to(screen.shrink(8.0))
                .default_width(max_w)
                .min_width(max_w)
                .max_size(egui::vec2(max_w, max_h))
                .show(ctx, |ui| {
                    ui.set_max_width((max_w - 32.0).max(200.0));
                    if let ActiveDialog::RemoveEntry {
                        ref entry_name,
                        ref mut confirmed,
                        ref error,
                        ..
                    } = state.active_dialog
                    {
                        let scroll_w = (ui.available_width() - 14.0).max(160.0);
                        egui::ScrollArea::vertical()
                            .id_salt("remove_entry_step1_scroll")
                            .max_height(scroll_max_h)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.set_max_width(ui.available_width().min(scroll_w));
                                warning_alert(
                                    ui,
                                    palette,
                                    &format!(
                                        "This permanently deletes '{entry_name}.bin' and '{entry_name}.meta'. This action cannot be undone."
                                    ),
                                );
                                ui.add_space(SPACE_SM);
                                let cb = ui.checkbox(
                                    confirmed,
                                    "I understand this permanently deletes the encrypted entry.",
                                );
                                report.record_control(ui, "modal:remove:confirm_cb", cb.rect, true);
                                if let Some(ref err) = error {
                                    ui.add_space(SPACE_XS);
                                    error_alert(ui, palette, err);
                                }
                            });

                        ui.add_space(SPACE_SM);
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            let cont_resp = danger_button(ui, palette, "Continue ->");
                            report.record_control(
                                ui,
                                "modal:remove:Continue ->",
                                cont_resp.rect,
                                false,
                            );
                            if cont_resp.clicked() {
                                next = true;
                            }
                            let cancel_resp = ui.button("Cancel");
                            report.record_control(
                                ui,
                                "modal:remove:Cancel",
                                cancel_resp.rect,
                                false,
                            );
                            if cancel_resp.clicked()
                                || ui.input(|i| i.key_pressed(egui::Key::Escape))
                            {
                                close = true;
                            }
                        });
                    }
                });

            if let Some(resp) = win_resp {
                report.record_modal("modal:RemoveEntry:Step1", resp.response.rect);
            }

            if next {
                if state.advance_remove_entry().is_ok() {
                    clear_egui_sensitive_memory(ctx);
                    *dialog_focus_armed = true;
                }
            } else if close {
                state.close_dialog();
                clear_egui_sensitive_memory(ctx);
            }
        }
        DialogStep::Pin => {
            let mut submit = false;
            let mut back = false;
            let mut close = false;
            let win_resp = egui::Window::new("Delete Entry — Step 2 of 2: Vault PIN")
                .collapsible(false)
                .resizable(false)
                .pivot(egui::Align2::CENTER_TOP)
                .fixed_pos(top_pos)
                .constrain_to(screen.shrink(8.0))
                .default_width(max_w)
                .min_width(max_w)
                .max_size(egui::vec2(max_w, max_h))
                .show(ctx, |ui| {
                    ui.set_max_width((max_w - 32.0).max(200.0));
                    if let ActiveDialog::RemoveEntry {
                        ref entry_name,
                        ref mut pin,
                        ref error,
                        ..
                    } = state.active_dialog
                    {
                        let mut enter_pressed = false;
                        let scroll_w = (ui.available_width() - 14.0).max(160.0);
                        egui::ScrollArea::vertical()
                            .id_salt("remove_entry_step2_scroll")
                            .max_height(scroll_max_h)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.set_max_width(ui.available_width().min(scroll_w));
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(format!(
                                            "Enter the Vault PIN to permanently delete '{entry_name}'."
                                        ))
                                        .size(BODY_SIZE)
                                        .color(palette.text_primary),
                                    )
                                    .wrap(),
                                );
                                ui.add_space(SPACE_SM);
                                field_label(ui, palette, "Vault PIN *");
                                let pin_resp = render_pin_row(
                                    ui,
                                    egui::Id::new("rm_pin_input"),
                                    &mut *pin,
                                    "Vault PIN",
                                    take_focus,
                                    &mut state.dialog_pin_revealed,
                                    report,
                                    "modal:remove:pin",
                                    true,
                                );
                                if pin_resp.lost_focus()
                                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                {
                                    enter_pressed = true;
                                }
                                if let Some(ref err) = error {
                                    ui.add_space(SPACE_XS);
                                    error_alert(ui, palette, err);
                                }
                            });

                        ui.add_space(SPACE_SM);
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            let del_resp = danger_button(ui, palette, "Delete Entry");
                            report.record_control(
                                ui,
                                "modal:remove:Delete Entry",
                                del_resp.rect,
                                false,
                            );
                            if del_resp.clicked() || enter_pressed {
                                submit = true;
                            }
                            let back_resp = ui.button("<- Back");
                            report.record_control(
                                ui,
                                "modal:remove:<- Back",
                                back_resp.rect,
                                false,
                            );
                            if back_resp.clicked() {
                                back = true;
                            }
                            let cancel_resp = ui.button("Cancel");
                            report.record_control(
                                ui,
                                "modal:remove:Cancel2",
                                cancel_resp.rect,
                                false,
                            );
                            if cancel_resp.clicked()
                                || ui.input(|i| i.key_pressed(egui::Key::Escape))
                            {
                                close = true;
                            }
                        });
                    }
                });

            if let Some(resp) = win_resp {
                report.record_modal("modal:RemoveEntry:Step2", resp.response.rect);
            }

            if submit {
                let res = state.submit_remove_entry(outer);
                clear_egui_sensitive_memory(ctx);
                if res.is_err() {
                    *dialog_focus_armed = true;
                }
            } else if back {
                state.back_remove_entry();
                clear_egui_sensitive_memory(ctx);
                *dialog_focus_armed = true;
            } else if close {
                state.close_dialog();
                clear_egui_sensitive_memory(ctx);
            }
        }
    }
}

fn render_repin_dialog(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    palette: &ThemePalette,
    outer: &dyn OuterLayer,
    take_focus: bool,
    dialog_focus_armed: &mut bool,
    report: &mut FrameLayoutReport,
) {
    let (max_w, max_h, scroll_max_h, screen, top_pos) = modal_bounds(ctx);
    let mut submit = false;
    let mut close = false;

    let win_resp = egui::Window::new("Repin Vault")
        .collapsible(false)
        .resizable(false)
        .pivot(egui::Align2::CENTER_TOP)
        .fixed_pos(top_pos)
        .constrain_to(screen.shrink(8.0))
        .default_width(max_w)
        .min_width(max_w)
        .max_size(egui::vec2(max_w, max_h))
        .show(ctx, |ui| {
            ui.set_max_width((max_w - 32.0).max(200.0));
            if let ActiveDialog::Repin {
                ref mut old_pin,
                ref mut new_pin,
                ref mut confirm_pin,
                ref error,
            } = state.active_dialog
            {
                let mut enter_pressed = false;
                let scroll_w = (ui.available_width() - 14.0).max(160.0);
                egui::ScrollArea::vertical()
                    .id_salt("repin_modal_scroll")
                    .max_height(scroll_max_h)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.set_max_width(ui.available_width().min(scroll_w));
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(format!(
                                    "Re-encrypt all entries atomically under a new Vault PIN (min {MIN_NEW_PIN_CHARS} characters)."
                                ))
                                .size(BODY_SIZE)
                                .color(palette.text_primary),
                            )
                            .wrap(),
                        );

                        ui.add_space(SPACE_SM);
                        field_label(ui, palette, "Current PIN *");
                        let old_resp = render_pin_row(
                            ui,
                            egui::Id::new("repin_old_input"),
                            &mut *old_pin,
                            "Current PIN",
                            take_focus,
                            &mut state.dialog_pin_revealed,
                            report,
                            "modal:repin:old_pin",
                            true,
                        );
                        let _ = old_resp;

                        ui.add_space(SPACE_SM);
                        ui.horizontal_wrapped(|ui| {
                            field_label(ui, palette, "New PIN *");
                            let chars = new_pin.chars().count();
                            ui.label(
                                egui::RichText::new(format!(
                                    "{chars} chars (min {MIN_NEW_PIN_CHARS})"
                                ))
                                .size(CAPTION_SIZE)
                                .color(if chars >= MIN_NEW_PIN_CHARS {
                                    palette.success
                                } else {
                                    palette.text_muted
                                }),
                            );
                        });
                        let new_resp = show_sensitive_singleline(
                            ui,
                            egui::Id::new("repin_new_input"),
                            &mut *new_pin,
                            "New PIN",
                            false,
                            !state.dialog_pin_revealed,
                            None,
                        );
                        report.record_control(ui, "modal:repin:new_pin", new_resp.rect, true);

                        ui.add_space(SPACE_SM);
                        field_label(ui, palette, "Confirm New PIN *");
                        let confirm_resp = show_sensitive_singleline(
                            ui,
                            egui::Id::new("repin_confirm_input"),
                            &mut *confirm_pin,
                            "Repeat new PIN",
                            false,
                            !state.dialog_pin_revealed,
                            None,
                        );
                        report.record_control(
                            ui,
                            "modal:repin:confirm_pin",
                            confirm_resp.rect,
                            true,
                        );
                        if confirm_resp.lost_focus()
                            && ui.input(|i| i.key_pressed(egui::Key::Enter))
                        {
                            enter_pressed = true;
                        }
                        if let Some(ref err) = error {
                            ui.add_space(SPACE_XS);
                            error_alert(ui, palette, err);
                        }
                    });

                ui.add_space(SPACE_SM);
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    let change_resp = primary_button(ui, palette, "Change PIN");
                    report.record_control(ui, "modal:repin:Change PIN", change_resp.rect, false);
                    if change_resp.clicked() || enter_pressed {
                        submit = true;
                    }
                    let cancel_resp = ui.button("Cancel");
                    report.record_control(ui, "modal:repin:Cancel", cancel_resp.rect, false);
                    if cancel_resp.clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        close = true;
                    }
                });
            }
        });

    if let Some(resp) = win_resp {
        report.record_modal("modal:Repin", resp.response.rect);
    }

    if submit {
        if state.submit_repin(outer).is_err() {
            *dialog_focus_armed = true;
        }
        clear_egui_sensitive_memory(ctx);
    } else if close {
        state.close_dialog();
        clear_egui_sensitive_memory(ctx);
    }
}

/// Render the active modal dialog for Mode 1 and record layout telemetry.
#[allow(clippy::too_many_arguments)]
pub fn render_active_dialog(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    palette: &ThemePalette,
    outer: &dyn OuterLayer,
    deliverer: &dyn SecretDeliverer,
    now: Instant,
    dialog_focus_armed: &mut bool,
    _receiver_preset: &mut ReceiverPreset,
    report: &mut FrameLayoutReport,
) {
    let take_focus = std::mem::take(dialog_focus_armed);
    match state.active_dialog {
        ActiveDialog::None => {}
        ActiveDialog::Unlock { .. } => render_unlock_dialog(
            ctx,
            state,
            palette,
            outer,
            deliverer,
            take_focus,
            dialog_focus_armed,
            report,
        ),
        ActiveDialog::ViewSecretPrompt { .. } => render_view_secret_prompt_dialog(
            ctx,
            state,
            palette,
            outer,
            now,
            take_focus,
            dialog_focus_armed,
            report,
        ),
        ActiveDialog::AddEntry(ref form) => crate::s3_dialogs::render_add_entry_dialog(
            ctx, state, palette, outer, form.step, take_focus, dialog_focus_armed, report,
        ),
        ActiveDialog::UpdateEntry(ref form) => crate::s3_dialogs::render_update_entry_dialog(
            ctx, state, palette, outer, form.step, take_focus, dialog_focus_armed, report,
        ),
        ActiveDialog::RemoveEntry { step, .. } => render_remove_entry_dialog(
            ctx,
            state,
            palette,
            outer,
            step,
            take_focus,
            dialog_focus_armed,
            report,
        ),
        ActiveDialog::Repin { .. } => render_repin_dialog(
            ctx,
            state,
            palette,
            outer,
            take_focus,
            dialog_focus_armed,
            report,
        ),
    }
}
