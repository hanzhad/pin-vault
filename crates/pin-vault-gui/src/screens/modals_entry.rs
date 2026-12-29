//! Zone B: Option C Entry CRUD and Vault PIN floating sheets.

use eframe::egui::{self, Align, Id, Key, Layout, Margin, RichText, Vec2};
use pin_vault_core::OuterLayer;

use crate::kit::icons::Icon;
use crate::kit::primitives::{
    alert_banner, clear_sensitive_memory, danger_button, disclosure_card, field_error,
    filter_chip, floating_sheet, ghost_button, icon_button, indeterminate_bar,
    locked_secret_note_area, locked_secret_note_area_multiline, nested_item_card, primary_button,
    secondary_button,
    secondary_button_with_icon, segmented_control, sensitive_text_field, status_badge,
    surface_panel, tactile_pin_field, text_area, text_field, tonal_button,
    tonal_button_with_icon, AlertTone, BadgeTone, SecretNoteAreaProps, SecretNoteAreaState,
    TextAreaOptions,
};
use crate::kit::tokens::{
    font_body_md, font_body_sm, font_label_md, font_title_sm, Palette, EDITOR_SHEET_MAX_WIDTH,
    RADIUS_DEFAULT, SHEET_MAX_WIDTH, SPACE_COMPACT, SPACE_LG, SPACE_MD, SPACE_SM, SPACE_XS,
};
use crate::state::{
    tokenize_receiver_preview, ActiveDialog, AddEntryMode, DialogStep, NoteEditState,
    ReceiverDraft, ReceiverProbeCache, ReceiverProbeResult, SecretDraft, VaultUiState,
    MIN_NEW_PIN_CHARS,
};

const QUICK_KINDS: &[&str] = &["token", "api-key", "ssh-key", "password"];
const WSL_PRESET_TARGET: &str = "wsl";
const WSL_PRESET_COMMAND: &str = "wsl.exe -e sh -c 'cat'";
const WSL_PRESET_TAGS: &str = "wsl";

/// Render the active entry CRUD or Repin modal when one is open.
/// Returns `true` if this slice handled the active dialog.
pub fn render_entry_modals(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    p: &Palette,
    outer: &dyn OuterLayer,
    dialog_focus_armed: &mut bool,
) -> bool {
    match state.active_dialog {
        ActiveDialog::AddEntry(_) => {
            render_add_entry_modal(ctx, state, p, outer, dialog_focus_armed);
            true
        }
        ActiveDialog::UpdateEntry(_) => {
            render_update_entry_modal(ctx, state, p, outer, dialog_focus_armed);
            true
        }
        ActiveDialog::RemoveEntry { .. } => {
            render_remove_entry_modal(ctx, state, p, outer, dialog_focus_armed);
            true
        }
        ActiveDialog::Repin { .. } => {
            render_repin_modal(ctx, state, p, outer, dialog_focus_armed);
            true
        }
        ActiveDialog::None
        | ActiveDialog::Unlock { .. }
        | ActiveDialog::ViewSecretPrompt { .. } => false,
    }
}

fn field_label(ui: &mut egui::Ui, p: &Palette, text: &str) {
    ui.label(
        RichText::new(text)
            .font(font_label_md())
            .color(p.on_surface_variant),
    );
}

#[allow(clippy::too_many_arguments)]
fn render_description_and_tags(
    ui: &mut egui::Ui,
    p: &Palette,
    desc_id: Id,
    description: &mut String,
    desc_placeholder: &str,
    desc_err: Option<&str>,
    tags_id: Id,
    tags_csv: &mut String,
    tags_placeholder: &str,
    tags_err: Option<&str>,
    focus_description: Option<&mut bool>,
    spacing_after: f32,
) {
    let avail = ui.available_width();
    if avail >= 560.0 {
        let gap = SPACE_MD;
        let col_w = ((avail - gap) * 0.5).max(160.0);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.allocate_ui_with_layout(Vec2::new(col_w, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_min_width(col_w);
                ui.set_max_width(col_w);
                field_label(ui, p, "Description (optional)");
                let resp = text_field(ui, p, desc_id, description, desc_placeholder, false, desc_err.is_some());
                if let Some(armed) = focus_description {
                    if *armed {
                        resp.request_focus();
                        *armed = false;
                    }
                }
                field_error(ui, p, desc_err);
            });
            ui.allocate_ui_with_layout(Vec2::new(col_w, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_min_width(col_w);
                ui.set_max_width(col_w);
                field_label(ui, p, "Tags (optional)");
                let _ = text_field(ui, p, tags_id, tags_csv, tags_placeholder, false, tags_err.is_some());
                field_error(ui, p, tags_err);
            });
        });
        ui.add_space(spacing_after);
    } else {
        field_label(ui, p, "Description (optional)");
        let resp = text_field(ui, p, desc_id, description, desc_placeholder, false, desc_err.is_some());
        if let Some(armed) = focus_description {
            if *armed {
                resp.request_focus();
                *armed = false;
            }
        }
        field_error(ui, p, desc_err);
        ui.add_space(spacing_after);
        field_label(ui, p, "Tags (optional)");
        let _ = text_field(ui, p, tags_id, tags_csv, tags_placeholder, false, tags_err.is_some());
        field_error(ui, p, tags_err);
        ui.add_space(spacing_after);
    }
}

fn render_busy_progress(ui: &mut egui::Ui, p: &Palette, message: &str) {
    ui.add_space(SPACE_SM);
    indeterminate_bar(ui, p, true);
    ui.add_space(SPACE_XS);
    ui.label(
        RichText::new(message)
            .font(font_body_sm())
            .color(p.on_surface_variant),
    );
}

fn read_temp_bool(ctx: &egui::Context, id: Id, default: bool) -> bool {
    ctx.data(|d| d.get_temp::<bool>(id).unwrap_or(default))
}

fn store_temp_bool(ctx: &egui::Context, id: Id, value: bool) {
    ctx.data_mut(|d| d.insert_temp(id, value));
}

fn render_kind_selector(
    ui: &mut egui::Ui,
    p: &Palette,
    id_prefix: &str,
    kind: &mut String,
    err: Option<&str>,
) {
    field_label(ui, p, "Kind (optional)");
    let draw_chips = |ui: &mut egui::Ui, kind: &mut String| {
        for preset in QUICK_KINDS {
            let selected = kind.trim().eq_ignore_ascii_case(preset);
            if filter_chip(ui, p, preset, selected).clicked() {
                if selected { kind.clear(); } else { *kind = (*preset).to_owned(); }
            }
        }
    };
    let draw_input = |ui: &mut egui::Ui, kind: &mut String| {
        let _ = text_field(ui, p, Id::new((id_prefix, "kind_input")), kind, "Custom kind (e.g. token, api-key)", false, err.is_some());
    };
    if ui.available_width() >= 560.0 {
        ui.horizontal(|ui| { draw_chips(ui, kind); draw_input(ui, kind); });
    } else {
        ui.horizontal_wrapped(|ui| draw_chips(ui, kind));
        ui.add_space(SPACE_XS);
        draw_input(ui, kind);
    }
    field_error(ui, p, err);
}

