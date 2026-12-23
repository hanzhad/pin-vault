//! Zone B: Entry CRUD and Vault PIN modals (Add Entry, Update Entry, Remove Entry, Repin).

use eframe::egui::{self, Align, Id, Key, Layout, Margin, RichText};
use pin_vault_core::OuterLayer;

use crate::kit::icons::Icon;
use crate::kit::primitives::{
    alert_banner, clear_sensitive_memory, danger_button, disclosure_card, field_error,
    filter_chip, ghost_button, icon_button, indeterminate_bar, modal_sheet, primary_button,
    secondary_button, secondary_button_with_icon, sensitive_text_field, status_badge,
    surface_panel, tactile_pin_field, text_field, tonal_button_with_icon, AlertTone, BadgeTone,
};
use crate::kit::tokens::{
    font_body_md, font_body_sm, font_label_md, font_title_sm, Palette, MODAL_DEFAULT_WIDTH,
    MODAL_MIN_WIDTH, RADIUS_DEFAULT, SPACE_LG, SPACE_MD, SPACE_SM, SPACE_XS,
};
use crate::state::{
    tokenize_receiver_preview, ActiveDialog, AddEntryMode, DialogStep, FieldPatch, ReceiverDraft,
    ReceiverProbeCache, ReceiverProbeResult, SecretDraft, VaultUiState, MIN_NEW_PIN_CHARS,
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

fn render_kind_selector(
    ui: &mut egui::Ui,
    p: &Palette,
    id_prefix: &str,
    kind: &mut String,
    err: Option<&str>,
) {
    field_label(ui, p, "Kind (optional)");
    ui.horizontal(|ui| {
        for preset in QUICK_KINDS {
            let selected = kind.trim().eq_ignore_ascii_case(preset);
            if filter_chip(ui, p, preset, selected).clicked() {
                if selected {
                    kind.clear();
                } else {
                    *kind = (*preset).to_owned();
                }
            }
        }
    });
    ui.add_space(SPACE_SM);
    let _ = text_field(
        ui,
        p,
        Id::new((id_prefix, "kind_input")),
        kind,
        "Custom kind (e.g. token, api-key)",
        false,
        err.is_some(),
    );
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
                        let _ = status_badge(ui, p, "Executable found", BadgeTone::Success);
                    }
                    ReceiverProbeResult::Error(_) => {
                        let _ = status_badge(ui, p, "Not found in PATH", BadgeTone::Warning);
                    }
                }
            }
        }
        Err(_) => {
            let _ = status_badge(ui, p, "Invalid command", BadgeTone::Error);
        }
    }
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
        if tonal_button_with_icon(ui, p, Icon::Plus, "Add receiver", true).clicked() {
            receivers.push(ReceiverDraft::default());
            *changed = true;
        }
        if secondary_button_with_icon(ui, p, Icon::Terminal, "WSL preset", true).clicked() {
            receivers.push(ReceiverDraft {
                target: WSL_PRESET_TARGET.to_owned(),
                command: WSL_PRESET_COMMAND.to_owned(),
                tags_csv: WSL_PRESET_TAGS.to_owned(),
            });
            *changed = true;
        }
    });

    ui.add_space(SPACE_SM);

    if receivers.is_empty() {
        ui.add(
            egui::Label::new(
                RichText::new("No receivers configured. The secret remains vault-only.")
                    .font(font_body_sm())
                    .color(p.on_surface_variant),
            )
            .wrap(),
        );
    } else {
        let mut remove_idx = None;
        for (idx, draft) in receivers.iter_mut().enumerate() {
            surface_panel(
                ui,
                p.surface_container,
                RADIUS_DEFAULT,
                Margin::same(SPACE_MD as i8),
                |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("Receiver {}", idx + 1))
                                .font(font_title_sm())
                                .color(p.on_surface),
                        );
                        receiver_probe_badge(ui, p, &draft.command, probe_cache);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if icon_button(ui, p, Icon::Trash, "Remove receiver", true).clicked() {
                                remove_idx = Some(idx);
                            }
                        });
                    });
                    ui.add_space(SPACE_SM);

                    field_label(ui, p, "Target name");
                    if text_field(
                        ui,
                        p,
                        Id::new((id_prefix, "recv_target", idx)),
                        &mut draft.target,
                        "Target label (e.g. gh-cli, wsl)",
                        true,
                        false,
                    )
                    .changed()
                    {
                        *changed = true;
                    }
                    ui.add_space(SPACE_SM);

                    field_label(ui, p, "Command (receives secret on stdin)");
                    if text_field(
                        ui,
                        p,
                        Id::new((id_prefix, "recv_cmd", idx)),
                        &mut draft.command,
                        "Executable and arguments",
                        true,
                        false,
                    )
                    .changed()
                    {
                        *changed = true;
                    }
                    ui.add_space(SPACE_SM);

                    field_label(ui, p, "Receiver tags (optional)");
                    if text_field(
                        ui,
                        p,
                        Id::new((id_prefix, "recv_tags", idx)),
                        &mut draft.tags_csv,
                        "Comma-separated tags (e.g. dev, wsl)",
                        false,
                        false,
                    )
                    .changed()
                    {
                        *changed = true;
                    }
                },
            );
            ui.add_space(SPACE_SM);
        }
        if let Some(idx) = remove_idx {
            receivers.remove(idx);
            *changed = true;
        }
    }

    field_error(ui, p, receiver_err);
    ui.add_space(SPACE_SM);

    field_label(ui, p, "Expects (optional)");
    let _ = text_field(
        ui,
        p,
        Id::new((id_prefix, "expects")),
        expects,
        "Expected format (e.g. GitHub PAT)",
        false,
        expects_err.is_some(),
    );
    field_error(ui, p, expects_err);
}

