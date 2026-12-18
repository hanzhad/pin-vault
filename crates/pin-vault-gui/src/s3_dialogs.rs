use eframe::egui::{self, Color32, CornerRadius, Margin, Shadow, Stroke};
use pin_vault_core::OuterLayer;

use crate::app::FrameLayoutReport;
use crate::state::{
    ActiveDialog, DialogStep, ReceiverDraft, ReceiverProbeCache, ReceiverProbeResult, VaultUiState,
    MIN_NEW_PIN_CHARS,
};
use crate::theme::{ThemePalette, BODY_MEDIUM_SIZE as BM, BODY_SMALL_SIZE as BS, LABEL_LARGE_SIZE as LL, RADIUS_LARGE as RL, RADIUS_PILL as RP, RADIUS_SMALL as RS, SPACE_1 as S1, SPACE_2 as S2, SPACE_3 as S3, TITLE_MEDIUM_SIZE as TM};
use crate::widgets::{clear_egui_sensitive_memory as clear_mem, error_alert, field_error_text as ferr, filled_button, filter_chip, indeterminate_bar, show_sensitive_singleline as sens_input, status_badge, tactile_pin_field, tonal_button, StatusTone};

const QUICK_KINDS: &[&str] = &["token", "api-key", "ssh-key", "password"];
const WSL_PRESET: &str = "wsl.exe -d Ubuntu-24.04 -- /usr/local/bin/receiver --stdin";

pub(crate) fn text_btn(ui: &mut egui::Ui, p: &ThemePalette, label: &str, enabled: bool) -> egui::Response {
    let fg = if enabled { p.on_surface_variant } else { p.on_surface_muted };
    let btn = egui::Button::new(egui::RichText::new(label).size(LL).color(fg))
        .fill(Color32::TRANSPARENT)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(RP))
        .min_size(egui::vec2(0.0, 36.0));
    ui.add_enabled(enabled, btn)
}

pub(crate) fn m3_modal_sheet(
    ctx: &egui::Context, p: &ThemePalette, id: &str, max_width: f32, busy: bool,
    report: &mut FrameLayoutReport, body: impl FnOnce(&mut egui::Ui, f32, &mut FrameLayoutReport),
) -> bool {
    let screen = ctx.screen_rect();
    egui::Area::new(egui::Id::new(format!("{id}_scrim")))
        .order(egui::Order::Middle)
        .fixed_pos(screen.min)
        .interactable(true)
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
            ui.painter().rect_filled(rect, 0.0, p.scrim);
        });
    let inner_w = ((screen.width() - 32.0).clamp(260.0, max_width) - 32.0).max(200.0);
    let scroll_h = (screen.height() - 190.0).clamp(80.0, 320.0);
    let fill = if p.is_dark { p.surface_container_high } else { p.surface_container_lowest };
    let stroke = if p.is_dark { Stroke::new(1.0_f32, p.outline_variant) } else { Stroke::NONE };
    let shadow = if p.is_dark {
        Shadow::NONE
    } else {
        Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(30) }
    };
    let area = egui::Area::new(egui::Id::new(id))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .constrain_to(screen)
        .show(ctx, |ui| {
            egui::Frame::NONE
                .fill(fill).stroke(stroke).shadow(shadow)
                .corner_radius(CornerRadius::same(RL))
                .inner_margin(Margin::symmetric(16, 12))
                .show(ui, |ui| {
                    ui.set_width(inner_w);
                    ui.set_max_width(inner_w);
                    ui.spacing_mut().item_spacing.y = S2;
                    body(ui, scroll_h, report);
                });
        });
    report.record_modal(id, area.response.rect);
    !busy && ctx.input(|i| i.key_pressed(egui::Key::Escape))
}

fn lbl(ui: &mut egui::Ui, p: &ThemePalette, text: &str) {
    ui.label(egui::RichText::new(text).size(BS).strong().color(p.on_surface_variant));
}

