use std::time::Instant;

use eframe::egui::{self, Color32, Stroke};
use pin_vault_core::memory::MAX_SECRET_BYTES;
use pin_vault_core::meta::MAX_DESCRIPTION_BYTES;
use pin_vault_core::OuterLayer;

use crate::app::FrameLayoutReport;
use crate::state::{
    ActiveDialog, DialogStep, ReceiverDraft, ReceiverPreset, SecretDeliverer, UnlockScope,
    VaultUiState, MIN_NEW_PIN_CHARS,
};
use crate::theme::{
    ThemePalette, BODY_SIZE, CAPTION_SIZE, CONTROL_HEIGHT, SECTION_HEADING_SIZE, SPACE_SM,
    SPACE_XS,
};
use crate::widgets::{
    badge_pill, clear_egui_sensitive_memory, error_alert, field_error_text, indeterminate_bar,
    receiver_builder_ui, show_sensitive_singleline, warning_alert,
};

const QUICK_KINDS: &[&str] = &["token", "password", "api-key", "ssh-key", "env"];

#[allow(clippy::too_many_arguments)]
fn render_receiver_section_ui(
    ui: &mut egui::Ui,
    palette: &ThemePalette,
    receivers: &mut Vec<ReceiverDraft>,
    receiver: &mut String,
    receiver_target: &str,
    receiver_mode: &mut crate::state::ReceiverMode,
    receiver_preset: &mut ReceiverPreset,
    probe_cache: &mut crate::state::ReceiverProbeCache,
    error: Option<&str>,
    prefix: &str,
    report: &mut FrameLayoutReport,
) {
    if receivers.is_empty() {
        receiver_builder_ui(ui, palette, receiver, receiver_mode, receiver_preset, probe_cache, error);
        let add_btn = ui.button("+ Add Receiver");
        report.record_control(ui, &format!("{prefix}:recv_add"), add_btn.rect, true);
        if add_btn.clicked() {
            if !receiver.trim().is_empty() {
                receivers.push(ReceiverDraft {
                    target: receiver_target.trim().to_string(),
                    command: receiver.trim().to_string(),
                    tags_csv: String::new(),
                });
            }
            receivers.push(ReceiverDraft::default());
        }
        return;
    }
    let mut remove_idx = None;
    for (idx, draft) in receivers.iter_mut().enumerate() {
        ui.push_id((prefix, idx), |ui| {
            ui.horizontal(|ui| {
                let t = ui.add(egui::TextEdit::singleline(&mut draft.target).hint_text("target").desired_width(120.0));
                report.record_control(ui, &format!("{prefix}:recv_target_{idx}"), t.rect, true);
                let tags = ui.add(egui::TextEdit::singleline(&mut draft.tags_csv).hint_text("tags (csv)").desired_width(120.0));
                report.record_control(ui, &format!("{prefix}:recv_tags_{idx}"), tags.rect, true);
                let rm = ui.button("Remove");
                report.record_control(ui, &format!("{prefix}:recv_rm_{idx}"), rm.rect, true);
                if rm.clicked() {
                    remove_idx = Some(idx);
                }
            });
            let cmd = ui.add(egui::TextEdit::singleline(&mut draft.command).hint_text("receiver command").code_editor().desired_width(f32::INFINITY));
            report.record_control(ui, &format!("{prefix}:recv_cmd_{idx}"), cmd.rect, true);
            ui.add_space(SPACE_XS);
        });
    }
    if let Some(idx) = remove_idx {
        receivers.remove(idx);
    }
    let add_btn = ui.button("+ Add Receiver");
    report.record_control(ui, &format!("{prefix}:recv_add"), add_btn.rect, true);
    if add_btn.clicked() {
        receivers.push(ReceiverDraft::default());
    }
    field_error_text(ui, palette, error);
}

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