fn format_update_delivery_summary(
    receiver_count: usize,
    replace_secret: bool,
    replace_note: bool,
) -> String {
    let mut parts = Vec::new();
    if receiver_count == 1 {
        parts.push("1 receiver".to_owned());
    } else if receiver_count > 1 {
        parts.push(format!("{receiver_count} receivers"));
    }
    if replace_secret {
        parts.push("rotate secret".to_owned());
    }
    if replace_note {
        parts.push("replace note".to_owned());
    }
    if parts.is_empty() {
        "Unchanged".to_owned()
    } else {
        parts.join(" · ")
    }
}

fn read_note_reveal(ctx: &egui::Context, id: Id) -> bool {
    ctx.data(|d| d.get_temp::<bool>(id).unwrap_or(true))
}

fn store_note_reveal(ctx: &egui::Context, id: Id, value: bool) {
    ctx.data_mut(|d| d.insert_temp(id, value));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModalAction {
    None,
    Close,
    Back,
    Continue,
    Submit,
}

/// Render the 2-step Add Entry modal (`Form` -> `Pin`).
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

    let (step, title, subtitle, max_width) = match &state.active_dialog {
        ActiveDialog::AddEntry(form) => match form.step {
            DialogStep::Form => {
                let (title, sub) = match form.mode {
                    AddEntryMode::Secret => ("Add secret", "Step 1 of 2 · Enter details"),
                    AddEntryMode::Login => ("Add login", "Step 1 of 2 · Enter login details"),
                };
                (DialogStep::Form, title.to_owned(), sub.to_owned(), MODAL_DEFAULT_WIDTH)
            }
            DialogStep::Pin => {
                let entry_label = form.name.trim();
                let subtitle = if is_empty_vault {
                    format!("Step 2 of 2 · Protect '{entry_label}' with a new vault PIN")
                } else {
                    format!("Step 2 of 2 · Save '{entry_label}'")
                };
                (
                    DialogStep::Pin,
                    "Confirm with Vault PIN".to_owned(),
                    subtitle,
                    MODAL_MIN_WIDTH,
                )
            }
        },
        _ => return,
    };

    let note_reveal_id = Id::new("add_entry_note_reveal");
    let mut show_note = read_note_reveal(ctx, note_reveal_id);
    let mut action = ModalAction::None;

    let outcome = modal_sheet(
        ctx,
        p,
        Id::new("modal_add_entry"),
        &title,
        &subtitle,
        max_width,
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

                    ui.horizontal(|ui| {
                        if filter_chip(ui, p, "Secret", form.mode == AddEntryMode::Secret).clicked()
                        {
                            form.mode = AddEntryMode::Secret;
                        }
                        ui.add_space(SPACE_XS);
                        if filter_chip(ui, p, "Login", form.mode == AddEntryMode::Login).clicked() {
                            form.mode = AddEntryMode::Login;
                        }
                    });
                    ui.add_space(SPACE_SM);

                    if form.mode == AddEntryMode::Login {
                        field_label(ui, p, "Name");
                        let name_resp = text_field(
                            ui,
                            p,
                            Id::new("add_entry_name"),
                            &mut form.name,
                            "e.g. github-work",
                            true,
                            form.field_errors.name.is_some(),
                        );
                        if *dialog_focus_armed {
                            name_resp.request_focus();
                            *dialog_focus_armed = false;
                        }
                        field_error(ui, p, form.field_errors.name.as_deref());
                        ui.add_space(SPACE_XS);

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
                        ui.add_space(SPACE_XS);

                        field_label(ui, p, "Login / Email");
                        let _ = text_field(
                            ui,
                            p,
                            Id::new("add_login_email"),
                            &mut form.login,
                            "e.g. user@example.com",
                            false,
                            false,
                        );
                        ui.add_space(SPACE_XS);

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
                        ui.add_space(SPACE_XS);

                        field_label(ui, p, "Note (optional)");
                        let _ = sensitive_text_field(
                            ui,
                            p,
                            Id::new("add_entry_note"),
                            &mut form.note,
                            &mut show_note,
                            "Optional encrypted note",
                            false,
                            form.field_errors.note.is_some(),
                        );
                        field_error(ui, p, form.field_errors.note.as_deref());
                    } else {
                        let secret_count = form.total_secrets();
                        let receiver_count = form.receivers.len();
                        let is_multi_secret = secret_count >= 2;
                        let is_m_to_n = is_multi_secret && receiver_count >= 2;

                        field_label(ui, p, "Name");
                        let name_resp = text_field(
                            ui,
                            p,
                            Id::new("add_entry_name"),
                            &mut form.name,
                            "e.g. ci-runners",
                            true,
                            form.field_errors.name.is_some(),
                        );
                        if *dialog_focus_armed {
                            name_resp.request_focus();
                            *dialog_focus_armed = false;
                        }
                        field_error(ui, p, form.field_errors.name.as_deref());
                        ui.add_space(SPACE_XS);

                        if !is_multi_secret {
                            field_label(ui, p, "Secret");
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
                        } else {
                            let mut remove_secret_idx = None;
                            field_label(ui, p, "Secrets");
                            ui.horizontal(|ui| {
                                ui.set_max_width(ui.available_width());
                                ui.allocate_ui_with_layout(
                                    egui::vec2(130.0, 32.0),
                                    Layout::left_to_right(Align::Center),
                                    |ui| {
                                        let _ = text_field(
                                            ui,
                                            p,
                                            Id::new("add_secret_key_0"),
                                            &mut form.secret_key,
                                            "default",
                                            false,
                                            false,
                                        );
                                    },
                                );
                                let _ = sensitive_text_field(
                                    ui,
                                    p,
                                    Id::new("add_entry_secret"),
                                    &mut form.secret,
                                    &mut form.secret_revealed,
                                    "Enter value",
                                    false,
                                    form.field_errors.secret.is_some(),
                                );
                            });
                            if is_m_to_n {
                                render_send_chips(ui, p, form, 0);
                            }
                            for idx in 0..form.extra_secrets.len() {
                                ui.add_space(SPACE_XS);
                                ui.horizontal(|ui| {
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(130.0, 32.0),
                                        Layout::left_to_right(Align::Center),
                                        |ui| {
                                            let _ = text_field(
                                                ui,
                                                p,
                                                Id::new(("add_secret_key", idx + 1)),
                                                &mut form.extra_secrets[idx].key,
                                                &format!("item-{}", idx + 2),
                                                false,
                                                false,
                                            );
                                        },
                                    );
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
                                    if ghost_button(ui, p, "Remove", !busy).clicked() {
                                        remove_secret_idx = Some(idx);
                                    }
                                });
                                if is_m_to_n {
                                    render_send_chips(ui, p, form, idx + 1);
                                }
                            }
                            if let Some(rm) = remove_secret_idx {
                                form.extra_secrets.remove(rm);
                            }
                        }

                        ui.add_space(SPACE_XS);
                        field_label(ui, p, "Receiver (optional)");
                        if receiver_count == 0 {
                            let _ = text_field(
                                ui,
                                p,
                                Id::new("add_entry_receiver_single"),
                                &mut form.receiver,
                                "e.g. ssh prod-host deploy",
                                false,
                                form.field_errors.receiver.is_some(),
                            );
                        } else if receiver_count == 1 {
                            let _ = text_field(
                                ui,
                                p,
                                Id::new(("add_receiver_cmd", 0)),
                                &mut form.receivers[0].command,
                                "e.g. ssh prod-host deploy",
                                false,
                                form.field_errors.receiver.is_some(),
                            );
                            if is_multi_secret {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "Receives all {secret_count} secrets"
                                        ))
                                        .font(font_body_sm())
                                        .color(p.on_surface_variant),
                                    );
                                    if ghost_button(ui, p, "Customize", !busy).clicked() {
                                        form.customize_bindings = !form.customize_bindings;
                                    }
                                });
                            }
                        } else {
                            let mut remove_rx = None;
                            for idx in 0..form.receivers.len() {
                                ui.horizontal(|ui| {
                                    let _ = text_field(
                                        ui,
                                        p,
                                        Id::new(("add_receiver_cmd", idx)),
                                        &mut form.receivers[idx].command,
                                        "e.g. ssh host deploy",
                                        false,
                                        false,
                                    );
                                    if ghost_button(ui, p, "Remove", !busy).clicked() {
                                        remove_rx = Some(idx);
                                    }
                                });
                            }
                            if let Some(rm) = remove_rx {
                                form.receivers.remove(rm);
                                if rm < form.receiver_bindings.len() {
                                    form.receiver_bindings.remove(rm);
                                }
                            }
                        }
                        field_error(ui, p, form.field_errors.receiver.as_deref());

                        ui.add_space(SPACE_XS);
                        field_label(ui, p, "Note (optional)");
                        let _ = sensitive_text_field(
                            ui,
                            p,
                            Id::new("add_entry_note"),
                            &mut form.note,
                            &mut show_note,
                            "Stored inside the encrypted entry",
                            false,
                            form.field_errors.note.is_some(),
                        );
                        field_error(ui, p, form.field_errors.note.as_deref());

                        ui.add_space(SPACE_XS);
                        ui.horizontal(|ui| {
                            if ghost_button(ui, p, "+ Add secret", !busy).clicked() {
                                form.extra_secrets.push(SecretDraft::default());
                            }
                            ui.add_space(SPACE_XS);
                            if ghost_button(ui, p, "+ Add receiver", !busy).clicked() {
                                if form.receivers.is_empty() && !form.receiver.trim().is_empty() {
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
                        });
                    }

                    ui.add_space(SPACE_XS);
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if primary_button(ui, p, "Continue", !busy).clicked() {
                                action = ModalAction::Continue;
                            }
                            if secondary_button(ui, p, "Cancel", !busy).clicked() {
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
                            if secondary_button(ui, p, "Back", !busy).clicked() {
                                action = ModalAction::Back;
                            }
                            if ghost_button(ui, p, "Cancel", !busy).clicked() {
                                action = ModalAction::Close;
                            }
                        });
                    });
                }
            }
        },
    );

    store_note_reveal(ctx, note_reveal_id, show_note);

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