#[allow(clippy::too_many_arguments)]
fn text_field(
    ui: &mut egui::Ui, p: &ThemePalette, label: &str, val: &mut String, hint: &str,
    ctrl: &str, focus: bool, err: Option<&str>, report: &mut FrameLayoutReport,
) {
    lbl(ui, p, label);
    let r = ui.add(egui::TextEdit::singleline(val).hint_text(hint).desired_width(f32::INFINITY));
    if focus { r.request_focus(); }
    report.record_control(ui, ctrl, r.rect, true);
    ferr(ui, p, err);
}

fn note_row(ui: &mut egui::Ui, p: &ThemePalette, id: &str, note: &mut String, hint: &str, ctrl: &str, err: Option<&str>, report: &mut FrameLayoutReport) {
    let r = sens_input(ui, egui::Id::new(id), note, hint, false, false, Some(ui.available_width().max(80.0)));
    report.record_control(ui, ctrl, r.rect, true);
    ferr(ui, p, err);
}

#[allow(clippy::too_many_arguments)]
fn secret_row(
    ui: &mut egui::Ui, p: &ThemePalette, id: egui::Id, secret: &mut String,
    revealed: &mut bool, hint: &str, prefix: &str, err: Option<&str>, report: &mut FrameLayoutReport,
) {
    ui.horizontal(|ui| {
        let w = (ui.available_width() - 64.0).max(80.0);
        let r = sens_input(ui, id, secret, hint, false, !*revealed, Some(w));
        report.record_control(ui, &format!("modal:{prefix}:secret"), r.rect, true);
        let t = text_btn(ui, p, if *revealed { "Hide" } else { "Show" }, true);
        report.record_control(ui, &format!("modal:{prefix}:secret_toggle"), t.rect, true);
        if t.clicked() { *revealed = !*revealed; }
    });
    ferr(ui, p, err);
}

fn kind_row(ui: &mut egui::Ui, p: &ThemePalette, kind: &mut String, prefix: &str, err: Option<&str>, report: &mut FrameLayoutReport) {
    lbl(ui, p, "Kind");
    ui.horizontal_wrapped(|ui| {
        for cand in QUICK_KINDS {
            let chip = filter_chip(ui, p, cand, kind.trim() == *cand);
            report.record_control(ui, &format!("modal:{prefix}:kind_{cand}"), chip.rect, true);
            if chip.clicked() { *kind = (*cand).to_string(); }
        }
    });
    let r = ui.add(egui::TextEdit::singleline(kind).hint_text("token, api-key").desired_width(f32::INFINITY));
    report.record_control(ui, &format!("modal:{prefix}:kind"), r.rect, true);
    ferr(ui, p, err);
}

fn probe_badge(ui: &mut egui::Ui, p: &ThemePalette, cmd: &str, cache: &mut ReceiverProbeCache) {
    let trimmed = cmd.trim();
    if trimmed.is_empty() { return; }
    if let Ok(argv) = pin_vault_core::delivery::tokenize_receiver(trimmed) {
        if let Some(exe) = argv.first() {
            let (txt, tone) = match cache.probe(exe) {
                ReceiverProbeResult::Found(_) => ("Found on PATH", StatusTone::Success),
                ReceiverProbeResult::Error(_) => ("Not on PATH", StatusTone::Warning),
            };
            status_badge(ui, p, txt, tone);
        }
    }
}

fn toggle_section(ui: &mut egui::Ui, p: &ThemePalette, open: &mut bool, title: &str, id: &str, report: &mut FrameLayoutReport) {
    let arrow = if *open { "▾" } else { "▸" };
    let r = ui.add(
        egui::Button::new(egui::RichText::new(format!("{arrow} {title}")).size(BM).strong().color(p.primary))
            .fill(Color32::TRANSPARENT).stroke(Stroke::NONE),
    );
    report.record_control(ui, id, r.rect, true);
    if r.clicked() { *open = !*open; }
}

fn m3_card_frame(fill: Color32, r: u8, m: Margin) -> egui::Frame {
    egui::Frame::NONE.fill(fill).corner_radius(CornerRadius::same(r)).inner_margin(m)
}