fn render_kind_chips(ui: &mut egui::Ui, palette: &ThemePalette, kind: &mut String) {
    ui.horizontal_wrapped(|ui| {
        ui.label(
            egui::RichText::new("Quick kind:")
                .size(CAPTION_SIZE)
                .color(palette.text_muted),
        );
        for candidate in QUICK_KINDS {
            let active = kind.trim() == *candidate;
            if ui.selectable_label(active, *candidate).clicked() {
                *kind = (*candidate).to_string();
            }
        }
    });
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

#[allow(clippy::too_many_arguments)]
fn render_unlock_dialog(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    palette: &ThemePalette,
    outer: &dyn OuterLayer,
    deliverer: &dyn SecretDeliverer,
    take_focus: bool,
    dialog_focus_armed: &mut bool,
    report: &mut FrameLayoutReport,
) {
    let (max_w, max_h, scroll_max_h, screen, top_pos) = modal_bounds(ctx);
    let available_tags = state.available_tags();
    let entries_snapshot = state.entries.clone();
    let mut submit = false;
    let mut close = false;

    let win_resp = egui::Window::new("Unlock Entries")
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
            if let ActiveDialog::Unlock {
                ref scope,
                ref mut tag_input,
                ref mut pin,
                ref error,
            } = state.active_dialog
            {
                let mut enter_pressed = false;
                let scroll_w = (ui.available_width() - 14.0).max(160.0);
                egui::ScrollArea::vertical()
                    .id_salt("unlock_modal_scroll")
                    .max_height(scroll_max_h)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.set_max_width(ui.available_width().min(scroll_w));
                        match scope {
                            UnlockScope::All => {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(format!(
                                            "Unlock and deliver all {} entry(s) in the vault.",
                                            entries_snapshot.len()
                                        ))
                                        .size(BODY_SIZE)
                                        .color(palette.text_primary),
                                    )
                                    .wrap(),
                                );
                            }
                            UnlockScope::Selected(name) => {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(format!(
                                            "Unlock and deliver entry '{name}'."
                                        ))
                                        .size(BODY_SIZE)
                                        .color(palette.text_primary),
                                    )
                                    .wrap(),
                                );
                            }
                            UnlockScope::ByTag => {
                                field_label(ui, palette, "Tag:");
                                let tag_resp = ui.add(
                                    egui::TextEdit::singleline(tag_input)
                                        .hint_text("Enter tag name")
                                        .desired_width(f32::INFINITY),
                                );
                                report.record_control(ui, "modal:unlock:tag_input", tag_resp.rect, true);

                                if !available_tags.is_empty() {
                                    ui.add_space(SPACE_XS);
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            egui::RichText::new("Existing tags:")
                                                .size(CAPTION_SIZE)
                                                .color(palette.text_muted),
                                        );
                                        for tag in &available_tags {
                                            let active = tag_input.trim() == tag;
                                            let chip = ui.selectable_label(active, tag);
                                            report.record_control(
                                                ui,
                                                &format!("modal:unlock:tag_chip:{tag}"),
                                                chip.rect,
                                                true,
                                            );
                                            if chip.clicked() {
                                                *tag_input = tag.clone();
                                            }
                                        }
                                    });
                                }

                                ui.add_space(SPACE_XS);
                                let match_count = crate::state::tag_match_count(&entries_snapshot, tag_input);
                                let match_text = if match_count == 1 {
                                    "1 matching entry".to_string()
                                } else {
                                    format!("{match_count} matching entries")
                                };
                                badge_pill(
                                    ui,
                                    &match_text,
                                    if match_count > 0 {
                                        palette.info_bg
                                    } else {
                                        palette.bg_elevated
                                    },
                                    if match_count > 0 {
                                        palette.info_fg
                                    } else {
                                        palette.text_secondary
                                    },
                                );
                            }
                        }

                        ui.add_space(SPACE_SM);
                        field_label(ui, palette, "Vault PIN:");
                        let pin_resp = render_pin_row(
                            ui,
                            egui::Id::new("unlock_pin_input"),
                            &mut *pin,
                            "Enter vault PIN",
                            take_focus,
                            &mut state.dialog_pin_revealed,
                            report,
                            "modal:unlock:pin",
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
                    let unlock_resp = primary_button(ui, palette, "Unlock");
                    report.record_control(ui, "modal:unlock:Unlock", unlock_resp.rect, false);
                    if unlock_resp.clicked() || enter_pressed {
                        submit = true;
                    }
                    let cancel_resp = ui.button("Cancel");
                    report.record_control(ui, "modal:unlock:Cancel", cancel_resp.rect, false);
                    if cancel_resp.clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        close = true;
                    }
                });
            }
        });

    if let Some(resp) = win_resp {
        report.record_modal("modal:Unlock", resp.response.rect);
    }

    if submit {
        if state.submit_unlock_dialog(outer, deliverer).is_err() {
            *dialog_focus_armed = true;
        }
        clear_egui_sensitive_memory(ctx);
    } else if close {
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
fn render_add_entry_dialog(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    palette: &ThemePalette,
    outer: &dyn OuterLayer,
    step: DialogStep,
    take_focus: bool,
    dialog_focus_armed: &mut bool,
    receiver_preset: &mut ReceiverPreset,
    report: &mut FrameLayoutReport,
) {
    let (max_w, max_h, scroll_max_h, screen, top_pos) = modal_bounds(ctx);
    let is_empty_vault = state.entries.is_empty();

    match step {
        DialogStep::Form => {
            let mut next = false;
            let mut close = false;
            let win_resp = egui::Window::new("Add Secret — Step 1 of 2: Entry Details")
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
                    let mut probe_cache = std::mem::take(&mut state.receiver_probe_cache);
                    if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
                        let summary_error = form.error.clone();
                        let scroll_w = (ui.available_width() - 14.0).max(160.0);
                        egui::ScrollArea::vertical()
                            .id_salt("add_entry_step1_scroll")
                            .max_height(scroll_max_h)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.set_max_width(ui.available_width().min(scroll_w));
                                if let Some(ref err) = summary_error {
                                    error_alert(ui, palette, err);
                                    ui.add_space(SPACE_XS);
                                }
                                field_label(ui, palette, "Entry Name *");
                                let name_resp = ui.add(
                                    egui::TextEdit::singleline(&mut form.name)
                                        .hint_text("e.g. github-pat")
                                        .desired_width(f32::INFINITY),
                                );
                                report.record_control(ui, "modal:add:name", name_resp.rect, true);
                                if take_focus {
                                    name_resp.request_focus();
                                }
                                field_error_text(ui, palette, form.field_errors.name.as_deref());

                                ui.add_space(SPACE_SM);
                                ui.horizontal_wrapped(|ui| {
                                    field_label(ui, palette, "Secret Value *");
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "{} / {} bytes",
                                            form.secret.len(),
                                            MAX_SECRET_BYTES
                                        ))
                                        .size(CAPTION_SIZE)
                                        .color(if form.secret.len() > MAX_SECRET_BYTES {
                                            palette.danger
                                        } else {
                                            palette.text_muted
                                        }),
                                    );
                                });
                                let _ = render_pin_row(
                                    ui,
                                    egui::Id::new("add_secret_input"),
                                    &mut form.secret,
                                    "Secret value",
                                    false,
                                    &mut form.secret_revealed,
                                    report,
                                    "modal:add:secret",
                                    true,
                                );
                                field_error_text(ui, palette, form.field_errors.secret.as_deref());

                                ui.add_space(SPACE_SM);
                                field_label(ui, palette, "Note (optional, single line)");
                                let note_resp = show_sensitive_singleline(
                                    ui,
                                    egui::Id::new("add_note_input"),
                                    &mut form.note,
                                    "Optional single-line note",
                                    false,
                                    false,
                                    None,
                                );
                                report.record_control(ui, "modal:add:note", note_resp.rect, true);
                                field_error_text(ui, palette, form.field_errors.note.as_deref());

                                ui.add_space(SPACE_SM);
                                field_label(ui, palette, "Receiver Command");
                                render_receiver_section_ui(
                                    ui, palette, &mut form.receivers, &mut form.receiver,
                                    &form.receiver_target, &mut form.receiver_mode, receiver_preset,
                                    &mut probe_cache, form.field_errors.receiver.as_deref(),
                                    "modal:add", report,
                                );

                                ui.add_space(SPACE_XS);
                                ui.label(
                                    egui::RichText::new("Metadata (optional)")
                                        .size(SECTION_HEADING_SIZE)
                                        .strong()
                                        .color(palette.text_primary),
                                );
                                ui.add_space(SPACE_XS);

                                field_label(ui, palette, "Kind");
                                render_kind_chips(ui, palette, &mut form.kind);
                                let kind_resp = ui.add(
                                    egui::TextEdit::singleline(&mut form.kind)
                                        .hint_text("e.g. token, api-key")
                                        .desired_width(f32::INFINITY),
                                );
                                report.record_control(ui, "modal:add:kind", kind_resp.rect, true);
                                field_error_text(ui, palette, form.field_errors.kind.as_deref());

                                ui.add_space(SPACE_XS);
                                field_label(ui, palette, "Tags (comma-separated)");
                                let tags_resp = ui.add(
                                    egui::TextEdit::singleline(&mut form.tags_csv)
                                        .hint_text("e.g. work, ci, github")
                                        .desired_width(f32::INFINITY),
                                );
                                report.record_control(ui, "modal:add:tags", tags_resp.rect, true);
                                field_error_text(ui, palette, form.field_errors.tags.as_deref());

                                ui.add_space(SPACE_XS);
                                ui.horizontal_wrapped(|ui| {
                                    field_label(ui, palette, "Description");
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "{} / {} bytes",
                                            form.description.len(),
                                            MAX_DESCRIPTION_BYTES
                                        ))
                                        .size(CAPTION_SIZE)
                                        .color(if form.description.len() > MAX_DESCRIPTION_BYTES {
                                            palette.danger
                                        } else {
                                            palette.text_muted
                                        }),
                                    );
                                });
                                let desc_resp = ui.add(
                                    egui::TextEdit::singleline(&mut form.description)
                                        .hint_text("Short non-secret description")
                                        .desired_width(f32::INFINITY),
                                );
                                report.record_control(
                                    ui,
                                    "modal:add:description",
                                    desc_resp.rect,
                                    true,
                                );
                                field_error_text(
                                    ui,
                                    palette,
                                    form.field_errors.description.as_deref(),
                                );

                                ui.add_space(SPACE_XS);
                                field_label(ui, palette, "Expects");
                                let expects_resp = ui.add(
                                    egui::TextEdit::singleline(&mut form.expects)
                                        .hint_text("Expected secret format")
                                        .desired_width(f32::INFINITY),
                                );
                                report.record_control(
                                    ui,
                                    "modal:add:expects",
                                    expects_resp.rect,
                                    true,
                                );
                                field_error_text(ui, palette, form.field_errors.expects.as_deref());

                                ui.add_space(SPACE_XS);
                                field_label(ui, palette, "Receiver Target");
                                let target_resp = ui.add(
                                    egui::TextEdit::singleline(&mut form.receiver_target)
                                        .hint_text("Display target label")
                                        .desired_width(f32::INFINITY),
                                );
                                report.record_control(
                                    ui,
                                    "modal:add:receiver_target",
                                    target_resp.rect,
                                    true,
                                );
                                field_error_text(
                                    ui,
                                    palette,
                                    form.field_errors.receiver_target.as_deref(),
                                );
                            });

                        ui.add_space(SPACE_SM);
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            let next_resp = primary_button(ui, palette, "Continue to PIN ->");
                            report.record_control(
                                ui,
                                "modal:add:Continue to PIN ->",
                                next_resp.rect,
                                false,
                            );
                            if next_resp.clicked() {
                                next = true;
                            }
                            let cancel_resp = ui.button("Cancel");
                            report.record_control(ui, "modal:add:Cancel", cancel_resp.rect, false);
                            if cancel_resp.clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape))
                            {
                                close = true;
                            }
                        });
                    }
                    state.receiver_probe_cache = probe_cache;
                });

            if let Some(resp) = win_resp {
                report.record_modal("modal:AddEntry:Step1", resp.response.rect);
            }

            if next {
                let res = state.advance_add_entry();
                clear_egui_sensitive_memory(ctx);
                if res.is_ok() {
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
            let title = if is_empty_vault {
                "Add Secret — Step 2 of 2: Set Vault PIN"
            } else {
                "Add Secret — Step 2 of 2: Protect with Vault PIN"
            };

            let win_resp = egui::Window::new(title)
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
                    if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
                        let mut enter_pressed = false;
                        let scroll_w = (ui.available_width() - 14.0).max(160.0);
                        egui::ScrollArea::vertical()
                            .id_salt("add_entry_step2_scroll")
                            .max_height(scroll_max_h)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.set_max_width(ui.available_width().min(scroll_w));
                                if is_empty_vault {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(format!(
                                                "Set a Vault PIN (at least {MIN_NEW_PIN_CHARS} characters). All entries in this vault share this PIN."
                                            ))
                                            .size(BODY_SIZE)
                                            .color(palette.text_primary),
                                        )
                                        .wrap(),
                                    );
                                } else {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(format!(
                                                "Enter your Vault PIN to encrypt and save '{}'.",
                                                form.name.trim()
                                            ))
                                            .size(BODY_SIZE)
                                            .color(palette.text_primary),
                                        )
                                        .wrap(),
                                    );
                                }

                                ui.add_space(SPACE_SM);
                                ui.horizontal_wrapped(|ui| {
                                    field_label(ui, palette, "Vault PIN *");
                                    if is_empty_vault {
                                        let chars = form.pin.chars().count();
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
                                    }
                                });
                                let pin_resp = render_pin_row(
                                    ui,
                                    egui::Id::new("add_pin_input"),
                                    &mut form.pin,
                                    "Vault PIN",
                                    take_focus,
                                    &mut form.pin_revealed,
                                    report,
                                    "modal:add:pin",
                                    true,
                                );
                                field_error_text(ui, palette, form.field_errors.pin.as_deref());

                                if is_empty_vault {
                                    ui.add_space(SPACE_SM);
                                    field_label(ui, palette, "Confirm PIN *");
                                    let confirm_resp = show_sensitive_singleline(
                                        ui,
                                        egui::Id::new("add_confirm_pin_input"),
                                        &mut form.confirm_pin,
                                        "Repeat Vault PIN",
                                        false,
                                        !form.pin_revealed,
                                        None,
                                    );
                                    report.record_control(
                                        ui,
                                        "modal:add:confirm_pin",
                                        confirm_resp.rect,
                                        true,
                                    );
                                    field_error_text(
                                        ui,
                                        palette,
                                        form.field_errors.confirm_pin.as_deref(),
                                    );
                                    if confirm_resp.lost_focus()
                                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                    {
                                        enter_pressed = true;
                                    }
                                } else if pin_resp.lost_focus()
                                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                {
                                    enter_pressed = true;
                                }
                                if let Some(ref err) = form.error {
                                    ui.add_space(SPACE_XS);
                                    error_alert(ui, palette, err);
                                }
                            });

                        let busy = state.is_dialog_busy();
                        if busy {
                            ui.add_space(SPACE_XS);
                            indeterminate_bar(ui, palette, true);
                            if let Some(msg) = state.dialog_busy_message() {
                                ui.label(
                                    egui::RichText::new(msg)
                                        .size(CAPTION_SIZE)
                                        .color(palette.text_muted),
                                );
                            }
                        }

                        ui.add_space(SPACE_SM);
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            let save_resp = ui.add_enabled_ui(!busy, |ui| {
                                primary_button(
                                    ui,
                                    palette,
                                    if busy { "Encrypting..." } else { "Save Entry" },
                                )
                            }).inner;
                            report.record_control(
                                ui,
                                "modal:add:Save Entry",
                                save_resp.rect,
                                false,
                            );
                            if !busy && (save_resp.clicked() || enter_pressed) {
                                submit = true;
                            }
                            let back_resp = ui.add_enabled(!busy, egui::Button::new("<- Back"));
                            report.record_control(ui, "modal:add:<- Back", back_resp.rect, false);
                            if !busy && back_resp.clicked() {
                                back = true;
                            }
                            let cancel_resp = ui.add_enabled(!busy, egui::Button::new("Cancel"));
                            report.record_control(ui, "modal:add:Cancel2", cancel_resp.rect, false);
                            if !busy
                                && (cancel_resp.clicked()
                                    || ui.input(|i| i.key_pressed(egui::Key::Escape)))
                            {
                                close = true;
                            }
                        });
                    }
                });

            if let Some(resp) = win_resp {
                report.record_modal("modal:AddEntry:Step2", resp.response.rect);
            }

            if submit {
                clear_egui_sensitive_memory(ctx);
                if state.has_async_outer() {
                    if !state.start_add_entry_async(Some(ctx.clone())) {
                        *dialog_focus_armed = true;
                    }
                } else if state.submit_add_entry(outer).is_err() {
                    *dialog_focus_armed = true;
                }
            } else if back {
                state.back_add_entry();
                clear_egui_sensitive_memory(ctx);
                *dialog_focus_armed = true;
            } else if close {
                state.close_dialog();
                clear_egui_sensitive_memory(ctx);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_update_entry_dialog(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    palette: &ThemePalette,
    outer: &dyn OuterLayer,
    step: DialogStep,
    take_focus: bool,
    dialog_focus_armed: &mut bool,
    receiver_preset: &mut ReceiverPreset,
    report: &mut FrameLayoutReport,
) {
    let (max_w, max_h, scroll_max_h, screen, top_pos) = modal_bounds(ctx);

    match step {
        DialogStep::Form => {
            let mut next = false;
            let mut close = false;
            let win_resp = egui::Window::new("Edit Entry — Step 1 of 2: Update Fields")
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
                    let mut probe_cache = std::mem::take(&mut state.receiver_probe_cache);
                    if let ActiveDialog::UpdateEntry(ref mut form) = state.active_dialog {
                        let summary_error = form.error.clone();
                        let scroll_w = (ui.available_width() - 14.0).max(160.0);
                        egui::ScrollArea::vertical()
                            .id_salt("update_entry_step1_scroll")
                            .max_height(scroll_max_h)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.set_max_width(ui.available_width().min(scroll_w));
                                if let Some(ref err) = summary_error {
                                    error_alert(ui, palette, err);
                                    ui.add_space(SPACE_XS);
                                }
                                ui.label(
                                    egui::RichText::new(format!("Entry: {}", form.entry_name))
                                        .size(SECTION_HEADING_SIZE)
                                        .strong()
                                        .color(palette.text_primary),
                                );
                                ui.add_space(SPACE_SM);

                                let sec_cb = ui.checkbox(&mut form.replace_secret, "Rotate Secret Value");
                                report.record_control(
                                    ui,
                                    "modal:update:replace_secret",
                                    sec_cb.rect,
                                    true,
                                );
                                if form.replace_secret {
                                    ui.horizontal_wrapped(|ui| {
                                        field_label(ui, palette, "New Secret Value *");
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "{} / {} bytes",
                                                form.secret.len(),
                                                MAX_SECRET_BYTES
                                            ))
                                            .size(CAPTION_SIZE)
                                            .color(palette.text_muted),
                                        );
                                    });
                                    let _ = render_pin_row(
                                        ui,
                                        egui::Id::new("upd_secret_input"),
                                        &mut form.secret,
                                        "New secret value",
                                        false,
                                        &mut form.secret_revealed,
                                        report,
                                        "modal:update:secret",
                                        true,
                                    );
                                    field_error_text(
                                        ui,
                                        palette,
                                        form.field_errors.secret.as_deref(),
                                    );
                                }

                                ui.add_space(SPACE_XS);
                                let rec_cb = ui.checkbox(
                                    &mut form.replace_receiver,
                                    "Change Receiver Command",
                                );
                                report.record_control(
                                    ui,
                                    "modal:update:replace_receiver",
                                    rec_cb.rect,
                                    true,
                                );
                                if form.replace_receiver {
                                    render_receiver_section_ui(
                                        ui, palette, &mut form.receivers, &mut form.receiver,
                                        &form.receiver_target, &mut form.receiver_mode, receiver_preset,
                                        &mut probe_cache, form.field_errors.receiver.as_deref(),
                                        "modal:update", report,
                                    );
                                }

                                ui.add_space(SPACE_XS);
                                let note_cb = ui.checkbox(&mut form.replace_note, "Replace Note");
                                report.record_control(
                                    ui,
                                    "modal:update:replace_note",
                                    note_cb.rect,
                                    true,
                                );
                                if form.replace_note {
                                    let note_resp = show_sensitive_singleline(
                                        ui,
                                        egui::Id::new("upd_note_input"),
                                        &mut form.note,
                                        "New single-line note (empty clears)",
                                        false,
                                        false,
                                        None,
                                    );
                                    report.record_control(
                                        ui,
                                        "modal:update:note",
                                        note_resp.rect,
                                        true,
                                    );
                                    field_error_text(
                                        ui,
                                        palette,
                                        form.field_errors.note.as_deref(),
                                    );
                                }

                                ui.add_space(SPACE_SM);
                                ui.label(
                                    egui::RichText::new("Metadata")
                                        .size(SECTION_HEADING_SIZE)
                                        .strong()
                                        .color(palette.text_primary),
                                );
                                ui.add_space(SPACE_XS);

                                field_label(ui, palette, "Kind");
                                render_kind_chips(ui, palette, &mut form.kind);
                                let kind_resp = ui.add(
                                    egui::TextEdit::singleline(&mut form.kind)
                                        .desired_width(f32::INFINITY),
                                );
                                report.record_control(ui, "modal:update:kind", kind_resp.rect, true);
                                if take_focus {
                                    kind_resp.request_focus();
                                }
                                field_error_text(ui, palette, form.field_errors.kind.as_deref());

                                ui.add_space(SPACE_XS);
                                field_label(ui, palette, "Tags (comma-separated)");
                                let tags_resp = ui.add(
                                    egui::TextEdit::singleline(&mut form.tags_csv)
                                        .desired_width(f32::INFINITY),
                                );
                                report.record_control(ui, "modal:update:tags", tags_resp.rect, true);
                                field_error_text(ui, palette, form.field_errors.tags.as_deref());

                                ui.add_space(SPACE_XS);
                                ui.horizontal_wrapped(|ui| {
                                    field_label(ui, palette, "Description");
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "{} / {} bytes",
                                            form.description.len(),
                                            MAX_DESCRIPTION_BYTES
                                        ))
                                        .size(CAPTION_SIZE)
                                        .color(palette.text_muted),
                                    );
                                });
                                let desc_resp = ui.add(
                                    egui::TextEdit::singleline(&mut form.description)
                                        .desired_width(f32::INFINITY),
                                );
                                report.record_control(
                                    ui,
                                    "modal:update:description",
                                    desc_resp.rect,
                                    true,
                                );
                                field_error_text(
                                    ui,
                                    palette,
                                    form.field_errors.description.as_deref(),
                                );

                                ui.add_space(SPACE_XS);
                                field_label(ui, palette, "Expects");
                                let exp_resp = ui.add(
                                    egui::TextEdit::singleline(&mut form.expects)
                                        .desired_width(f32::INFINITY),
                                );
                                report.record_control(
                                    ui,
                                    "modal:update:expects",
                                    exp_resp.rect,
                                    true,
                                );
                                field_error_text(ui, palette, form.field_errors.expects.as_deref());

                                ui.add_space(SPACE_XS);
                                field_label(ui, palette, "Receiver Target");
                                let tgt_resp = ui.add(
                                    egui::TextEdit::singleline(&mut form.receiver_target)
                                        .desired_width(f32::INFINITY),
                                );
                                report.record_control(
                                    ui,
                                    "modal:update:receiver_target",
                                    tgt_resp.rect,
                                    true,
                                );
                                field_error_text(
                                    ui,
                                    palette,
                                    form.field_errors.receiver_target.as_deref(),
                                );
                            });

                        ui.add_space(SPACE_SM);
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            let next_resp = primary_button(ui, palette, "Continue to PIN ->");
                            report.record_control(
                                ui,
                                "modal:update:Continue to PIN ->",
                                next_resp.rect,
                                false,
                            );
                            if next_resp.clicked() {
                                next = true;
                            }
                            let cancel_resp = ui.button("Cancel");
                            report.record_control(
                                ui,
                                "modal:update:Cancel",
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
                    state.receiver_probe_cache = probe_cache;
                });

            if let Some(resp) = win_resp {
                report.record_modal("modal:UpdateEntry:Step1", resp.response.rect);
            }

            if next {
                let res = state.advance_update_entry();
                clear_egui_sensitive_memory(ctx);
                if res.is_ok() {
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
            let win_resp = egui::Window::new("Edit Entry — Step 2 of 2: Vault PIN")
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
                    if let ActiveDialog::UpdateEntry(ref mut form) = state.active_dialog {
                        let mut enter_pressed = false;
                        let scroll_w = (ui.available_width() - 14.0).max(160.0);
                        egui::ScrollArea::vertical()
                            .id_salt("update_entry_step2_scroll")
                            .max_height(scroll_max_h)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.set_max_width(ui.available_width().min(scroll_w));
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(format!(
                                            "Enter the Vault PIN to update '{}'.",
                                            form.entry_name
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
                                    egui::Id::new("upd_pin_input"),
                                    &mut form.pin,
                                    "Vault PIN",
                                    take_focus,
                                    &mut form.pin_revealed,
                                    report,
                                    "modal:update:pin",
                                    true,
                                );
                                field_error_text(ui, palette, form.field_errors.pin.as_deref());
                                if pin_resp.lost_focus()
                                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                {
                                    enter_pressed = true;
                                }
                                if let Some(ref err) = form.error {
                                    ui.add_space(SPACE_XS);
                                    error_alert(ui, palette, err);
                                }
                            });

                        let busy = state.is_dialog_busy();
                        if busy {
                            ui.add_space(SPACE_XS);
                            indeterminate_bar(ui, palette, true);
                            if let Some(msg) = state.dialog_busy_message() {
                                ui.label(
                                    egui::RichText::new(msg)
                                        .size(CAPTION_SIZE)
                                        .color(palette.text_muted),
                                );
                            }
                        }

                        ui.add_space(SPACE_SM);
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            let upd_resp = ui.add_enabled_ui(!busy, |ui| {
                                primary_button(
                                    ui,
                                    palette,
                                    if busy { "Updating..." } else { "Update Entry" },
                                )
                            }).inner;
                            report.record_control(
                                ui,
                                "modal:update:Update Entry",
                                upd_resp.rect,
                                false,
                            );
                            if !busy && (upd_resp.clicked() || enter_pressed) {
                                submit = true;
                            }
                            let back_resp = ui.add_enabled(!busy, egui::Button::new("<- Back"));
                            report.record_control(
                                ui,
                                "modal:update:<- Back",
                                back_resp.rect,
                                false,
                            );
                            if !busy && back_resp.clicked() {
                                back = true;
                            }
                            let cancel_resp = ui.add_enabled(!busy, egui::Button::new("Cancel"));
                            report.record_control(
                                ui,
                                "modal:update:Cancel2",
                                cancel_resp.rect,
                                false,
                            );
                            if !busy
                                && (cancel_resp.clicked()
                                    || ui.input(|i| i.key_pressed(egui::Key::Escape)))
                            {
                                close = true;
                            }
                        });
                    }
                });

            if let Some(resp) = win_resp {
                report.record_modal("modal:UpdateEntry:Step2", resp.response.rect);
            }

            if submit {
                clear_egui_sensitive_memory(ctx);
                if state.has_async_outer() {
                    if !state.start_update_entry_async(Some(ctx.clone())) {
                        *dialog_focus_armed = true;
                    }
                } else if state.submit_update_entry(outer).is_err() {
                    *dialog_focus_armed = true;
                }
            } else if back {
                state.back_update_entry();
                clear_egui_sensitive_memory(ctx);
                *dialog_focus_armed = true;
            } else if close {
                state.close_dialog();
                clear_egui_sensitive_memory(ctx);
            }
        }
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
    receiver_preset: &mut ReceiverPreset,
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
        ActiveDialog::AddEntry(ref form) => render_add_entry_dialog(
            ctx,
            state,
            palette,
            outer,
            form.step,
            take_focus,
            dialog_focus_armed,
            receiver_preset,
            report,
        ),
        ActiveDialog::UpdateEntry(ref form) => render_update_entry_dialog(
            ctx,
            state,
            palette,
            outer,
            form.step,
            take_focus,
            dialog_focus_armed,
            receiver_preset,
            report,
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