/// Render the 2-step Update Entry modal (`Form` -> `Pin`).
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

    let (step, title, subtitle, max_width) = match &state.active_dialog {
        ActiveDialog::UpdateEntry(form) => match form.step {
            DialogStep::Form => (
                DialogStep::Form,
                format!("Edit {}", form.entry_name),
                "Step 1 of 2 · Update metadata, receivers, or rotate secret".to_owned(),
                MODAL_DEFAULT_WIDTH,
            ),
            DialogStep::Pin => (
                DialogStep::Pin,
                "Confirm with Vault PIN".to_owned(),
                format!("Step 2 of 2 · Re-encrypt '{}'", form.entry_name),
                MODAL_MIN_WIDTH,
            ),
        },
        _ => return,
    };

    let note_reveal_id = Id::new("update_entry_note_reveal");
    let mut show_note = read_note_reveal(ctx, note_reveal_id);
    let mut action = ModalAction::None;

    let outcome = modal_sheet(
        ctx,
        p,
        Id::new("modal_update_entry"),
        &title,
        &subtitle,
        max_width,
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

                    let two_col = ui.available_width() >= 400.0;
                    if two_col {
                        let col_w = (ui.available_width() - SPACE_MD) * 0.5;
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.set_width(col_w);
                                field_label(ui, p, "Description (optional)");
                                let desc_resp = text_field(
                                    ui,
                                    p,
                                    Id::new("update_entry_description"),
                                    &mut form.description,
                                    "Short purpose summary",
                                    false,
                                    form.field_errors.description.is_some(),
                                );
                                if *dialog_focus_armed {
                                    desc_resp.request_focus();
                                    *dialog_focus_armed = false;
                                }
                                field_error(ui, p, form.field_errors.description.as_deref());
                            });
                            ui.add_space(SPACE_MD);
                            ui.vertical(|ui| {
                                ui.set_width(col_w);
                                field_label(ui, p, "Tags (optional)");
                                let _ = text_field(
                                    ui,
                                    p,
                                    Id::new("update_entry_tags"),
                                    &mut form.tags_csv,
                                    "Comma-separated tags (e.g. prod, ci)",
                                    false,
                                    form.field_errors.tags.is_some(),
                                );
                                field_error(ui, p, form.field_errors.tags.as_deref());
                            });
                        });
                    } else {
                        field_label(ui, p, "Description (optional)");
                        let desc_resp = text_field(
                            ui,
                            p,
                            Id::new("update_entry_description"),
                            &mut form.description,
                            "Short purpose summary",
                            false,
                            form.field_errors.description.is_some(),
                        );
                        if *dialog_focus_armed {
                            desc_resp.request_focus();
                            *dialog_focus_armed = false;
                        }
                        field_error(ui, p, form.field_errors.description.as_deref());
                        ui.add_space(SPACE_XS);

                        field_label(ui, p, "Tags (optional)");
                        let _ = text_field(
                            ui,
                            p,
                            Id::new("update_entry_tags"),
                            &mut form.tags_csv,
                            "Comma-separated tags (e.g. prod, ci)",
                            false,
                            form.field_errors.tags.is_some(),
                        );
                        field_error(ui, p, form.field_errors.tags.as_deref());
                    }
                    ui.add_space(SPACE_XS);

                    render_kind_selector(
                        ui,
                        p,
                        "update_entry",
                        &mut form.kind,
                        form.field_errors.kind.as_deref(),
                    );
                    ui.add_space(SPACE_SM);

                    field_label(ui, p, "Encrypted note");
                    let current_patch = form.resolved_note_patch();
                    ui.horizontal(|ui| {
                        if filter_chip(ui, p, "Keep", matches!(current_patch, FieldPatch::Keep))
                            .clicked()
                        {
                            form.note_patch = FieldPatch::Keep;
                            form.replace_note = false;
                        }
                        ui.add_space(SPACE_XS);
                        if filter_chip(
                            ui,
                            p,
                            "Replace",
                            matches!(current_patch, FieldPatch::Set(_)),
                        )
                        .clicked()
                        {
                            form.note_patch = FieldPatch::Set(form.note.clone());
                            form.replace_note = true;
                        }
                        ui.add_space(SPACE_XS);
                        if filter_chip(ui, p, "Clear", matches!(current_patch, FieldPatch::Clear))
                            .clicked()
                        {
                            form.note_patch = FieldPatch::Clear;
                            form.replace_note = false;
                        }
                    });
                    if matches!(form.resolved_note_patch(), FieldPatch::Set(_)) {
                        ui.add_space(SPACE_XS);
                        let _ = sensitive_text_field(
                            ui,
                            p,
                            Id::new("update_entry_note"),
                            &mut form.note,
                            &mut show_note,
                            "Enter replacement encrypted note",
                            false,
                            form.field_errors.note.is_some(),
                        );
                        form.note_patch = FieldPatch::Set(form.note.clone());
                        field_error(ui, p, form.field_errors.note.as_deref());
                    } else if matches!(form.resolved_note_patch(), FieldPatch::Clear) {
                        ui.label(
                            RichText::new("Existing encrypted note will be cleared on save.")
                                .font(font_body_sm())
                                .color(p.on_surface_variant),
                        );
                    }
                    ui.add_space(SPACE_SM);

                    let summary = format_update_delivery_summary(
                        form.receivers.len(),
                        form.replace_secret,
                        form.replace_note,
                    );
                    let mut receivers_changed = false;
                    disclosure_card(
                        ui,
                        p,
                        Id::new("update_entry_delivery_card"),
                        Icon::Receiver,
                        "Delivery (receivers) & rotation",
                        &summary,
                        &mut form.delivery_section_open,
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

                            ui.add_space(SPACE_MD);
                            ui.checkbox(
                                &mut form.replace_secret,
                                RichText::new("Replace secret value")
                                    .font(font_body_md())
                                    .color(p.on_surface),
                            );
                            if form.replace_secret {
                                ui.add_space(SPACE_XS);
                                let _ = sensitive_text_field(
                                    ui,
                                    p,
                                    Id::new("update_entry_secret"),
                                    &mut form.secret,
                                    &mut form.secret_revealed,
                                    "Enter replacement secret value",
                                    false,
                                    form.field_errors.secret.is_some(),
                                );
                                field_error(ui, p, form.field_errors.secret.as_deref());
                            }


                        },
                    );
                    if receivers_changed {
                        form.replace_receiver = true;
                        form.sync_receiver_mode();
                    }

                    ui.add_space(SPACE_XS);
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if primary_button(ui, p, "Continue", !busy).clicked() {
                                action = ModalAction::Continue;
                            }
                            if secondary_button(ui, p, "Cancel", !busy).clicked() {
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
                            if secondary_button(ui, p, "Back", !busy).clicked() {
                                action = ModalAction::Back;
                            }
                            if ghost_button(ui, p, "Cancel", !busy).clicked() {
                                action = ModalAction::Close;
                            }
                        });
                    });
                }
            }
        },
    );

    store_note_reveal(ctx, note_reveal_id, show_note);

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