#[allow(clippy::too_many_arguments)]
fn receivers_editor(
    ui: &mut egui::Ui, p: &ThemePalette, receivers: &mut Vec<ReceiverDraft>, legacy_cmd: &mut String,
    legacy_target: &str, probe: &mut ReceiverProbeCache, error: Option<&str>, prefix: &str, report: &mut FrameLayoutReport,
) -> bool {
    let mut mutated = false;
    let fill = if p.is_dark { p.surface_container } else { p.surface_container_low };
    if receivers.is_empty() && !legacy_cmd.trim().is_empty() {
        m3_card_frame(fill, RS, Margin::same(8)).show(ui, |ui| {
            let cmd = ui.add(egui::TextEdit::singleline(legacy_cmd).hint_text("Command").code_editor().desired_width(f32::INFINITY));
            report.record_control(ui, &format!("modal:{prefix}:recv_legacy"), cmd.rect, true);
            mutated |= cmd.changed();
            probe_badge(ui, p, legacy_cmd, probe);
        });
    }
    let mut remove_idx = None;
    let multi = receivers.len() > 1;
    for (idx, d) in receivers.iter_mut().enumerate() {
        ui.push_id((prefix, "r", idx), |ui| {
            m3_card_frame(fill, RS, Margin::same(6)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let half = ((ui.available_width() - 44.0) * 0.5).max(70.0);
                    let t = ui.add(egui::TextEdit::singleline(&mut d.target).hint_text(if multi { "Target*" } else { "Target" }).desired_width(half));
                    report.record_control(ui, &format!("modal:{prefix}:recv_target_{idx}"), t.rect, true);
                    let tg = ui.add(egui::TextEdit::singleline(&mut d.tags_csv).hint_text("Tags").desired_width(half));
                    report.record_control(ui, &format!("modal:{prefix}:recv_tags_{idx}"), tg.rect, true);
                    let rm = text_btn(ui, p, "×", true);
                    report.record_control(ui, &format!("modal:{prefix}:recv_rm_{idx}"), rm.rect, true);
                    mutated |= t.changed() || tg.changed() || rm.clicked();
                    if rm.clicked() { remove_idx = Some(idx); }
                });
                let cmd = ui.add(egui::TextEdit::singleline(&mut d.command).hint_text("Command").code_editor().desired_width(f32::INFINITY));
                report.record_control(ui, &format!("modal:{prefix}:recv_cmd_{idx}"), cmd.rect, true);
                mutated |= cmd.changed();
                probe_badge(ui, p, &d.command, probe);
            });
        });
    }
    if let Some(idx) = remove_idx { receivers.remove(idx); }
    ui.horizontal_wrapped(|ui| {
        let add = tonal_button(ui, p, "+ Add receiver", true);
        report.record_control(ui, &format!("modal:{prefix}:recv_add"), add.rect, true);
        if add.clicked() {
            if receivers.is_empty() && !legacy_cmd.trim().is_empty() {
                receivers.push(ReceiverDraft { target: legacy_target.trim().into(), command: legacy_cmd.trim().into(), tags_csv: String::new() });
                legacy_cmd.clear();
            }
            receivers.push(ReceiverDraft::default());
            mutated = true;
        }
        let wsl = text_btn(ui, p, "+ WSL preset", true);
        report.record_control(ui, &format!("modal:{prefix}:recv_wsl"), wsl.rect, true);
        if wsl.clicked() {
            receivers.push(ReceiverDraft { target: format!("wsl-{}", receivers.len() + 1), command: WSL_PRESET.into(), tags_csv: "wsl".into() });
            mutated = true;
        }
    });
    ferr(ui, p, error);
    mutated
}

#[allow(clippy::too_many_arguments)]
fn footer_pair(
    ui: &mut egui::Ui, p: &ThemePalette, primary_id: &str, primary: &str,
    secondary_id: &str, secondary: &str, enabled: bool, report: &mut FrameLayoutReport,
) -> (bool, bool) {
    let (mut ok, mut cancel) = (false, false);
    ui.add_space(S2);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let a = filled_button(ui, p, primary, enabled);
        report.record_control(ui, primary_id, a.rect, false);
        let b = text_btn(ui, p, secondary, enabled);
        report.record_control(ui, secondary_id, b.rect, false);
        ok = a.clicked();
        cancel = b.clicked();
    });
    (ok, cancel)
}