fn receiver_probe_badge(
    ui: &mut egui::Ui,
    p: &Palette,
    command: &str,
    probe_cache: &mut ReceiverProbeCache,
) {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return;
    }
    match tokenize_receiver_preview(trimmed) {
        Ok(argv) => {
            if let Some(program) = argv.first() {
                match probe_cache.probe(program) {
                    ReceiverProbeResult::Found(_) => {
                        let _ = status_badge(ui, p, "Found", BadgeTone::Success);
                    }
                    ReceiverProbeResult::Error(_) => {
                        let _ = status_badge(ui, p, "Not in PATH", BadgeTone::Warning);
                    }
                }
            }
        }
        Err(_) => {
            let _ = status_badge(ui, p, "Invalid command", BadgeTone::Error);
        }
    }
}

fn receiver_cmd_options(hint: &str, has_error: bool) -> TextAreaOptions<'_> {
    TextAreaOptions { hint, monospace: true, sensitive: false, allow_newlines: false, min_rows: 2, max_height: 112.0, has_error, enabled: true }
}

#[allow(clippy::too_many_arguments)]
fn render_multi_receiver_editor(
    ui: &mut egui::Ui,
    p: &Palette,
    id_prefix: &str,
    receivers: &mut Vec<ReceiverDraft>,
    expects: &mut String,
    probe_cache: &mut ReceiverProbeCache,
    receiver_err: Option<&str>,
    expects_err: Option<&str>,
    changed: &mut bool,
) {
    ui.horizontal(|ui| {
        if tonal_button_with_icon(ui, p, Icon::Plus, "Add app", true).clicked() {
            receivers.push(ReceiverDraft::default());
            *changed = true;
        }
        ui.add_space(SPACE_XS);
        if secondary_button_with_icon(ui, p, Icon::Terminal, "WSL preset", true).clicked() {
            receivers.push(ReceiverDraft {
                target: WSL_PRESET_TARGET.to_owned(),
                command: WSL_PRESET_COMMAND.to_owned(),
                tags_csv: WSL_PRESET_TAGS.to_owned(),
            });
            *changed = true;
        }
    });

    if receivers.is_empty() {
        ui.add(
            egui::Label::new(
                RichText::new("No connected apps. Value stays inside your vault.")
                    .font(font_body_sm())
                    .color(p.on_surface_variant),
            )
            .wrap(),
        );
    } else {
        let mut remove_idx = None;
        for (idx, draft) in receivers.iter_mut().enumerate() {
            nested_item_card(ui, p, |ui| {
                ui.spacing_mut().item_spacing.y = SPACE_XS;
                ui.horizontal(|ui| {
                    let title = if draft.target.trim().is_empty() { format!("Command {}", idx + 1) } else { draft.target.trim().to_owned() };
                    ui.label(RichText::new(title).font(font_title_sm()).color(p.on_surface));
                    receiver_probe_badge(ui, p, &draft.command, probe_cache);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, p, Icon::Trash, "Remove connected app", true).clicked() {
                            remove_idx = Some(idx);
                        }
                    });
                });

                let card_avail = ui.available_width();
                let mut render_label = |ui: &mut egui::Ui| -> bool {
                    field_label(ui, p, "App label");
                    text_field(ui, p, Id::new((id_prefix, "recv_target", idx)), &mut draft.target, "e.g. gh-cli, wsl", false, false).changed()
                };
                let mut render_tags = |ui: &mut egui::Ui| -> bool {
                    field_label(ui, p, "App tags (optional)");
                    text_field(ui, p, Id::new((id_prefix, "recv_tags", idx)), &mut draft.tags_csv, "Comma-separated tags (e.g. dev, wsl)", false, false).changed()
                };
                if card_avail >= 460.0 {
                    let col_w = ((card_avail - SPACE_SM) * 0.5).max(140.0);
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = SPACE_SM;
                        ui.allocate_ui_with_layout(Vec2::new(col_w, 0.0), Layout::top_down(Align::Min), |ui| { ui.set_min_width(col_w); ui.set_max_width(col_w); *changed |= render_label(ui); });
                        ui.allocate_ui_with_layout(Vec2::new(col_w, 0.0), Layout::top_down(Align::Min), |ui| { ui.set_min_width(col_w); ui.set_max_width(col_w); *changed |= render_tags(ui); });
                    });
                } else {
                    *changed |= render_label(ui);
                    *changed |= render_tags(ui);
                }

                field_label(ui, p, "Command");
                if text_area(ui, p, Id::new((id_prefix, "recv_cmd", idx)), &mut draft.command, receiver_cmd_options("Executable and arguments", false)).changed() {
                    *changed = true;
                }
            });
        }
        if let Some(idx) = remove_idx {
            receivers.remove(idx);
            *changed = true;
        }
    }

    field_error(ui, p, receiver_err);
    field_label(ui, p, "Expected format (optional)");
    let _ = text_field(ui, p, Id::new((id_prefix, "expects")), expects, "e.g. GitHub PAT", false, expects_err.is_some());
    field_error(ui, p, expects_err);
}

fn format_note_tags_summary(note: &str, tags_csv: &str) -> String {
    let has_note = !note.trim().is_empty();
    let tag_count = tags_csv
        .split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .count();
    match (has_note, tag_count) {
        (false, 0) => "Optional".to_owned(),
        (true, 0) => "Note added".to_owned(),
        (false, 1) => "1 tag".to_owned(),
        (false, n) => format!("{n} tags"),
        (true, 1) => "Note + 1 tag".to_owned(),
        (true, n) => format!("Note + {n} tags"),
    }
}