/// Render the 2-step Remove Entry modal (`Form` confirmation -> `Pin` deletion).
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
                "Step 1 of 2 · Confirm permanent deletion".to_owned(),
            ),
            DialogStep::Pin => (
                DialogStep::Pin,
                format!("Delete {entry_name}"),
                "Step 2 of 2 · Enter vault PIN to delete permanently".to_owned(),
            ),
        },
        _ => return,
    };

    let mut action = ModalAction::None;

    let outcome = modal_sheet(
        ctx,
        p,
        Id::new("modal_remove_entry"),
        &title,
        &subtitle,
        MODAL_MIN_WIDTH,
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
                        "This permanently removes the encrypted secret and metadata from disk.",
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
                            if secondary_button(ui, p, "Cancel", !busy).clicked() {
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
                            if secondary_button(ui, p, "Back", !busy).clicked() {
                                action = ModalAction::Back;
                            }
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

/// Render the Change Vault PIN (Repin) modal.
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
        "Re-encrypt 1 vault entry atomically under a new PIN".to_owned()
    } else {
        format!("Re-encrypt {entry_count} vault entries atomically under a new PIN")
    };

    let mut action = ModalAction::None;

    let outcome = modal_sheet(
        ctx,
        p,
        Id::new("modal_repin"),
        "Change vault PIN",
        &subtitle,
        MODAL_MIN_WIDTH,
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
            ui.add_space(SPACE_XS);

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
            ui.add_space(SPACE_XS);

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
                ui.add_space(SPACE_XS);
                alert_banner(ui, p, AlertTone::Error, err);
            }

            if busy {
                render_busy_progress(ui, p, &busy_msg);
            }

            ui.add_space(SPACE_XS);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if primary_button(ui, p, "Update PIN", !busy).clicked() {
                        action = ModalAction::Submit;
                    }
                    if secondary_button(ui, p, "Cancel", !busy).clicked() {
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
                format!("receiver-{}", rx_idx + 1)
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