#[allow(clippy::too_many_arguments)]
fn render_pin_step(
    ctx: &egui::Context, p: &ThemePalette, id: &str, title: &str, subtitle: &str,
    pin_id: &str, pin_ctrl: &str, pin: &mut String, confirm: Option<&mut String>,
    revealed: &mut bool, pin_err: bool, confirm_err: bool, form_err: Option<&str>,
    primary_id: &str, primary_lbl: &str, back_id: &str,
    busy: bool, busy_msg: Option<&str>, take_focus: bool, report: &mut FrameLayoutReport,
) -> (bool, bool) {
    let (mut save, mut back) = (false, false);
    let esc = m3_modal_sheet(ctx, p, id, 420.0, busy, report, |ui, _, report| {
        ui.label(egui::RichText::new(title).size(TM).strong().color(p.on_surface));
        ui.label(egui::RichText::new(subtitle).size(BS).color(p.on_surface_variant));
        ui.add_enabled_ui(!busy, |ui| {
            let pr = tactile_pin_field(ui, p, egui::Id::new(pin_id), pin, revealed, "Vault PIN", take_focus, pin_err);
            report.record_control(ui, pin_ctrl, pr.rect, false);
            if let Some(conf) = confirm {
                let tone = if pin.chars().count() >= MIN_NEW_PIN_CHARS { StatusTone::Success } else { StatusTone::Neutral };
                status_badge(ui, p, &format!("Minimum {MIN_NEW_PIN_CHARS} characters"), tone);
                let cr = tactile_pin_field(ui, p, egui::Id::new(format!("{pin_id}_c")), conf, revealed, "Confirm PIN", false, confirm_err);
                report.record_control(ui, &format!("{pin_ctrl}_confirm"), cr.rect, false);
                if cr.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) { save = true; }
            } else if pr.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                save = true;
            }
        });
        if busy {
            indeterminate_bar(ui, p, true);
            ui.label(egui::RichText::new(busy_msg.unwrap_or("Working...")).size(BS).color(p.on_surface_muted));
        }
        if let Some(err) = form_err { error_alert(ui, p, err); }
        ui.add_space(S3);
        let (s, b) = footer_pair(ui, p, primary_id, primary_lbl, back_id, "Back", !busy, report);
        save |= s;
        back |= b;
    });
    (save && !busy, (back || esc) && !busy)
}