fn format_update_receivers_summary(receiver_count: usize) -> String {
    match receiver_count { 0 => "Vault-only".to_owned(), 1 => "1 command".to_owned(), n => format!("{n} commands") }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModalAction {
    None,
    Close,
    Back,
    Continue,
    Submit,
}

/// Render the 2-step Add Entry floating sheet (`Form` -> inline `Pin`).
pub fn render_add_entry_modal(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    p: &Palette,
    outer: &dyn OuterLayer,
    dialog_focus_armed: &mut bool,
) {
    let busy = state.is_dialog_busy();
    let busy_msg = state
        .dialog_busy_message()
        .unwrap_or("Encrypting entry...")
        .to_owned();
    let is_empty_vault = state.entries.is_empty();
    let esc_pressed = !busy && ctx.input(|i| i.key_pressed(Key::Escape));
    let enter_pressed = !busy && ctx.input(|i| i.key_pressed(Key::Enter));

    let (step, title, subtitle) = match &state.active_dialog {
        ActiveDialog::AddEntry(form) => match form.step {
            DialogStep::Form => (
                DialogStep::Form,
                "Add entry".to_owned(),
                "Store a secret or login locally behind your vault PIN.".to_owned(),
            ),
            DialogStep::Pin => {
                let entry_label = form.name.trim();
                let subtitle = if is_empty_vault {
                    format!("Create a vault PIN to protect '{entry_label}'.")
                } else {
                    format!("Enter your vault PIN to save '{entry_label}'.")
                };
                (
                    DialogStep::Pin,
                    "Confirm with Vault PIN".to_owned(),
                    subtitle,
                )
            }
        },
        _ => return,
    };

    let extra_open_id = Id::new("add_entry_extra_open");
    let mut extra_open = read_temp_bool(ctx, extra_open_id, false);
    let mut action = ModalAction::None;

    let sheet_w = if step == DialogStep::Form {
        EDITOR_SHEET_MAX_WIDTH
    } else {
        SHEET_MAX_WIDTH
    };

    let outcome = floating_sheet(
        ctx,
        p,
        Id::new("modal_add_entry"),
        &title,
        &subtitle,
        sheet_w,
        !busy,
        |ui| {
            let ActiveDialog::AddEntry(ref mut form) = state.active_dialog else {
                return;
            };

            match form.step {
                DialogStep::Form => {
                    if let Some(err) = form.error.as_deref() {
                        if form.field_errors.is_empty() {
                            alert_banner(ui, p, AlertTone::Error, err);
                            ui.add_space(SPACE_SM);
                        }
                    }

                    let mode_idx = match form.mode {
                        AddEntryMode::Secret => 0,
                        AddEntryMode::Login => 1,
                        AddEntryMode::Note => 2,
                    };
                    if let Some(next_idx) =
                        segmented_control(ui, p, &["Secret", "Login", "Note"], mode_idx)
                    {
                        form.mode = match next_idx {
                            1 => AddEntryMode::Login,
                            2 => AddEntryMode::Note,
                            _ => AddEntryMode::Secret,
                        };
                    }
                    ui.add_space(SPACE_MD);

                    // Level 0 fields: Name + mode-specific primary fields
                    field_label(ui, p, "Name");
                    let name_hint = match form.mode {
                        AddEntryMode::Login => "e.g. github-work",
                        AddEntryMode::Note => "e.g. recovery-codes",
                        AddEntryMode::Secret => "e.g. aws-deploy",
                    };
                    let name_resp = text_field(
                        ui,
                        p,
                        Id::new("add_entry_name"),
                        &mut form.name,
                        name_hint,
                        false,
                        form.field_errors.name.is_some(),
                    );
                    if *dialog_focus_armed {
                        name_resp.request_focus();
                        *dialog_focus_armed = false;
                    }
                    field_error(ui, p, form.field_errors.name.as_deref());
                    ui.add_space(SPACE_COMPACT);

                    if form.mode == AddEntryMode::Note {
                        field_label(ui, p, "Secret note");
                        let note_opts = TextAreaOptions {
                            hint: "Enter your encrypted note...",
                            monospace: false,
                            sensitive: true,
                            allow_newlines: true,
                            min_rows: 5,
                            max_height: 200.0,
                            has_error: form.field_errors.note.is_some(),
                            enabled: !busy,
                        };
                        let _ = text_area(ui, p, Id::new("add_entry_standalone_note"), &mut form.note, note_opts);
                        field_error(ui, p, form.field_errors.note.as_deref());
                        ui.add_space(SPACE_MD);
                        render_description_and_tags(
                            ui, p, Id::new("add_entry_description"), &mut form.description, "Short summary",
                            form.field_errors.description.as_deref(), Id::new("add_entry_tags"), &mut form.tags_csv,
                            "Comma-separated (e.g. recovery, personal)", form.field_errors.tags.as_deref(), None, 0.0,
                        );
                        ui.add_space(SPACE_MD);
                        ui.horizontal(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if primary_button(ui, p, "Save entry", !busy).clicked() { action = ModalAction::Continue; }
                                ui.add_space(SPACE_XS);
                                if ghost_button(ui, p, "Cancel", !busy).clicked() { action = ModalAction::Close; }
                            });
                        });
                        return;
                    }

                    if form.mode == AddEntryMode::Login {
                        if !form.extra_secrets.is_empty() {
                            field_label(ui, p, "Label (optional)");
                            let _ = text_field(
                                ui,
                                p,
                                Id::new("add_login_key_0"),
                                &mut form.secret_key,
                                "login-1",
                                false,
                                false,
                            );
                            ui.add_space(SPACE_COMPACT);
                        }
                        field_label(ui, p, "Site / Service");
                        let _ = text_field(
                            ui,
                            p,
                            Id::new("add_login_service"),
                            &mut form.service,
                            "e.g. github.com",
                            false,
                            false,
                        );
                        ui.add_space(SPACE_COMPACT);

                        field_label(ui, p, "Username / Email");
                        let _ = text_field(
                            ui,
                            p,
                            Id::new("add_login_email"),
                            &mut form.login,
                            "e.g. user@example.com",
                            false,
                            false,
                        );
                        ui.add_space(SPACE_COMPACT);

                        field_label(ui, p, "Password");
                        let _ = sensitive_text_field(
                            ui,
                            p,
                            Id::new("add_entry_secret"),
                            &mut form.secret,
                            &mut form.secret_revealed,
                            "Enter password",
                            false,
                            form.field_errors.secret.is_some(),
                        );
                        field_error(ui, p, form.field_errors.secret.as_deref());

                        let mut remove_login_idx = None;
                        for idx in 0..form.extra_secrets.len() {
                            ui.add_space(SPACE_SM);
                            surface_panel(
                                ui,
                                p.elevated_surface_fill(),
                                RADIUS_DEFAULT,
                                Margin::same(SPACE_COMPACT as i8),
                                |ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(format!("Login {}", idx + 2))
                                                .font(font_title_sm())
                                                .color(p.on_surface),
                                        );
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            if icon_button(ui, p, Icon::Trash, "Remove login", !busy).clicked() {
                                                remove_login_idx = Some(idx);
                                            }
                                        });
                                    });
                                    ui.add_space(SPACE_XS);
                                    let _ = text_field(ui, p, Id::new(("add_login_key", idx + 1)), &mut form.extra_secrets[idx].key, &format!("login-{}", idx + 2), false, false);
                                    ui.add_space(SPACE_XS);
                                    let _ = text_field(ui, p, Id::new(("add_login_service", idx + 1)), &mut form.extra_secrets[idx].service, "Site / Service", false, false);
                                    ui.add_space(SPACE_XS);
                                    let _ = text_field(ui, p, Id::new(("add_login_email", idx + 1)), &mut form.extra_secrets[idx].login, "Username / Email", false, false);
                                    ui.add_space(SPACE_XS);
                                    let draft = &mut form.extra_secrets[idx];
                                    let _ = sensitive_text_field(ui, p, Id::new(("add_login_pass", idx + 1)), &mut draft.value, &mut draft.revealed, "Enter password", false, false);
                                },
                            );
                        }
                        if let Some(rm) = remove_login_idx {
                            form.remove_extra_secret(rm);
                        }
                        ui.add_space(SPACE_SM);
                        if tonal_button_with_icon(ui, p, Icon::Plus, "Add login", !busy).clicked() {
                            form.extra_secrets.push(SecretDraft::default());
                        }
                    } else {
                        field_label(ui, p, "Value");
                        let _ = sensitive_text_field(
                            ui,
                            p,
                            Id::new("add_entry_secret"),
                            &mut form.secret,
                            &mut form.secret_revealed,
                            "Paste or enter value",
                            false,
                            form.field_errors.secret.is_some(),
                        );
                        field_error(ui, p, form.field_errors.secret.as_deref());
                    }
                    ui.add_space(SPACE_MD);

                    // Progressive disclosure: Note & tags
                    let note_summary = format_note_tags_summary(&form.note, &form.tags_csv);
                    disclosure_card(
                        ui,
                        p,
                        Id::new("add_entry_note_tags_card"),
                        Icon::Note,
                        "Note & tags",
                        &note_summary,
                        &mut form.org_section_open,
                        |ui| {
                            field_label(ui, p, "Secret note (optional)");
                            let note_opts = TextAreaOptions { hint: "Stored inside the encrypted entry", monospace: false, sensitive: true, allow_newlines: false, min_rows: 3, max_height: 140.0, has_error: form.field_errors.note.is_some(), enabled: !busy };
                            let _ = text_area(ui, p, Id::new("add_entry_note"), &mut form.note, note_opts);
                            field_error(ui, p, form.field_errors.note.as_deref());
                            ui.add_space(SPACE_SM);

                            render_description_and_tags(
                                ui,
                                p,
                                Id::new("add_entry_description"),
                                &mut form.description,
                                "Short summary",
                                form.field_errors.description.as_deref(),
                                Id::new("add_entry_tags"),
                                &mut form.tags_csv,
                                "Comma-separated (e.g. work, ci)",
                                form.field_errors.tags.as_deref(),
                                None,
                                SPACE_SM,
                            );

                            render_kind_selector(
                                ui,
                                p,
                                "add_entry",
                                &mut form.kind,
                                form.field_errors.kind.as_deref(),
                            );
                        },
                    );
                    ui.add_space(SPACE_SM);

                    if form.mode == AddEntryMode::Secret {
                        let extra_count = form.extra_secrets.len();
                        let extra_count_id = Id::new("add_entry_extra_count");
                        let prev_extra_count =
                            ctx.data(|d| d.get_temp::<usize>(extra_count_id).unwrap_or(0));
                        if extra_count > prev_extra_count {
                            extra_open = true;
                        }
                        ctx.data_mut(|d| d.insert_temp(extra_count_id, extra_count));
                        let extra_summary = if extra_count == 0 {
                            "Optional".to_owned()
                        } else if extra_count == 1 {
                            "1 extra".to_owned()
                        } else {
                            format!("{extra_count} extra")
                        };
                        disclosure_card(
                            ui,
                            p,
                            Id::new("add_entry_additional_values_card"),
                            Icon::Key,
                            "Additional values",
                            &extra_summary,
                            &mut extra_open,
                            |ui| {
                                let secret_count = form.total_secrets();
                                let is_m_to_n = secret_count >= 2 && form.receivers.len() >= 2;

                                field_label(ui, p, "Primary value label (optional)");
                                let _ = text_field(
                                    ui,
                                    p,
                                    Id::new("add_secret_key_0"),
                                    &mut form.secret_key,
                                    "default",
                                    false,
                                    false,
                                );
                                if is_m_to_n {
                                    ui.add_space(SPACE_XS);
                                    render_send_chips(ui, p, form, 0);
                                }

                                let mut remove_secret_idx = None;
                                for idx in 0..form.extra_secrets.len() {
                                    ui.add_space(SPACE_SM);
                                    surface_panel(
                                        ui,
                                        p.elevated_surface_fill(),
                                        RADIUS_DEFAULT,
                                        Margin::same(SPACE_COMPACT as i8),
                                        |ui| {
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    RichText::new(format!("Value {}", idx + 2))
                                                        .font(font_title_sm())
                                                        .color(p.on_surface),
                                                );
                                                ui.with_layout(
                                                    Layout::right_to_left(Align::Center),
                                                    |ui| {
                                                        if icon_button(
                                                            ui,
                                                            p,
                                                            Icon::Trash,
                                                            "Remove value",
                                                            !busy,
                                                        )
                                                        .clicked()
                                                        {
                                                            remove_secret_idx = Some(idx);
                                                        }
                                                    },
                                                );
                                            });
                                            ui.add_space(SPACE_XS);
                                            let _ = text_field(
                                                ui,
                                                p,
                                                Id::new(("add_secret_key", idx + 1)),
                                                &mut form.extra_secrets[idx].key,
                                                &format!("item-{}", idx + 2),
                                                false,
                                                false,
                                            );
                                            ui.add_space(SPACE_XS);
                                            let draft = &mut form.extra_secrets[idx];
                                            let _ = sensitive_text_field(
                                                ui,
                                                p,
                                                Id::new(("add_secret_val", idx + 1)),
                                                &mut draft.value,
                                                &mut draft.revealed,
                                                "Enter value",
                                                false,
                                                false,
                                            );
                                            if is_m_to_n {
                                                ui.add_space(SPACE_XS);
                                                render_send_chips(ui, p, form, idx + 1);
                                            }
                                        },
                                    );
                                }
                                if let Some(rm) = remove_secret_idx {
                                    form.remove_extra_secret(rm);
                                }

                                ui.add_space(SPACE_SM);
                                if tonal_button_with_icon(ui, p, Icon::Plus, "Add value", !busy)
                                    .clicked()
                                {
                                    form.extra_secrets.push(SecretDraft::default());
                                }
                            },
                        );
                        ui.add_space(SPACE_SM);

                        let connected_count = if !form.receivers.is_empty() {
                            form.receivers.len()
                        } else if !form.receiver.trim().is_empty() {
                            1
                        } else {
                            0
                        };
                        let apps_summary = if connected_count == 0 {
                            "Optional".to_owned()
                        } else if connected_count == 1 {
                            "1 connected".to_owned()
                        } else {
                            format!("{connected_count} connected")
                        };
                        let mut delivery_open = form.delivery_section_open;
                        disclosure_card(
                            ui,
                            p,
                            Id::new("add_entry_connected_apps_card"),
                            Icon::App,
                            "Receiver commands",
                            &apps_summary,
                            &mut delivery_open,
                            |ui| {
                                if form.receivers.is_empty() {
                                    field_label(ui, p, "Command (optional)");
                                    let _ = text_area(ui, p, Id::new("add_entry_receiver_single"), &mut form.receiver, receiver_cmd_options("e.g. ssh prod-host deploy", form.field_errors.receiver.is_some()));
                                    field_error(ui, p, form.field_errors.receiver.as_deref());
                                    ui.add_space(SPACE_SM);
                                    ui.horizontal(|ui| {
                                        if tonal_button_with_icon(
                                            ui,
                                            p,
                                            Icon::Plus,
                                            "Add app",
                                            !busy,
                                        )
                                        .clicked()
                                        {
                                            if !form.receiver.trim().is_empty() {
                                                let cmd = std::mem::take(&mut form.receiver);
                                                form.receivers.push(ReceiverDraft {
                                                    target: String::new(),
                                                    command: cmd,
                                                    tags_csv: String::new(),
                                                });
                                            }
                                            form.receivers.push(ReceiverDraft::default());
                                            form.sync_receiver_mode();
                                        }
                                        ui.add_space(SPACE_XS);
                                        if secondary_button_with_icon(
                                            ui,
                                            p,
                                            Icon::Terminal,
                                            "WSL preset",
                                            !busy,
                                        )
                                        .clicked()
                                        {
                                            form.receivers.push(ReceiverDraft {
                                                target: WSL_PRESET_TARGET.to_owned(),
                                                command: WSL_PRESET_COMMAND.to_owned(),
                                                tags_csv: WSL_PRESET_TAGS.to_owned(),
                                            });
                                            form.sync_receiver_mode();
                                        }
                                    });
                                    ui.add_space(SPACE_SM);
                                    field_label(ui, p, "Expected format (optional)");
                                    let _ = text_field(ui, p, Id::new("add_entry_expects"), &mut form.expects, "e.g. GitHub PAT", false, form.field_errors.expects.is_some());
                                    field_error(ui, p, form.field_errors.expects.as_deref());
                                } else {
                                    let mut changed = false;
                                    render_multi_receiver_editor(
                                        ui,
                                        p,
                                        "add_entry",
                                        &mut form.receivers,
                                        &mut form.expects,
                                        &mut state.receiver_probe_cache,
                                        form.field_errors.receiver.as_deref(),
                                        form.field_errors.expects.as_deref(),
                                        &mut changed,
                                    );
                                    if changed {
                                        form.sync_receiver_mode();
                                    }
                                }
                            },
                        );
                        form.delivery_section_open = delivery_open;
                    }

                    ui.add_space(SPACE_MD);
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if primary_button(ui, p, "Save entry", !busy).clicked() {
                                action = ModalAction::Continue;
                            }
                            ui.add_space(SPACE_XS);
                            if ghost_button(ui, p, "Cancel", !busy).clicked() {
                                action = ModalAction::Close;
                            }
                        });
                    });
                }
                DialogStep::Pin => {
                    if is_empty_vault {
                        ui.horizontal(|ui| {
                            field_label(ui, p, "New vault PIN");
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let _ = status_badge(
                                    ui,
                                    p,
                                    &format!("Minimum {MIN_NEW_PIN_CHARS} characters"),
                                    BadgeTone::Tonal,
                                );
                            });
                        });
                    } else {
                        field_label(ui, p, "Vault PIN");
                    }

                    let focus_pin = *dialog_focus_armed;
                    let _ = tactile_pin_field(
                        ui,
                        p,
                        Id::new("add_entry_pin"),
                        &mut form.pin,
                        &mut form.pin_revealed,
                        if is_empty_vault {
                            "Create vault PIN"
                        } else {
                            "Enter vault PIN"
                        },
                        focus_pin,
                        form.field_errors.pin.is_some(),
                    );
                    if focus_pin {
                        *dialog_focus_armed = false;
                    }
                    field_error(ui, p, form.field_errors.pin.as_deref());

                    if is_empty_vault {
                        ui.add_space(SPACE_MD);
                        field_label(ui, p, "Confirm vault PIN");
                        let _ = tactile_pin_field(
                            ui,
                            p,
                            Id::new("add_entry_confirm_pin"),
                            &mut form.confirm_pin,
                            &mut form.pin_revealed,
                            "Re-enter vault PIN",
                            false,
                            form.field_errors.confirm_pin.is_some(),
                        );
                        field_error(ui, p, form.field_errors.confirm_pin.as_deref());
                    }

                    if let Some(err) = form.error.as_deref() {
                        if form.field_errors.pin.is_none()
                            && form.field_errors.confirm_pin.is_none()
                        {
                            ui.add_space(SPACE_SM);
                            alert_banner(ui, p, AlertTone::Error, err);
                        }
                    }

                    if busy {
                        render_busy_progress(ui, p, &busy_msg);
                    }

                    ui.add_space(SPACE_LG);
                    let cta = if is_empty_vault {
                        "Create vault & save"
                    } else {
                        "Save entry"
                    };
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if primary_button(ui, p, cta, !busy).clicked() {
                                action = ModalAction::Submit;
                            }
                            ui.add_space(SPACE_XS);
                            if secondary_button(ui, p, "Back", !busy).clicked() {
                                action = ModalAction::Back;
                            }
                            ui.add_space(SPACE_XS);
                            if ghost_button(ui, p, "Cancel", !busy).clicked() {
                                action = ModalAction::Close;
                            }
                        });
                    });
                }
            }
        },
    );

    store_temp_bool(ctx, extra_open_id, extra_open);

    if !busy {
        if outcome.closed {
            action = ModalAction::Close;
        } else if esc_pressed {
            action = match step {
                DialogStep::Pin => ModalAction::Back,
                DialogStep::Form => ModalAction::Close,
            };
        } else if enter_pressed && step == DialogStep::Pin && action == ModalAction::None {
            action = ModalAction::Submit;
        }
    }

    match action {
        ModalAction::None => {}
        ModalAction::Close => {
            state.close_dialog();
            clear_sensitive_memory(ctx);
            *dialog_focus_armed = false;
        }
        ModalAction::Back => {
            state.back_add_entry();
            clear_sensitive_memory(ctx);
            *dialog_focus_armed = true;
        }
        ModalAction::Continue => {
            if state.advance_add_entry().is_ok() {
                clear_sensitive_memory(ctx);
                *dialog_focus_armed = true;
            }
        }
        ModalAction::Submit => {
            clear_sensitive_memory(ctx);
            if state.has_async_outer() {
                let _ = state.start_add_entry_async(Some(ctx.clone()));
            } else {
                let _ = state.submit_add_entry(outer);
            }
        }
    }
}

