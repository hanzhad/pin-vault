use std::time::Instant;

use eframe::egui;
use pin_vault_core::OuterLayer;

use crate::app::FrameLayoutReport;
use crate::s3_dialogs::modal_sheet;
use crate::state::{
    ActiveDialog, DialogStep, LogonDeliveryStatus, ReceiverPreset, SecretDeliverer, UnlockScope,
    VaultUiState, MIN_NEW_PIN_CHARS,
};
use crate::theme::{
    font_medium_for, ThemePalette, BODY_SMALL_SIZE, RADIUS_SMALL, SPACE_1, SPACE_2,
    TITLE_MEDIUM_SIZE,
};
use crate::widgets::{
    clear_egui_sensitive_memory, collapsible_output_box, danger_filled_button, error_alert,
    filled_button, filter_chip, indeterminate_bar, m3_text_input, segmented_control, status_badge,
    tactile_pin_field, text_button, warning_alert, StatusTone,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum BatchScopeTab {
    All,
    ByTag,
    ByTarget,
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

    let esc = modal_sheet(ctx, p, "modal:Unlock", 420.0, busy, report, |ui, scroll_h, report| {
        if state.unlock_live.summary.is_some() {
            ui.label(
                egui::RichText::new("Unlock summary")
                    .font(font_medium_for(ui, TITLE_MEDIUM_SIZE))
                    .color(p.on_surface),
            );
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
                if !state.unlock_live.output.lines().is_empty() || state.unlock_live.output_expanded {
                    if let Some(copied) = collapsible_output_box(
                        ui,
                        p,
                        "Output",
                        state.unlock_live.output.lines(),
                        &mut state.unlock_live.output_filter,
                        &mut state.unlock_live.output_expanded,
                    ) {
                        ctx.copy_text(copied);
                    }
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
            ActiveDialog::Unlock { scope: UnlockScope::EntryTarget { entry, target }, .. } => (format!("Deliver \"{entry}\" to {target}"), "Deliver"),
            _ => ("Unlock vault".to_string(), "Unlock"),
        };
        ui.label(
            egui::RichText::new(title)
                .font(font_medium_for(ui, TITLE_MEDIUM_SIZE))
                .color(p.on_surface),
        );

        egui::ScrollArea::vertical().id_salt("s4a_unlock_scroll").max_height(scroll_h).auto_shrink([false, true]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = SPACE_2;
            let entries = &state.entries;
            let target_in = &mut state.unlock_live.target_input;
            let pin_rev = &mut state.dialog_pin_revealed;
            if let ActiveDialog::Unlock { ref mut scope, ref mut tag_input, ref mut pin, ref error } = state.active_dialog {
                let is_batch = matches!(scope, UnlockScope::All | UnlockScope::ByTag | UnlockScope::ByTarget);
                if is_batch {
                    ui.add_enabled_ui(!busy, |ui| {
                        let all_lbl = format!("All ({entry_count})");
                        let mut tab = match scope {
                            UnlockScope::ByTag => BatchScopeTab::ByTag,
                            UnlockScope::ByTarget => BatchScopeTab::ByTarget,
                            _ => BatchScopeTab::All,
                        };
                        let options = [
                            (BatchScopeTab::All, all_lbl.as_str()),
                            (BatchScopeTab::ByTag, "By tag"),
                            (BatchScopeTab::ByTarget, "By target"),
                        ];
                        if segmented_control(ui, p, egui::Id::new("s4a_unlock_scope"), &options, &mut tab) {
                            *scope = match tab {
                                BatchScopeTab::All => UnlockScope::All,
                                BatchScopeTab::ByTag => UnlockScope::ByTag,
                                BatchScopeTab::ByTarget => UnlockScope::ByTarget,
                            };
                        }
                    });
                }
                match scope {
                    UnlockScope::ByTag => {
                        ui.add_enabled_ui(!busy, |ui| {
                            let r = m3_text_input(ui, p, egui::Id::new("modal:unlock:tag"), tag_input, "Tag name", false, false, false, None);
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
                            let r = m3_text_input(ui, p, egui::Id::new("modal:unlock:target"), target_in, "Receiver target name", false, false, false, None);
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
            let cancel = text_button(ui, p, "Cancel", !busy);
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
    p: &ThemePalette,
    outer: &dyn OuterLayer,
    now: Instant,
    take_focus: bool,
    dialog_focus_armed: &mut bool,
    report: &mut FrameLayoutReport,
) {
    let busy = state.is_dialog_busy();
    let busy_msg = state.dialog_busy_message().map(str::to_string);
    let (mut submit, mut close) = (false, false);

    let esc = modal_sheet(ctx, p, "modal:ViewSecretPrompt", 420.0, busy, report, |ui, _, report| {
        let pin_rev = &mut state.dialog_pin_revealed;
        if let ActiveDialog::ViewSecretPrompt { ref entry_name, ref mut pin, ref error } = state.active_dialog {
            ui.label(egui::RichText::new(format!("View \"{entry_name}\"")).font(font_medium_for(ui, TITLE_MEDIUM_SIZE)).color(p.on_surface));
            ui.label(egui::RichText::new("Enter PIN to decrypt secret for 30 seconds.").size(BODY_SMALL_SIZE).color(p.on_surface_variant));
            ui.add_enabled_ui(!busy, |ui| {
                let pr = tactile_pin_field(ui, p, egui::Id::new("s4_view_pin"), pin, pin_rev, "Vault PIN", take_focus, error.is_some());
                report.record_control(ui, "modal:view_secret:pin", pr.rect, false);
                if pr.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    submit = true;
                }
            });
            if busy {
                indeterminate_bar(ui, p, true);
                ui.label(egui::RichText::new(busy_msg.as_deref().unwrap_or("Decrypting...")).size(BODY_SMALL_SIZE).color(p.on_surface_muted));
            }
            if let Some(ref err) = error {
                error_alert(ui, p, err);
            }
        }
        ui.add_space(SPACE_2);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let ok = filled_button(ui, p, if busy { "Decrypting..." } else { "Decrypt" }, !busy);
            report.record_control(ui, "modal:view_secret:Decrypt", ok.rect, false);
            let cancel = text_button(ui, p, "Cancel", !busy);
            report.record_control(ui, "modal:view_secret:Cancel", cancel.rect, false);
            if !busy && ok.clicked() { submit = true; }
            if !busy && cancel.clicked() { close = true; }
        });
    });

    if submit && !busy {
        clear_egui_sensitive_memory(ctx);
        if state.has_async_outer() {
            if !state.start_reveal_async(Some(ctx.clone())) {
                *dialog_focus_armed = true;
            }
        } else if state.submit_view_secret_prompt(outer, now).is_err() {
            *dialog_focus_armed = true;
        }
    } else if (close || esc) && !busy {
        state.close_dialog();
        clear_egui_sensitive_memory(ctx);
    }
}

#[allow(clippy::too_many_arguments)]
fn render_remove_entry_dialog(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    p: &ThemePalette,
    outer: &dyn OuterLayer,
    step: DialogStep,
    take_focus: bool,
    dialog_focus_armed: &mut bool,
    report: &mut FrameLayoutReport,
) {
    let busy = state.is_dialog_busy();
    let busy_msg = state.dialog_busy_message().map(str::to_string);
    match step {
        DialogStep::Form => {
            let (mut cont, mut close) = (false, false);
            let esc = modal_sheet(ctx, p, "modal:RemoveEntry:Step1", 420.0, false, report, |ui, _, report| {
                if let ActiveDialog::RemoveEntry { ref entry_name, ref mut confirmed, ref error, .. } = state.active_dialog {
                    ui.label(egui::RichText::new(format!("Delete \"{entry_name}\"?")).font(font_medium_for(ui, TITLE_MEDIUM_SIZE)).color(p.on_surface));
                    warning_alert(ui, p, &format!("This permanently removes \"{entry_name}\" and its encrypted data from this device."));
                    let cb = ui.checkbox(confirmed, "I understand this cannot be undone");
                    report.record_control(ui, "modal:remove:confirm", cb.rect, false);
                    if let Some(ref err) = error { error_alert(ui, p, err); }
                    ui.add_space(SPACE_2);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let c = danger_filled_button(ui, p, "Continue", *confirmed);
                        report.record_control(ui, "modal:remove:Continue", c.rect, false);
                        let cancel = text_button(ui, p, "Cancel", true);
                        report.record_control(ui, "modal:remove:Cancel", cancel.rect, false);
                        if c.clicked() { cont = true; }
                        if cancel.clicked() { close = true; }
                    });
                }
            });
            if cont {
                if state.advance_remove_entry().is_ok() {
                    clear_egui_sensitive_memory(ctx);
                    *dialog_focus_armed = true;
                }
            } else if close || esc {
                state.close_dialog();
                clear_egui_sensitive_memory(ctx);
            }
        }
        DialogStep::Pin => {
            let (mut submit, mut back) = (false, false);
            let esc = modal_sheet(ctx, p, "modal:RemoveEntry:Step2", 420.0, busy, report, |ui, _, report| {
                let pin_rev = &mut state.dialog_pin_revealed;
                if let ActiveDialog::RemoveEntry { ref entry_name, ref mut pin, ref error, .. } = state.active_dialog {
                    ui.label(egui::RichText::new(format!("Delete \"{entry_name}\"?")).font(font_medium_for(ui, TITLE_MEDIUM_SIZE)).color(p.on_surface));
                    ui.label(egui::RichText::new("Enter vault PIN to confirm permanent deletion.").size(BODY_SMALL_SIZE).color(p.on_surface_variant));
                    ui.add_enabled_ui(!busy, |ui| {
                        let pr = tactile_pin_field(ui, p, egui::Id::new("s4_rm_pin"), pin, pin_rev, "Vault PIN", take_focus, error.is_some());
                        report.record_control(ui, "modal:remove:pin", pr.rect, false);
                        if pr.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) { submit = true; }
                    });
                    if busy {
                        indeterminate_bar(ui, p, true);
                        ui.label(egui::RichText::new(busy_msg.as_deref().unwrap_or("Deleting...")).size(BODY_SMALL_SIZE).color(p.on_surface_muted));
                    }
                    if let Some(ref err) = error { error_alert(ui, p, err); }
                }
                ui.add_space(SPACE_2);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let del = danger_filled_button(ui, p, if busy { "Deleting..." } else { "Delete permanently" }, !busy);
                    report.record_control(ui, "modal:remove:Delete", del.rect, false);
                    let b = text_button(ui, p, "Back", !busy);
                    report.record_control(ui, "modal:remove:Back", b.rect, false);
                    if !busy && del.clicked() { submit = true; }
                    if !busy && b.clicked() { back = true; }
                });
            });
            if submit && !busy {
                clear_egui_sensitive_memory(ctx);
                if state.has_async_outer() {
                    if !state.start_delete_async(Some(ctx.clone())) { *dialog_focus_armed = true; }
                } else if state.submit_remove_entry(outer).is_err() {
                    *dialog_focus_armed = true;
                }
            } else if (back || esc) && !busy {
                state.back_remove_entry();
                clear_egui_sensitive_memory(ctx);
                *dialog_focus_armed = true;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_repin_dialog(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    p: &ThemePalette,
    outer: &dyn OuterLayer,
    take_focus: bool,
    dialog_focus_armed: &mut bool,
    report: &mut FrameLayoutReport,
) {
    let busy = state.is_dialog_busy();
    let busy_msg = state.dialog_busy_message().map(str::to_string);
    let (mut submit, mut close) = (false, false);

    let esc = modal_sheet(ctx, p, "modal:Repin", 420.0, busy, report, |ui, _, report| {
        ui.label(egui::RichText::new("Change vault PIN").font(font_medium_for(ui, TITLE_MEDIUM_SIZE)).color(p.on_surface));
        ui.label(egui::RichText::new("Atomically re-encrypt all vault entries with a new PIN.").size(BODY_SMALL_SIZE).color(p.on_surface_variant));
        let pin_rev = &mut state.dialog_pin_revealed;
        if let ActiveDialog::Repin { ref mut old_pin, ref mut new_pin, ref mut confirm_pin, ref error } = state.active_dialog {
            ui.add_enabled_ui(!busy, |ui| {
                let r1 = tactile_pin_field(ui, p, egui::Id::new("s4_repin_old"), old_pin, pin_rev, "Current PIN", take_focus, error.is_some());
                report.record_control(ui, "modal:repin:old_pin", r1.rect, false);
                let r2 = tactile_pin_field(ui, p, egui::Id::new("s4_repin_new"), new_pin, pin_rev, "New PIN", false, false);
                report.record_control(ui, "modal:repin:new_pin", r2.rect, false);
                let tone = if new_pin.chars().count() >= MIN_NEW_PIN_CHARS { StatusTone::Success } else { StatusTone::Neutral };
                status_badge(ui, p, &format!("Minimum {MIN_NEW_PIN_CHARS} characters"), tone);
                let r3 = tactile_pin_field(ui, p, egui::Id::new("s4_repin_confirm"), confirm_pin, pin_rev, "Confirm new PIN", false, false);
                report.record_control(ui, "modal:repin:confirm_pin", r3.rect, false);
                if r3.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) { submit = true; }
            });
            if busy {
                indeterminate_bar(ui, p, true);
                ui.label(egui::RichText::new(busy_msg.as_deref().unwrap_or("Re-encrypting...")).size(BODY_SMALL_SIZE).color(p.on_surface_muted));
            }
            if let Some(ref err) = error { error_alert(ui, p, err); }
        }
        ui.add_space(SPACE_2);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let ok = filled_button(ui, p, if busy { "Re-encrypting..." } else { "Update PIN" }, !busy);
            report.record_control(ui, "modal:repin:Update PIN", ok.rect, false);
            let cancel = text_button(ui, p, "Cancel", !busy);
            report.record_control(ui, "modal:repin:Cancel", cancel.rect, false);
            if !busy && ok.clicked() { submit = true; }
            if !busy && cancel.clicked() { close = true; }
        });
    });

    if submit && !busy {
        clear_egui_sensitive_memory(ctx);
        if state.has_async_outer() {
            if !state.start_repin_async(Some(ctx.clone())) { *dialog_focus_armed = true; }
        } else if state.submit_repin(outer).is_err() {
            *dialog_focus_armed = true;
        }
    } else if (close || esc) && !busy {
        state.close_dialog();
        clear_egui_sensitive_memory(ctx);
    }
}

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