fn handle_pin_result(
    ctx: &egui::Context, state: &mut VaultUiState, outer: &dyn OuterLayer,
    is_add: bool, save: bool, back: bool, focus: &mut bool,
) {
    if save {
        clear_mem(ctx);
        if state.has_async_outer() {
            if is_add { let _ = state.start_add_entry_async(Some(ctx.clone())); } else { let _ = state.start_update_entry_async(Some(ctx.clone())); }
        } else if is_add { let _ = state.submit_add_entry(outer); } else { let _ = state.submit_update_entry(outer); }
        *focus = true;
    } else if back {
        if is_add { state.back_add_entry(); } else { state.back_update_entry(); }
        clear_mem(ctx);
        *focus = true;
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_add_entry_dialog(
    ctx: &egui::Context, state: &mut VaultUiState, p: &ThemePalette, outer: &dyn OuterLayer,
    step: DialogStep, take_focus: bool, dialog_focus_armed: &mut bool, report: &mut FrameLayoutReport,
) {
    let (busy, busy_msg, is_empty) = (state.is_dialog_busy(), state.dialog_busy_message().map(str::to_string), state.entries.is_empty());
    match step {
        DialogStep::Form => {
            let (mut cont, mut close) = (false, false);
            let esc = m3_modal_sheet(ctx, p, "modal_add_step1", 520.0, false, report, |ui, scroll_h, report| {
                ui.label(egui::RichText::new("Add secret").size(TM).strong().color(p.on_surface));
                egui::ScrollArea::vertical().id_salt("s3_add_scroll").max_height(scroll_h).auto_shrink([false, true]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = S1;
                    let probe = &mut state.receiver_probe_cache;
                    if let ActiveDialog::AddEntry(ref mut f) = state.active_dialog {
                        if f.field_errors.receiver.is_some() || f.field_errors.expects.is_some() || !f.receivers.is_empty() { f.delivery_section_open = true; }
                        if f.field_errors.kind.is_some() || f.field_errors.tags.is_some() || f.field_errors.note.is_some() { f.org_section_open = true; }
                        text_field(ui, p, "Entry name", &mut f.name, "e.g. github-pat", "modal:add:name", take_focus, f.field_errors.name.as_deref(), report);
                        lbl(ui, p, "Secret value");
                        secret_row(ui, p, egui::Id::new("s3_add_secret"), &mut f.secret, &mut f.secret_revealed, "Paste or type secret", "add", f.field_errors.secret.as_deref(), report);
                        text_field(ui, p, "Description (optional)", &mut f.description, "Short summary", "modal:add:description", false, f.field_errors.description.as_deref(), report);
                        ui.add_space(S1);
                        toggle_section(ui, p, &mut f.delivery_section_open, "Delivery (receivers)", "modal:add:toggle_delivery", report);
                        if f.delivery_section_open {
                            let _ = receivers_editor(ui, p, &mut f.receivers, &mut f.receiver, &f.receiver_target, probe, f.field_errors.receiver.as_deref(), "add", report);
                            text_field(ui, p, "Expects (optional)", &mut f.expects, "e.g. GitHub PAT", "modal:add:expects", false, f.field_errors.expects.as_deref(), report);
                        }
                        toggle_section(ui, p, &mut f.org_section_open, "Organization & note", "modal:add:toggle_org", report);
                        if f.org_section_open {
                            kind_row(ui, p, &mut f.kind, "add", f.field_errors.kind.as_deref(), report);
                            text_field(ui, p, "Tags (comma-separated)", &mut f.tags_csv, "ci, prod", "modal:add:tags", false, f.field_errors.tags.as_deref(), report);
                            lbl(ui, p, "Encrypted note (optional)");
                            note_row(ui, p, "s3_add_note", &mut f.note, "Stored encrypted in .bin only", "modal:add:note", f.field_errors.note.as_deref(), report);
                        }
                        if let Some(ref err) = f.error { error_alert(ui, p, err); }
                    }
                });
                (cont, close) = footer_pair(ui, p, "modal:add:Continue", "Continue", "modal:add:Cancel", "Cancel", true, report);
            });
            if cont {
                if state.advance_add_entry().is_ok() { clear_mem(ctx); *dialog_focus_armed = true; }
            } else if close || esc { state.close_dialog(); clear_mem(ctx); }
        }
        DialogStep::Pin => {
            let (mut save, mut back) = (false, false);
            if let ActiveDialog::AddEntry(ref mut f) = state.active_dialog {
                let title = if is_empty { "Create vault PIN" } else { "Authorize with PIN" };
                let sub = format!("Encrypt and save \"{}\"", f.name.trim());
                let prim = if busy { "Encrypting..." } else { "Save entry" };
                let conf = if is_empty { Some(&mut *f.confirm_pin) } else { None };
                (save, back) = render_pin_step(
                    ctx, p, "modal_add_step2", title, &sub, "s3_add_pin", "modal:add:pin",
                    &mut f.pin, conf, &mut f.pin_revealed, f.field_errors.pin.is_some(),
                    f.field_errors.confirm_pin.is_some(), f.error.as_deref(),
                    "modal:add:Save Entry", prim, "modal:add:Back", busy, busy_msg.as_deref(), take_focus, report,
                );
            }
            handle_pin_result(ctx, state, outer, true, save, back, dialog_focus_armed);
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_update_entry_dialog(
    ctx: &egui::Context, state: &mut VaultUiState, p: &ThemePalette, outer: &dyn OuterLayer,
    step: DialogStep, take_focus: bool, dialog_focus_armed: &mut bool, report: &mut FrameLayoutReport,
) {
    let (busy, busy_msg) = (state.is_dialog_busy(), state.dialog_busy_message().map(str::to_string));
    match step {
        DialogStep::Form => {
            let (mut cont, mut close) = (false, false);
            let esc = m3_modal_sheet(ctx, p, "modal_update_step1", 520.0, false, report, |ui, scroll_h, report| {
                let title = match &state.active_dialog { ActiveDialog::UpdateEntry(f) => format!("Edit {}", f.entry_name), _ => "Edit entry".into() };
                ui.label(egui::RichText::new(title).size(TM).strong().color(p.on_surface));
                egui::ScrollArea::vertical().id_salt("s3_edit_scroll").max_height(scroll_h).auto_shrink([false, true]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = S1;
                    let probe = &mut state.receiver_probe_cache;
                    if let ActiveDialog::UpdateEntry(ref mut f) = state.active_dialog {
                        if f.replace_secret || f.replace_note || f.replace_receiver || f.field_errors.receiver.is_some() || f.field_errors.secret.is_some() || f.field_errors.note.is_some() {
                            f.delivery_section_open = true;
                        }
                        text_field(ui, p, "Description", &mut f.description, "Short summary", "modal:update:description", take_focus, f.field_errors.description.as_deref(), report);
                        kind_row(ui, p, &mut f.kind, "update", f.field_errors.kind.as_deref(), report);
                        text_field(ui, p, "Tags (comma-separated)", &mut f.tags_csv, "ci, prod", "modal:update:tags", false, f.field_errors.tags.as_deref(), report);
                        ui.add_space(S1);
                        toggle_section(ui, p, &mut f.delivery_section_open, "Delivery (receivers) & rotation", "modal:update:toggle_delivery", report);
                        if f.delivery_section_open {
                            if receivers_editor(ui, p, &mut f.receivers, &mut f.receiver, &f.receiver_target, probe, f.field_errors.receiver.as_deref(), "update", report) {
                                f.replace_receiver = true;
                            }
                            text_field(ui, p, "Expects (optional)", &mut f.expects, "e.g. GitHub PAT", "modal:update:expects", false, f.field_errors.expects.as_deref(), report);
                            let rs = ui.checkbox(&mut f.replace_secret, "Replace secret value");
                            report.record_control(ui, "modal:update:replace_secret", rs.rect, true);
                            if f.replace_secret {
                                secret_row(ui, p, egui::Id::new("s3_edit_secret"), &mut f.secret, &mut f.secret_revealed, "New secret value", "update", f.field_errors.secret.as_deref(), report);
                            }
                            let rn = ui.checkbox(&mut f.replace_note, "Replace encrypted note");
                            report.record_control(ui, "modal:update:replace_note", rn.rect, true);
                            if f.replace_note {
                                note_row(ui, p, "s3_edit_note", &mut f.note, "Leave blank to keep existing note", "modal:update:note", f.field_errors.note.as_deref(), report);
                            }
                        }
                        if let Some(ref err) = f.error { error_alert(ui, p, err); }
                    }
                });
                (cont, close) = footer_pair(ui, p, "modal:update:Continue", "Continue", "modal:update:Cancel", "Cancel", true, report);
            });
            if cont {
                if state.advance_update_entry().is_ok() { clear_mem(ctx); *dialog_focus_armed = true; }
            } else if close || esc { state.close_dialog(); clear_mem(ctx); }
        }
        DialogStep::Pin => {
            let (mut save, mut back) = (false, false);
            if let ActiveDialog::UpdateEntry(ref mut f) = state.active_dialog {
                let sub = format!("Update \"{}\"", f.entry_name);
                let prim = if busy { "Updating..." } else { "Save entry" };
                (save, back) = render_pin_step(
                    ctx, p, "modal_update_step2", "Authorize with PIN", &sub, "s3_edit_pin", "modal:update:pin",
                    &mut f.pin, None, &mut f.pin_revealed, f.field_errors.pin.is_some(),
                    false, f.error.as_deref(),
                    "modal:update:Update Entry", prim, "modal:update:Back", busy, busy_msg.as_deref(), take_focus, report,
                );
            }
            handle_pin_result(ctx, state, outer, false, save, back, dialog_focus_armed);
        }
    }
}