/// Render the 2-step Update Entry floating sheet (`Form` -> inline `Pin`).
pub fn render_update_entry_modal(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    p: &Palette,
    outer: &dyn OuterLayer,
    dialog_focus_armed: &mut bool,
) {
    let busy = state.is_dialog_busy();
    let busy_msg = state
        .dialog_busy_message()
        .unwrap_or("Updating entry...")
        .to_owned();
    let esc_pressed = !busy && ctx.input(|i| i.key_pressed(Key::Escape));
    let enter_pressed = !busy && ctx.input(|i| i.key_pressed(Key::Enter));

    let (step, title, subtitle) = match &state.active_dialog {
        ActiveDialog::UpdateEntry(form) => match form.step {
            DialogStep::Form => (
                DialogStep::Form,
                format!("Edit {}", form.entry_name),
                if form.is_note_entry {
                    "Update note text, description, or tags.".to_owned()
                } else {
                    "Update details, note, or connected apps.".to_owned()
                },
            ),
            DialogStep::Pin => (
                DialogStep::Pin,
                "Confirm with Vault PIN".to_owned(),
                format!("Enter your vault PIN to update '{}'.", form.entry_name),
            ),
        },
        _ => return,
    };

    let note_pin_focus_id = Id::new("update_entry_note_pin_focus");
    let mut note_pin_has_focus = false;
    let mut note_unlock_submit = false;
    let mut note_unlock_cancel = false;
    let mut action = ModalAction::None;

    let sheet_w = if step == DialogStep::Form {
        EDITOR_SHEET_MAX_WIDTH
    } else {
        SHEET_MAX_WIDTH
    };

    let outcome = floating_sheet(
        ctx,
        p,
        Id::new("modal_update_entry"),
        &title,
        &subtitle,
        sheet_w,
        !busy,
        |ui| {
            let ActiveDialog::UpdateEntry(ref mut form) = state.active_dialog else {
                return;
            };

            match form.step {
                DialogStep::Form => {
                    if let Some(err) = form.error.as_deref() {
                        if form.field_errors.is_empty() {
                            alert_banner(ui, p, AlertTone::Error, err);
                            ui.add_space(SPACE_MD);
                        }
                    }

                    render_description_and_tags(
                        ui,
                        p,
                        Id::new("update_entry_description"),
                        &mut form.description,
                        "Short purpose summary",
                        form.field_errors.description.as_deref(),
                        Id::new("update_entry_tags"),
                        &mut form.tags_csv,
                        "Comma-separated tags (e.g. prod, ci)",
                        form.field_errors.tags.as_deref(),
                        Some(dialog_focus_armed),
                        0.0,
                    );

                    if !form.is_note_entry {
                        render_kind_selector(
                            ui,
                            p,
                            "update_entry",
                            &mut form.kind,
                            form.field_errors.kind.as_deref(),
                        );
                    }

                    let area_state = match form.note_state {
                        NoteEditState::Locked => SecretNoteAreaState::Locked,
                        NoteEditState::Unlocking => SecretNoteAreaState::Unlocking,
                        NoteEditState::Unlocked => SecretNoteAreaState::Unlocked,
                        NoteEditState::MarkedClear => SecretNoteAreaState::MarkedForClear,
                    };
                    let props = SecretNoteAreaProps {
                        state: area_state,
                        can_clear: !form.is_note_entry,
                        hint: if form.is_note_entry {
                            "Enter your encrypted note..."
                        } else {
                            "Encrypted note (stored inside .bin)"
                        },
                        has_error: form.field_errors.note.is_some(),
                        enabled: !busy,
                    };
                    let inline_pin = |ui: &mut egui::Ui| {
                        field_label(ui, p, "Vault PIN to unlock note");
                        let focus_pin = read_temp_bool(ctx, note_pin_focus_id, false);
                        let pin_resp = tactile_pin_field(ui, p, Id::new("update_entry_note_unlock_pin"), &mut form.note_unlock_pin, &mut form.note_unlock_pin_revealed, "Enter vault PIN", focus_pin, form.note_unlock_error.is_some());
                        note_pin_has_focus = pin_resp.has_focus() || pin_resp.lost_focus();
                        if focus_pin { store_temp_bool(ctx, note_pin_focus_id, false); }
                        field_error(ui, p, form.note_unlock_error.as_deref());
                        if busy { render_busy_progress(ui, p, &busy_msg); }
                        ui.add_space(SPACE_XS);
                        ui.horizontal(|ui| {
                            if tonal_button(ui, p, "Unlock", !busy).clicked() { note_unlock_submit = true; }
                            ui.add_space(SPACE_XS);
                            if ghost_button(ui, p, "Cancel", !busy).clicked() { note_unlock_cancel = true; }
                        });
                    };
                    let note_action = if form.is_note_entry {
                        locked_secret_note_area_multiline(ui, p, Id::new("update_entry_secret_note"), props, &mut form.note, inline_pin)
                    } else {
                        locked_secret_note_area(ui, p, Id::new("update_entry_secret_note"), props, &mut form.note, inline_pin)
                    };
                    if note_action.request_unlock { form.begin_note_unlock(); store_temp_bool(ctx, note_pin_focus_id, true); }
                    if note_action.request_cancel_unlock { note_unlock_cancel = true; }
                    if note_action.request_lock { form.lock_note(); clear_sensitive_memory(ctx); }
                    if note_action.request_clear { form.mark_note_clear(); clear_sensitive_memory(ctx); }
                    if note_action.request_undo_clear { form.undo_note_clear(); }
                    field_error(ui, p, form.field_errors.note.as_deref());
                    if form.is_note_entry {
                        ui.add_space(SPACE_MD);
                        ui.horizontal(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if primary_button(ui, p, "Save entry", !busy).clicked() { action = ModalAction::Continue; }
                                ui.add_space(SPACE_XS);
                                if ghost_button(ui, p, "Cancel", !busy).clicked() { action = ModalAction::Close; }
                            });
                        });
                        return;
                    }
                    if form.is_login_entry {
                        let can_remove = form.login_creds.len() > 1;
                        let mut remove_idx = None;
                        for idx in 0..form.login_creds.len() {
                            ui.add_space(SPACE_SM);
                            surface_panel(
                                ui,
                                p.elevated_surface_fill(),
                                RADIUS_DEFAULT,
                                Margin::same(SPACE_COMPACT as i8),
                                |ui| {
                                    let is_new = form.login_creds[idx].original_key.is_none();
                                    let header = if is_new {
                                        "New login".to_owned()
                                    } else {
                                        form.login_creds[idx].key.clone()
                                    };
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new(header).font(font_title_sm()).color(p.on_surface));
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            if icon_button(ui, p, Icon::Trash, "Remove login", !busy && can_remove).clicked() {
                                                remove_idx = Some(idx);
                                            }
                                        });
                                    });
                                    if is_new {
                                        ui.add_space(SPACE_XS);
                                        let _ = text_field(ui, p, Id::new(("upd_login_key", idx)), &mut form.login_creds[idx].key, &format!("login-{}", idx + 1), false, false);
                                    }
                                    ui.add_space(SPACE_XS);
                                    let _ = text_field(ui, p, Id::new(("upd_login_service", idx)), &mut form.login_creds[idx].service, "Site / Service", false, false);
                                    ui.add_space(SPACE_XS);
                                    let _ = text_field(ui, p, Id::new(("upd_login_email", idx)), &mut form.login_creds[idx].login, "Username / Email", false, false);
                                    ui.add_space(SPACE_XS);
                                    let hint = if is_new { "Password" } else { "New password (optional)" };
                                    let cred = &mut form.login_creds[idx];
                                    let _ = sensitive_text_field(ui, p, Id::new(("upd_login_pass", idx)), &mut cred.new_password, &mut cred.revealed, hint, false, false);
                                },
                            );
                        }
                        if let Some(rm) = remove_idx {
                            form.login_creds.remove(rm);
                        }
                        field_error(ui, p, form.field_errors.secret.as_deref());
                        ui.add_space(SPACE_SM);
                        if tonal_button_with_icon(ui, p, Icon::Plus, "Add login", !busy).clicked() {
                            form.login_creds.push(crate::state::LoginCredDraft::default());
                        }
                    } else {
                        let replace_summary = if form.replace_secret { "Will replace" } else { "Keep current" };
                        let mut replace_secret_open = form.replace_secret_section_open;
                        disclosure_card(ui, p, Id::new("update_entry_replace_secret_card"), Icon::Key, "Replace secret value", replace_summary, &mut replace_secret_open, |ui| {
                            let mut enabled = form.replace_secret;
                            if ui.checkbox(&mut enabled, RichText::new("Set a new secret value on save").font(font_body_md()).color(p.on_surface)).changed() { form.set_replace_secret(enabled); }
                            if form.replace_secret {
                                ui.add_space(SPACE_XS);
                                let _ = sensitive_text_field(ui, p, Id::new("update_entry_secret"), &mut form.secret, &mut form.secret_revealed, "Enter replacement secret value", false, form.field_errors.secret.is_some());
                                field_error(ui, p, form.field_errors.secret.as_deref());
                            }
                        });
                        form.replace_secret_section_open = replace_secret_open;
                    }
                    let summary = format_update_receivers_summary(form.receivers.len());
                    let mut receivers_changed = false;
                    disclosure_card(
                        ui,
                        p,
                        Id::new("update_entry_delivery_card"),
                        Icon::App,
                        "Receiver commands",
                        &summary,
                        &mut form.receivers_section_open,
                        |ui| {
                            render_multi_receiver_editor(
                                ui,
                                p,
                                "update_entry",
                                &mut form.receivers,
                                &mut form.expects,
                                &mut state.receiver_probe_cache,
                                form.field_errors.receiver.as_deref(),
                                form.field_errors.expects.as_deref(),
                                &mut receivers_changed,
                            );
                        },
                    );
                    if receivers_changed {
                        form.replace_receiver = form.receivers_modified();
                        form.sync_receiver_mode();
                    }

                    ui.add_space(SPACE_MD);
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if primary_button(ui, p, "Save entry", !busy).clicked() {
                                action = ModalAction::Continue;
                            }
                            ui.add_space(SPACE_XS);
                            if ghost_button(ui, p, "Cancel", !busy).clicked() {
                                action = ModalAction::Close;
                            }
                        });
                    });
                }
                DialogStep::Pin => {
                    field_label(ui, p, "Vault PIN");
                    let focus_pin = *dialog_focus_armed;
                    let _ = tactile_pin_field(
                        ui,
                        p,
                        Id::new("update_entry_pin"),
                        &mut form.pin,
                        &mut form.pin_revealed,
                        "Enter vault PIN",
                        focus_pin,
                        form.field_errors.pin.is_some(),
                    );
                    if focus_pin {
                        *dialog_focus_armed = false;
                    }
                    field_error(ui, p, form.field_errors.pin.as_deref());

                    if let Some(err) = form.error.as_deref() {
                        if form.field_errors.pin.is_none() {
                            ui.add_space(SPACE_SM);
                            alert_banner(ui, p, AlertTone::Error, err);
                        }
                    }

                    if busy {
                        render_busy_progress(ui, p, &busy_msg);
                    }

                    ui.add_space(SPACE_LG);
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if primary_button(ui, p, "Save changes", !busy).clicked() {
                                action = ModalAction::Submit;
                            }
                            ui.add_space(SPACE_XS);
                            if secondary_button(ui, p, "Back", !busy).clicked() {
                                action = ModalAction::Back;
                            }
                            ui.add_space(SPACE_XS);
                            if ghost_button(ui, p, "Cancel", !busy).clicked() {
                                action = ModalAction::Close;
                            }
                        });
                    });
                }
            }
        },
    );

    let in_note_unlocking = matches!(
        &state.active_dialog,
        ActiveDialog::UpdateEntry(form)
            if form.step == DialogStep::Form && form.note_state == NoteEditState::Unlocking
    );

    if !busy {
        if in_note_unlocking && esc_pressed {
            note_unlock_cancel = true;
        } else if in_note_unlocking
            && enter_pressed
            && note_pin_has_focus
            && action == ModalAction::None
            && !note_unlock_cancel
        {
            note_unlock_submit = true;
        } else if outcome.closed {
            action = ModalAction::Close;
        } else if esc_pressed {
            action = match step {
                DialogStep::Pin => ModalAction::Back,
                DialogStep::Form => ModalAction::Close,
            };
        } else if enter_pressed && step == DialogStep::Pin && action == ModalAction::None {
            action = ModalAction::Submit;
        }
    }

    if note_unlock_cancel {
        if let ActiveDialog::UpdateEntry(ref mut form) = state.active_dialog {
            form.cancel_note_unlock();
        }
        clear_sensitive_memory(ctx);
    } else if note_unlock_submit {
        clear_sensitive_memory(ctx);
        if state.has_async_outer() {
            let _ = state.start_unlock_edit_note_async(Some(ctx.clone()));
        } else if state.submit_unlock_edit_note(outer).is_err() {
            clear_sensitive_memory(ctx);
        }
    }

    match action {
        ModalAction::None => {}
        ModalAction::Close => {
            state.close_dialog();
            clear_sensitive_memory(ctx);
            *dialog_focus_armed = false;
        }
        ModalAction::Back => {
            state.back_update_entry();
            clear_sensitive_memory(ctx);
            *dialog_focus_armed = true;
        }
        ModalAction::Continue => {
            if state.advance_update_entry().is_ok() {
                clear_sensitive_memory(ctx);
                *dialog_focus_armed = true;
            }
        }
        ModalAction::Submit => {
            clear_sensitive_memory(ctx);
            if state.has_async_outer() {
                let _ = state.start_update_entry_async(Some(ctx.clone()));
            } else {
                let _ = state.submit_update_entry(outer);
            }
        }
    }
}

/// Render the 2-step Remove Entry floating sheet (`Form` confirmation -> `Pin` deletion).
pub fn render_remove_entry_modal(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    p: &Palette,
    outer: &dyn OuterLayer,
    dialog_focus_armed: &mut bool,
) {
    let busy = state.is_dialog_busy();
    let busy_msg = state
        .dialog_busy_message()
        .unwrap_or("Deleting entry...")
        .to_owned();
    let esc_pressed = !busy && ctx.input(|i| i.key_pressed(Key::Escape));
    let enter_pressed = !busy && ctx.input(|i| i.key_pressed(Key::Enter));

    let (step, title, subtitle) = match &state.active_dialog {
        ActiveDialog::RemoveEntry {
            entry_name, step, ..
        } => match step {
            DialogStep::Form => (
                DialogStep::Form,
                format!("Remove {entry_name}"),
                "Confirm permanent removal from this device.".to_owned(),
            ),
            DialogStep::Pin => (
                DialogStep::Pin,
                format!("Delete {entry_name}"),
                "Enter your vault PIN to delete permanently.".to_owned(),
            ),
        },
        _ => return,
    };

    let mut action = ModalAction::None;

    let outcome = floating_sheet(
        ctx,
        p,
        Id::new("modal_remove_entry"),
        &title,
        &subtitle,
        SHEET_MAX_WIDTH,
        !busy,
        |ui| {
            let ActiveDialog::RemoveEntry {
                ref mut step,
                ref mut pin,
                ref mut confirmed,
                ref error,
                ..
            } = state.active_dialog
            else {
                return;
            };

            match *step {
                DialogStep::Form => {
                    alert_banner(
                        ui,
                        p,
                        AlertTone::Warning,
                        "This permanently removes the encrypted entry from this device.",
                    );
                    ui.add_space(SPACE_MD);

                    ui.checkbox(
                        confirmed,
                        RichText::new("I understand this cannot be undone")
                            .font(font_body_md())
                            .color(p.on_surface),
                    );

                    if let Some(err) = error.as_deref() {
                        ui.add_space(SPACE_SM);
                        alert_banner(ui, p, AlertTone::Error, err);
                    }

                    ui.add_space(SPACE_LG);
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if danger_button(ui, p, "Continue", *confirmed && !busy).clicked() {
                                action = ModalAction::Continue;
                            }
                            ui.add_space(SPACE_XS);
                            if ghost_button(ui, p, "Cancel", !busy).clicked() {
                                action = ModalAction::Close;
                            }
                        });
                    });
                }
                DialogStep::Pin => {
                    field_label(ui, p, "Vault PIN");
                    let focus_pin = *dialog_focus_armed;
                    let _ = tactile_pin_field(
                        ui,
                        p,
                        Id::new("remove_entry_pin"),
                        pin,
                        &mut state.dialog_pin_revealed,
                        "Enter vault PIN",
                        focus_pin,
                        error.is_some(),
                    );
                    if focus_pin {
                        *dialog_focus_armed = false;
                    }

                    if let Some(err) = error.as_deref() {
                        ui.add_space(SPACE_SM);
                        alert_banner(ui, p, AlertTone::Error, err);
                    }

                    if busy {
                        render_busy_progress(ui, p, &busy_msg);
                    }

                    ui.add_space(SPACE_LG);
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if danger_button(ui, p, "Delete permanently", !busy).clicked() {
                                action = ModalAction::Submit;
                            }
                            ui.add_space(SPACE_XS);
                            if secondary_button(ui, p, "Back", !busy).clicked() {
                                action = ModalAction::Back;
                            }
                            ui.add_space(SPACE_XS);
                            if ghost_button(ui, p, "Cancel", !busy).clicked() {
                                action = ModalAction::Close;
                            }
                        });
                    });
                }
            }
        },
    );

    if !busy {
        if outcome.closed {
            action = ModalAction::Close;
        } else if esc_pressed {
            action = match step {
                DialogStep::Pin => ModalAction::Back,
                DialogStep::Form => ModalAction::Close,
            };
        } else if enter_pressed && step == DialogStep::Pin && action == ModalAction::None {
            action = ModalAction::Submit;
        }
    }

    match action {
        ModalAction::None => {}
        ModalAction::Close => {
            state.close_dialog();
            clear_sensitive_memory(ctx);
            *dialog_focus_armed = false;
        }
        ModalAction::Back => {
            state.back_remove_entry();
            clear_sensitive_memory(ctx);
            *dialog_focus_armed = false;
        }
        ModalAction::Continue => {
            if state.advance_remove_entry().is_ok() {
                clear_sensitive_memory(ctx);
                *dialog_focus_armed = true;
            }
        }
        ModalAction::Submit => {
            clear_sensitive_memory(ctx);
            if state.has_async_outer() {
                let _ = state.start_delete_async(Some(ctx.clone()));
            } else {
                let _ = state.submit_remove_entry(outer);
            }
        }
    }
}

/// Render the Change Vault PIN (Repin) floating sheet.
pub fn render_repin_modal(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    p: &Palette,
    outer: &dyn OuterLayer,
    dialog_focus_armed: &mut bool,
) {
    if !matches!(state.active_dialog, ActiveDialog::Repin { .. }) {
        return;
    }

    let busy = state.is_dialog_busy();
    let busy_msg = state
        .dialog_busy_message()
        .unwrap_or("Re-encrypting vault entries...")
        .to_owned();
    let esc_pressed = !busy && ctx.input(|i| i.key_pressed(Key::Escape));
    let enter_pressed = !busy && ctx.input(|i| i.key_pressed(Key::Enter));
    let entry_count = state.entries.len();
    let subtitle = if entry_count == 1 {
        "Re-encrypt 1 vault entry under a new PIN.".to_owned()
    } else {
        format!("Re-encrypt {entry_count} vault entries under a new PIN.")
    };

    let mut action = ModalAction::None;

    let outcome = floating_sheet(
        ctx,
        p,
        Id::new("modal_repin"),
        "Change vault PIN",
        &subtitle,
        SHEET_MAX_WIDTH,
        !busy,
        |ui| {
            let ActiveDialog::Repin {
                ref mut old_pin,
                ref mut new_pin,
                ref mut confirm_pin,
                ref error,
            } = state.active_dialog
            else {
                return;
            };

            field_label(ui, p, "Current vault PIN");
            let focus_old = *dialog_focus_armed;
            let _ = tactile_pin_field(
                ui,
                p,
                Id::new("repin_old_pin"),
                old_pin,
                &mut state.dialog_pin_revealed,
                "Enter current PIN",
                focus_old,
                false,
            );
            if focus_old {
                *dialog_focus_armed = false;
            }
            ui.add_space(SPACE_COMPACT);

            ui.horizontal(|ui| {
                field_label(ui, p, "New vault PIN");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let _ = status_badge(
                        ui,
                        p,
                        &format!("Minimum {MIN_NEW_PIN_CHARS} characters"),
                        BadgeTone::Tonal,
                    );
                });
            });
            let _ = tactile_pin_field(
                ui,
                p,
                Id::new("repin_new_pin"),
                new_pin,
                &mut state.dialog_pin_revealed,
                "Enter new PIN",
                false,
                false,
            );
            ui.add_space(SPACE_COMPACT);

            field_label(ui, p, "Confirm new PIN");
            let _ = tactile_pin_field(
                ui,
                p,
                Id::new("repin_confirm_pin"),
                confirm_pin,
                &mut state.dialog_pin_revealed,
                "Re-enter new PIN",
                false,
                false,
            );

            if let Some(err) = error.as_deref() {
                ui.add_space(SPACE_SM);
                alert_banner(ui, p, AlertTone::Error, err);
            }

            if busy {
                render_busy_progress(ui, p, &busy_msg);
            }

            ui.add_space(SPACE_LG);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if primary_button(ui, p, "Update PIN", !busy).clicked() {
                        action = ModalAction::Submit;
                    }
                    ui.add_space(SPACE_XS);
                    if ghost_button(ui, p, "Cancel", !busy).clicked() {
                        action = ModalAction::Close;
                    }
                });
            });
        },
    );

    if !busy {
        if outcome.closed || esc_pressed {
            action = ModalAction::Close;
        } else if enter_pressed && action == ModalAction::None {
            action = ModalAction::Submit;
        }
    }

    match action {
        ModalAction::None | ModalAction::Back | ModalAction::Continue => {}
        ModalAction::Close => {
            state.close_dialog();
            clear_sensitive_memory(ctx);
            *dialog_focus_armed = false;
        }
        ModalAction::Submit => {
            clear_sensitive_memory(ctx);
            if state.has_async_outer() {
                let _ = state.start_repin_async(Some(ctx.clone()));
            } else {
                let _ = state.submit_repin(outer);
            }
        }
    }
}

fn render_send_chips(
    ui: &mut egui::Ui,
    p: &Palette,
    form: &mut crate::state::AddEntryForm,
    secret_idx: usize,
) {
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new("Send:")
                .font(font_label_md())
                .color(p.on_surface_variant),
        );
        let mut toggle_idx = None;
        for (rx_idx, rx) in form.receivers.iter().enumerate() {
            let label = if rx.target.trim().is_empty() {
                format!("app-{}", rx_idx + 1)
            } else {
                rx.target.trim().to_owned()
            };
            let selected = form.is_secret_bound(rx_idx, secret_idx);
            if filter_chip(ui, p, &label, selected).clicked() {
                toggle_idx = Some(rx_idx);
            }
        }
        if let Some(rx_idx) = toggle_idx {
            form.toggle_secret_binding(rx_idx, secret_idx);
        }
    });
}
