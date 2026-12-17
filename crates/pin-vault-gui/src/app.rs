use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;
use pin_vault_core::DefaultOuterLayer;
use zeroize::Zeroizing;

use crate::state::{
    ActiveDialog, BannerKind, CoreSecretDeliverer, DialogStep, EntryUnlockOutcome, LogonPhase,
    LogonState, PinPromptState, UnlockScope, VaultUiState,
};

/// Render a single-line `TextEdit` and clear its undo buffer on every frame.
fn show_sensitive_singleline(
    ui: &mut egui::Ui,
    id: egui::Id,
    buf: &mut String,
    hint: &str,
    auto_focus: bool,
    password: bool,
) -> egui::Response {
    let mut output = egui::TextEdit::singleline(buf)
        .id(id)
        .password(password)
        .hint_text(hint)
        .desired_width(f32::INFINITY)
        .show(ui);
    output.state.clear_undoer();
    output.state.store(ui.ctx(), id);
    if auto_focus {
        output.response.request_focus();
    }
    output.response
}

/// Remove stored `TextEditState` entries and stop active IME/text input.
pub fn clear_egui_sensitive_memory(ctx: &egui::Context) {
    ctx.memory_mut(|mem| {
        mem.data
            .remove_by_type::<egui::widgets::text_edit::TextEditState>();
        mem.stop_text_input();
    });
}

fn close_with_clipboard_wipe(
    ctx: &egui::Context,
    needs_wipe: bool,
    closing_after_wipe: &mut bool,
) {
    clear_egui_sensitive_memory(ctx);
    if needs_wipe && !*closing_after_wipe {
        ctx.copy_text(String::new());
        *closing_after_wipe = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        ctx.request_repaint();
    } else {
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

/// `eframe::App` wrapper for Mode 1 (Full Desktop Vault Manager).
pub struct ManagerApp {
    state: VaultUiState,
    outer: DefaultOuterLayer,
    deliverer: CoreSecretDeliverer,
    egui_ctx: Option<egui::Context>,
    exit_code: Arc<Mutex<i32>>,
    closing_after_wipe: bool,
    dialog_focus_armed: bool,
}

impl ManagerApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        state: VaultUiState,
        exit_code: Arc<Mutex<i32>>,
    ) -> Self {
        Self {
            state,
            outer: DefaultOuterLayer,
            deliverer: CoreSecretDeliverer,
            egui_ctx: Some(cc.egui_ctx.clone()),
            exit_code,
            closing_after_wipe: false,
            dialog_focus_armed: false,
        }
    }

    fn render_toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui.button("Unlock All").clicked() && !self.state.entries.is_empty() {
                self.state.open_unlock_dialog(UnlockScope::All);
                self.dialog_focus_armed = true;
            }
            if ui
                .add_enabled(
                    self.state.selected_entry.is_some(),
                    egui::Button::new("Unlock Selected"),
                )
                .clicked()
            {
                if let Some(name) = self.state.selected_entry.clone() {
                    self.state.open_unlock_dialog(UnlockScope::Selected(name));
                    self.dialog_focus_armed = true;
                }
            }
            if ui
                .add_enabled(
                    !self.state.entries.is_empty(),
                    egui::Button::new("Unlock by Tag"),
                )
                .clicked()
            {
                self.state.open_unlock_dialog(UnlockScope::ByTag);
                self.dialog_focus_armed = true;
            }
            ui.separator();
            if ui.button("Add Entry").clicked() {
                self.state.open_add_dialog();
                self.dialog_focus_armed = true;
            }
            if ui
                .add_enabled(
                    self.state.selected_entry.is_some(),
                    egui::Button::new("Update Entry"),
                )
                .clicked()
            {
                self.state.open_update_dialog();
                self.dialog_focus_armed = true;
            }
            if ui
                .add_enabled(
                    self.state.selected_entry.is_some(),
                    egui::Button::new("Remove Entry"),
                )
                .clicked()
            {
                self.state.open_remove_dialog();
                self.dialog_focus_armed = true;
            }
            ui.separator();
            if ui
                .add_enabled(
                    !self.state.entries.is_empty(),
                    egui::Button::new("Repin Vault"),
                )
                .clicked()
            {
                self.state.open_repin_dialog();
                self.dialog_focus_armed = true;
            }
            let legacy_count = self.state.legacy_count();
            let migrate_label = if legacy_count > 0 {
                format!("Migrate Legacy ({legacy_count})")
            } else {
                "Migrate Legacy".to_string()
            };
            if ui
                .add_enabled(legacy_count > 0, egui::Button::new(migrate_label))
                .clicked()
            {
                self.state.open_migrate_dialog();
                self.dialog_focus_armed = true;
            }
            ui.separator();
            if ui.button("Refresh").clicked() {
                if let Err(err) = self.state.refresh() {
                    self.state.status_banner = Some(crate::state::StatusBanner::error(err.to_string()));
                }
            }
        });
    }

    fn render_filters(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label("Search:");
            ui.add(
                egui::TextEdit::singleline(&mut self.state.search_text)
                    .hint_text("name, description, tag, target...")
                    .desired_width(220.0),
            );

            let tags = self.state.available_tags();
            let selected_tag_label = self
                .state
                .tag_filter
                .clone()
                .unwrap_or_else(|| "All tags".to_string());
            egui::ComboBox::from_id_salt("tag_filter_combo")
                .selected_text(selected_tag_label)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(self.state.tag_filter.is_none(), "All tags")
                        .clicked()
                    {
                        self.state.tag_filter = None;
                    }
                    for tag in tags {
                        let active = self.state.tag_filter.as_deref() == Some(tag.as_str());
                        if ui.selectable_label(active, &tag).clicked() {
                            self.state.tag_filter = Some(tag);
                        }
                    }
                });

            let kinds = self.state.available_kinds();
            let selected_kind_label = self
                .state
                .kind_filter
                .clone()
                .unwrap_or_else(|| "All kinds".to_string());
            egui::ComboBox::from_id_salt("kind_filter_combo")
                .selected_text(selected_kind_label)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(self.state.kind_filter.is_none(), "All kinds")
                        .clicked()
                    {
                        self.state.kind_filter = None;
                    }
                    for kind in kinds {
                        let active = self.state.kind_filter.as_deref() == Some(kind.as_str());
                        if ui.selectable_label(active, &kind).clicked() {
                            self.state.kind_filter = Some(kind);
                        }
                    }
                });

            if (self.state.tag_filter.is_some()
                || self.state.kind_filter.is_some()
                || !self.state.search_text.is_empty())
                && ui.button("Clear Filters").clicked()
            {
                self.state.search_text.clear();
                self.state.tag_filter = None;
                self.state.kind_filter = None;
            }
        });
    }

    fn render_entry_list(&mut self, ui: &mut egui::Ui) {
        let filtered: Vec<_> = self.state.filtered_entries().into_iter().cloned().collect();
        ui.heading(format!("Entries ({})", filtered.len()));
        ui.separator();

        if filtered.is_empty() {
            ui.label("No matching entries.");
            return;
        }

        egui::ScrollArea::vertical()
            .id_salt("entry_list_scroll")
            .show(ui, |ui| {
                for entry in filtered {
                    let is_selected = self.state.selected_entry.as_deref() == Some(entry.name.as_str());
                    let fmt_label = entry.format.as_deref().unwrap_or("unknown");
                    let recv_label = match entry.receiver_present {
                        Some(true) => "receiver",
                        Some(false) => "no-receiver",
                        None => "unknown-recv",
                    };
                    let mut subtitle = format!("{fmt_label} | {recv_label}");
                    if let Some(ref k) = entry.kind {
                        subtitle.push_str(&format!(" | {k}"));
                    }
                    if !entry.tags.is_empty() {
                        subtitle.push_str(&format!(" | [{}]", entry.tags.join(", ")));
                    }

                    let response = ui.selectable_label(
                        is_selected,
                        format!("{}\n  {}", entry.name, subtitle),
                    );
                    if response.clicked() {
                        self.state.select_entry(Some(entry.name.clone()));
                    }
                }
            });
    }

    fn render_detail_pane(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, now: Instant) {
        if let Some(info) = self.state.selected_entry_info().cloned() {
            ui.heading(&info.name);
            ui.separator();

            egui::Grid::new("entry_meta_grid")
                .num_columns(2)
                .spacing([12.0, 6.0])
                .show(ui, |ui| {
                    ui.strong("Format:");
                    ui.label(info.format.as_deref().unwrap_or("unknown"));
                    ui.end_row();

                    ui.strong("Receiver present:");
                    let recv = match info.receiver_present {
                        Some(true) => "Yes",
                        Some(false) => "No",
                        None => "Unknown",
                    };
                    ui.label(recv);
                    ui.end_row();

                    ui.strong("Receiver target:");
                    ui.label(info.receiver_target.as_deref().unwrap_or("-"));
                    ui.end_row();

                    ui.strong("Receiver command:");
                    if let Some(ref cmd) = info.receiver_command {
                        ui.add(
                            egui::Label::new(egui::RichText::new(cmd).monospace())
                                .wrap()
                                .selectable(true),
                        );
                    } else {
                        ui.label("-");
                    }
                    ui.end_row();

                    ui.strong("Kind:");
                    ui.label(info.kind.as_deref().unwrap_or("-"));
                    ui.end_row();

                    ui.strong("Description:");
                    ui.label(info.description.as_deref().unwrap_or("-"));
                    ui.end_row();

                    ui.strong("Expects:");
                    ui.label(info.expects.as_deref().unwrap_or("-"));
                    ui.end_row();

                    ui.strong("Tags:");
                    if info.tags.is_empty() {
                        ui.label("-");
                    } else {
                        ui.label(info.tags.join(", "));
                    }
                    ui.end_row();
                });

            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button("View Secret").clicked() {
                    self.state.open_view_secret_prompt();
                    self.dialog_focus_armed = true;
                }
                if ui.button("Unlock Selected").clicked() {
                    self.state
                        .open_unlock_dialog(UnlockScope::Selected(info.name.clone()));
                    self.dialog_focus_armed = true;
                }
                if ui.button("Update").clicked() {
                    self.state.open_update_dialog();
                    self.dialog_focus_armed = true;
                }
                if ui.button("Remove").clicked() {
                    self.state.open_remove_dialog();
                    self.dialog_focus_armed = true;
                }
            });
        } else {
            ui.label("Select an entry to inspect its non-secret metadata.");
        }

        if let Some(ref view) = self.state.viewed_secret {
            let entry_name = view.entry_name.clone();
            let remaining = view.remaining_secs(now);
            let revealed = view.revealed;
            let secret_len = view.secret_len;
            let note_str = Zeroizing::new(view.note.as_str().to_string());
            let receiver_cmd = Zeroizing::new(view.receiver_command.as_str().to_string());
            let display_secret = if revealed {
                view.secret_utf8
                    .as_ref()
                    .map(|s| s.as_str().to_string())
                    .unwrap_or_else(|| format!("<binary secret: {secret_len} bytes>"))
            } else {
                format!("•••••••• ({secret_len} bytes)")
            };
            let can_copy = view.secret_utf8.is_some();

            ui.add_space(14.0);
            ui.separator();
            ui.heading(format!("Viewed Secret: {entry_name} (clears in {remaining}s)"));
            if receiver_cmd.is_empty() {
                ui.label("Receiver: none");
            } else {
                ui.horizontal_wrapped(|ui| {
                    ui.strong("Receiver:");
                    ui.add(
                        egui::Label::new(egui::RichText::new(receiver_cmd.as_str()).monospace())
                            .wrap()
                            .selectable(true),
                    );
                });
            }
            if !note_str.is_empty() {
                ui.label(format!("Note: {}", note_str.as_str()));
            }
            ui.add_space(4.0);
            ui.monospace(display_secret);
            ui.add_space(6.0);

            ui.horizontal(|ui| {
                let toggle_label = if revealed { "Hide" } else { "Reveal" };
                if ui.button(toggle_label).clicked() {
                    self.state.toggle_reveal_secret(now);
                }
                if ui
                    .add_enabled(can_copy, egui::Button::new("Copy Secret"))
                    .clicked()
                {
                    if let Some(text) = self.state.copy_viewed_secret(now) {
                        ctx.copy_text(text);
                    }
                }
                if ui.button("Clear Secret").clicked() {
                    self.state.clear_viewed_secret();
                }
            });
        }

        if let Some(ref report) = self.state.unlock_report {
            ui.add_space(14.0);
            ui.separator();
            ui.heading("Last Unlock Delivery Status");
            for item in &report.results {
                let status = match &item.outcome {
                    EntryUnlockOutcome::Delivered => "delivered".to_string(),
                    EntryUnlockOutcome::SkippedNoReceiver => "skipped (no receiver)".to_string(),
                    EntryUnlockOutcome::Failed(err) => format!("failed: {err}"),
                };
                ui.label(format!("{}: {status}", item.name));
            }
        }
    }

    fn render_active_dialog(&mut self, ctx: &egui::Context) {
        let take_focus = std::mem::take(&mut self.dialog_focus_armed);
        match self.state.active_dialog {
            ActiveDialog::None => (),
            ActiveDialog::Unlock { .. } => {
                let mut submit = false;
                let mut close = false;
                egui::Window::new("Unlock Entries")
                    .collapsible(false)
                    .resizable(false)
                    .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                    .show(ctx, |ui| {
                        if let ActiveDialog::Unlock {
                            ref scope,
                            ref mut tag_input,
                            ref mut pin,
                            ref error,
                        } = self.state.active_dialog
                        {
                            match scope {
                                UnlockScope::All => {
                                    ui.label("Unlock all entries in the vault.");
                                }
                                UnlockScope::Selected(name) => {
                                    ui.label(format!("Unlock entry '{name}'."));
                                }
                                UnlockScope::ByTag => {
                                    ui.label("Tag:");
                                    ui.text_edit_singleline(tag_input);
                                }
                            }
                            ui.label("PIN:");
                            let resp = show_sensitive_singleline(
                                ui,
                                egui::Id::new("unlock_pin_input"),
                                &mut *pin,
                                "Enter PIN",
                                take_focus,
                                true,
                            );
                            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                submit = true;
                            }
                            if let Some(err) = error {
                                ui.colored_label(egui::Color32::LIGHT_RED, err);
                            }
                            ui.horizontal(|ui| {
                                if ui.button("Unlock").clicked() {
                                    submit = true;
                                }
                                if ui.button("Cancel").clicked()
                                    || ui.input(|i| i.key_pressed(egui::Key::Escape))
                                {
                                    close = true;
                                }
                            });
                        }
                    });
                if submit {
                    let _ = self
                        .state
                        .submit_unlock_dialog(&self.outer, &self.deliverer);
                    clear_egui_sensitive_memory(ctx);
                } else if close {
                    self.state.close_dialog();
                    clear_egui_sensitive_memory(ctx);
                }
            }
            ActiveDialog::ViewSecretPrompt { .. } => {
                let mut submit = false;
                let mut close = false;
                egui::Window::new("View Secret")
                    .collapsible(false)
                    .resizable(false)
                    .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                    .show(ctx, |ui| {
                        if let ActiveDialog::ViewSecretPrompt {
                            ref entry_name,
                            ref mut pin,
                            ref error,
                        } = self.state.active_dialog
                        {
                            ui.label(format!("Enter PIN to decrypt '{entry_name}':"));
                            let resp = show_sensitive_singleline(
                                ui,
                                egui::Id::new("view_secret_pin_input"),
                                &mut *pin,
                                "Enter PIN",
                                take_focus,
                                true,
                            );
                            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                submit = true;
                            }
                            if let Some(err) = error {
                                ui.colored_label(egui::Color32::LIGHT_RED, err);
                            }
                            ui.horizontal(|ui| {
                                if ui.button("Decrypt").clicked() {
                                    submit = true;
                                }
                                if ui.button("Cancel").clicked()
                                    || ui.input(|i| i.key_pressed(egui::Key::Escape))
                                {
                                    close = true;
                                }
                            });
                        }
                    });
                if submit {
                    let _ = self
                        .state
                        .submit_view_secret_prompt(&self.outer, Instant::now());
                    clear_egui_sensitive_memory(ctx);
                } else if close {
                    self.state.close_dialog();
                    clear_egui_sensitive_memory(ctx);
                }
            }
            ActiveDialog::AddEntry(ref form) => match form.step {
                DialogStep::Form => {
                    let mut next = false;
                    let mut close = false;
                    egui::Window::new("Add Entry")
                        .collapsible(false)
                        .resizable(true)
                        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                        .show(ctx, |ui| {
                            if let ActiveDialog::AddEntry(ref mut form) = self.state.active_dialog {
                                egui::Grid::new("add_entry_grid")
                                    .num_columns(2)
                                    .spacing([8.0, 6.0])
                                    .show(ui, |ui| {
                                        ui.label("Name:");
                                        let name_resp = ui.text_edit_singleline(&mut form.name);
                                        if take_focus {
                                            name_resp.request_focus();
                                        }
                                        ui.end_row();

                                        ui.label("Secret:");
                                        show_sensitive_singleline(
                                            ui,
                                            egui::Id::new("add_secret_input"),
                                            &mut form.secret,
                                            "Secret value",
                                            false,
                                            true,
                                        );
                                        ui.end_row();

                                        ui.label("Receiver cmd:");
                                        ui.text_edit_singleline(&mut form.receiver);
                                        ui.end_row();

                                        ui.label("Note:");
                                        show_sensitive_singleline(
                                            ui,
                                            egui::Id::new("add_note_input"),
                                            &mut form.note,
                                            "Optional single-line note",
                                            false,
                                            false,
                                        );
                                        ui.end_row();

                                        ui.label("Kind:");
                                        ui.text_edit_singleline(&mut form.kind);
                                        ui.end_row();

                                        ui.label("Description:");
                                        ui.text_edit_singleline(&mut form.description);
                                        ui.end_row();

                                        ui.label("Tags (comma):");
                                        ui.text_edit_singleline(&mut form.tags_csv);
                                        ui.end_row();

                                        ui.label("Expects:");
                                        ui.text_edit_singleline(&mut form.expects);
                                        ui.end_row();

                                        ui.label("Receiver target:");
                                        ui.text_edit_singleline(&mut form.receiver_target);
                                        ui.end_row();
                                    });
                                if let Some(ref err) = form.error {
                                    ui.colored_label(egui::Color32::LIGHT_RED, err);
                                }
                                ui.horizontal(|ui| {
                                    if ui.button("Next").clicked() {
                                        next = true;
                                    }
                                    if ui.button("Cancel").clicked()
                                        || ui.input(|i| i.key_pressed(egui::Key::Escape))
                                    {
                                        close = true;
                                    }
                                });
                            }
                        });
                    if next {
                        if self.state.advance_add_entry().is_ok() {
                            clear_egui_sensitive_memory(ctx);
                            self.dialog_focus_armed = true;
                        }
                    } else if close {
                        self.state.close_dialog();
                        clear_egui_sensitive_memory(ctx);
                    }
                }
                DialogStep::Pin => {
                    let mut submit = false;
                    let mut back = false;
                    let mut close = false;
                    let is_empty_vault = self.state.entries.is_empty();
                    let title = if is_empty_vault {
                        "Set Vault PIN"
                    } else {
                        "Enter Vault PIN"
                    };
                    egui::Window::new(title)
                        .collapsible(false)
                        .resizable(false)
                        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                        .show(ctx, |ui| {
                            if let ActiveDialog::AddEntry(ref mut form) = self.state.active_dialog {
                                if is_empty_vault {
                                    ui.label(
                                        "Set a PIN to protect the entire vault (min 6 characters).",
                                    );
                                    ui.label("All entries in this vault share this PIN.");
                                } else {
                                    ui.label(format!(
                                        "Enter the vault PIN to save '{}'.",
                                        form.name.trim()
                                    ));
                                }
                                ui.add_space(6.0);
                                egui::Grid::new("add_pin_grid")
                                    .num_columns(2)
                                    .spacing([8.0, 6.0])
                                    .show(ui, |ui| {
                                        ui.label("Vault PIN:");
                                        let pin_resp = show_sensitive_singleline(
                                            ui,
                                            egui::Id::new("add_pin_input"),
                                            &mut form.pin,
                                            "Vault PIN",
                                            take_focus,
                                            true,
                                        );
                                        ui.end_row();

                                        if is_empty_vault {
                                            ui.label("Confirm PIN:");
                                            let confirm_resp = show_sensitive_singleline(
                                                ui,
                                                egui::Id::new("add_confirm_pin_input"),
                                                &mut form.confirm_pin,
                                                "Repeat vault PIN",
                                                false,
                                                true,
                                            );
                                            ui.end_row();
                                            if confirm_resp.lost_focus()
                                                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                            {
                                                submit = true;
                                            }
                                        } else if pin_resp.lost_focus()
                                            && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                        {
                                            submit = true;
                                        }
                                    });
                                if let Some(ref err) = form.error {
                                    ui.colored_label(egui::Color32::LIGHT_RED, err);
                                }
                                ui.horizontal(|ui| {
                                    if ui.button("Save").clicked() {
                                        submit = true;
                                    }
                                    if ui.button("Back").clicked() {
                                        back = true;
                                    }
                                    if ui.button("Cancel").clicked()
                                        || ui.input(|i| i.key_pressed(egui::Key::Escape))
                                    {
                                        close = true;
                                    }
                                });
                            }
                        });
                    if submit {
                        let res = self.state.submit_add_entry(&self.outer);
                        clear_egui_sensitive_memory(ctx);
                        if res.is_err() {
                            self.dialog_focus_armed = true;
                        }
                    } else if back {
                        self.state.back_add_entry();
                        clear_egui_sensitive_memory(ctx);
                        self.dialog_focus_armed = true;
                    } else if close {
                        self.state.close_dialog();
                        clear_egui_sensitive_memory(ctx);
                    }
                }
            },
            ActiveDialog::UpdateEntry(ref form) => match form.step {
                DialogStep::Form => {
                    let mut next = false;
                    let mut close = false;
                    egui::Window::new("Update Entry")
                        .collapsible(false)
                        .resizable(true)
                        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                        .show(ctx, |ui| {
                            if let ActiveDialog::UpdateEntry(ref mut form) =
                                self.state.active_dialog
                            {
                                ui.strong(format!("Entry: {}", form.entry_name));
                                ui.checkbox(&mut form.replace_secret, "Replace secret value");
                                if form.replace_secret {
                                    show_sensitive_singleline(
                                        ui,
                                        egui::Id::new("upd_secret_input"),
                                        &mut form.secret,
                                        "New secret value",
                                        false,
                                        true,
                                    );
                                }
                                ui.checkbox(&mut form.replace_receiver, "Replace receiver command");
                                if form.replace_receiver {
                                    ui.text_edit_singleline(&mut form.receiver);
                                }
                                ui.checkbox(&mut form.replace_note, "Replace note");
                                if form.replace_note {
                                    show_sensitive_singleline(
                                        ui,
                                        egui::Id::new("upd_note_input"),
                                        &mut form.note,
                                        "New single-line note (empty clears)",
                                        false,
                                        false,
                                    );
                                }

                                egui::Grid::new("upd_entry_grid")
                                    .num_columns(2)
                                    .spacing([8.0, 6.0])
                                    .show(ui, |ui| {
                                        ui.label("Kind:");
                                        let kind_resp = ui.text_edit_singleline(&mut form.kind);
                                        if take_focus {
                                            kind_resp.request_focus();
                                        }
                                        ui.end_row();

                                        ui.label("Description:");
                                        ui.text_edit_singleline(&mut form.description);
                                        ui.end_row();

                                        ui.label("Tags (comma):");
                                        ui.text_edit_singleline(&mut form.tags_csv);
                                        ui.end_row();

                                        ui.label("Expects:");
                                        ui.text_edit_singleline(&mut form.expects);
                                        ui.end_row();

                                        ui.label("Receiver target:");
                                        ui.text_edit_singleline(&mut form.receiver_target);
                                        ui.end_row();
                                    });
                                if let Some(ref err) = form.error {
                                    ui.colored_label(egui::Color32::LIGHT_RED, err);
                                }
                                ui.horizontal(|ui| {
                                    if ui.button("Next").clicked() {
                                        next = true;
                                    }
                                    if ui.button("Cancel").clicked()
                                        || ui.input(|i| i.key_pressed(egui::Key::Escape))
                                    {
                                        close = true;
                                    }
                                });
                            }
                        });
                    if next {
                        if self.state.advance_update_entry().is_ok() {
                            clear_egui_sensitive_memory(ctx);
                            self.dialog_focus_armed = true;
                        }
                    } else if close {
                        self.state.close_dialog();
                        clear_egui_sensitive_memory(ctx);
                    }
                }
                DialogStep::Pin => {
                    let mut submit = false;
                    let mut back = false;
                    let mut close = false;
                    egui::Window::new("Enter Vault PIN")
                        .collapsible(false)
                        .resizable(false)
                        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                        .show(ctx, |ui| {
                            if let ActiveDialog::UpdateEntry(ref mut form) =
                                self.state.active_dialog
                            {
                                ui.label(format!(
                                    "Enter the vault PIN to update '{}'.",
                                    form.entry_name
                                ));
                                ui.add_space(6.0);
                                ui.label("Vault PIN:");
                                let pin_resp = show_sensitive_singleline(
                                    ui,
                                    egui::Id::new("upd_pin_input"),
                                    &mut form.pin,
                                    "Vault PIN",
                                    take_focus,
                                    true,
                                );
                                if pin_resp.lost_focus()
                                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                {
                                    submit = true;
                                }
                                if let Some(ref err) = form.error {
                                    ui.colored_label(egui::Color32::LIGHT_RED, err);
                                }
                                ui.horizontal(|ui| {
                                    if ui.button("Update").clicked() {
                                        submit = true;
                                    }
                                    if ui.button("Back").clicked() {
                                        back = true;
                                    }
                                    if ui.button("Cancel").clicked()
                                        || ui.input(|i| i.key_pressed(egui::Key::Escape))
                                    {
                                        close = true;
                                    }
                                });
                            }
                        });
                    if submit {
                        let res = self.state.submit_update_entry(&self.outer);
                        clear_egui_sensitive_memory(ctx);
                        if res.is_err() {
                            self.dialog_focus_armed = true;
                        }
                    } else if back {
                        self.state.back_update_entry();
                        clear_egui_sensitive_memory(ctx);
                        self.dialog_focus_armed = true;
                    } else if close {
                        self.state.close_dialog();
                        clear_egui_sensitive_memory(ctx);
                    }
                }
            },
            ActiveDialog::RemoveEntry { step, .. } => match step {
                DialogStep::Form => {
                    let mut next = false;
                    let mut close = false;
                    egui::Window::new("Remove Entry")
                        .collapsible(false)
                        .resizable(false)
                        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                        .show(ctx, |ui| {
                            if let ActiveDialog::RemoveEntry {
                                ref entry_name,
                                ref mut confirmed,
                                ref error,
                                ..
                            } = self.state.active_dialog
                            {
                                ui.label(format!("Permanently remove '{entry_name}'?"));
                                ui.checkbox(
                                    confirmed,
                                    "I understand this deletes the encrypted entry",
                                );
                                if let Some(err) = error {
                                    ui.colored_label(egui::Color32::LIGHT_RED, err);
                                }
                                ui.horizontal(|ui| {
                                    if ui.button("Continue").clicked() {
                                        next = true;
                                    }
                                    if ui.button("Cancel").clicked()
                                        || ui.input(|i| i.key_pressed(egui::Key::Escape))
                                    {
                                        close = true;
                                    }
                                });
                            }
                        });
                    if next {
                        if self.state.advance_remove_entry().is_ok() {
                            clear_egui_sensitive_memory(ctx);
                            self.dialog_focus_armed = true;
                        }
                    } else if close {
                        self.state.close_dialog();
                        clear_egui_sensitive_memory(ctx);
                    }
                }
                DialogStep::Pin => {
                    let mut submit = false;
                    let mut back = false;
                    let mut close = false;
                    egui::Window::new("Enter Vault PIN")
                        .collapsible(false)
                        .resizable(false)
                        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                        .show(ctx, |ui| {
                            if let ActiveDialog::RemoveEntry {
                                ref entry_name,
                                ref mut pin,
                                ref error,
                                ..
                            } = self.state.active_dialog
                            {
                                ui.label(format!(
                                    "Enter the vault PIN to remove '{entry_name}'."
                                ));
                                ui.add_space(6.0);
                                ui.label("Vault PIN:");
                                let pin_resp = show_sensitive_singleline(
                                    ui,
                                    egui::Id::new("rm_pin_input"),
                                    &mut *pin,
                                    "Vault PIN",
                                    take_focus,
                                    true,
                                );
                                if pin_resp.lost_focus()
                                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                {
                                    submit = true;
                                }
                                if let Some(err) = error {
                                    ui.colored_label(egui::Color32::LIGHT_RED, err);
                                }
                                ui.horizontal(|ui| {
                                    if ui.button("Remove").clicked() {
                                        submit = true;
                                    }
                                    if ui.button("Back").clicked() {
                                        back = true;
                                    }
                                    if ui.button("Cancel").clicked()
                                        || ui.input(|i| i.key_pressed(egui::Key::Escape))
                                    {
                                        close = true;
                                    }
                                });
                            }
                        });
                    if submit {
                        let res = self.state.submit_remove_entry(&self.outer);
                        clear_egui_sensitive_memory(ctx);
                        if res.is_err() {
                            self.dialog_focus_armed = true;
                        }
                    } else if back {
                        self.state.back_remove_entry();
                        clear_egui_sensitive_memory(ctx);
                        self.dialog_focus_armed = true;
                    } else if close {
                        self.state.close_dialog();
                        clear_egui_sensitive_memory(ctx);
                    }
                }
            },
            ActiveDialog::Repin { .. } => {
                let mut submit = false;
                let mut close = false;
                egui::Window::new("Repin Vault")
                    .collapsible(false)
                    .resizable(false)
                    .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                    .show(ctx, |ui| {
                        if let ActiveDialog::Repin {
                            ref mut old_pin,
                            ref mut new_pin,
                            ref mut confirm_pin,
                            ref error,
                        } = self.state.active_dialog
                        {
                            ui.label("Current PIN:");
                            show_sensitive_singleline(
                                ui,
                                egui::Id::new("repin_old_input"),
                                &mut *old_pin,
                                "Current PIN",
                                take_focus,
                                true,
                            );
                            ui.label("New PIN (min 6 chars):");
                            show_sensitive_singleline(
                                ui,
                                egui::Id::new("repin_new_input"),
                                &mut *new_pin,
                                "New PIN",
                                false,
                                true,
                            );
                            ui.label("Confirm New PIN:");
                            show_sensitive_singleline(
                                ui,
                                egui::Id::new("repin_confirm_input"),
                                &mut *confirm_pin,
                                "Repeat new PIN",
                                false,
                                true,
                            );
                            if let Some(err) = error {
                                ui.colored_label(egui::Color32::LIGHT_RED, err);
                            }
                            ui.horizontal(|ui| {
                                if ui.button("Change PIN").clicked() {
                                    submit = true;
                                }
                                if ui.button("Cancel").clicked()
                                    || ui.input(|i| i.key_pressed(egui::Key::Escape))
                                {
                                    close = true;
                                }
                            });
                        }
                    });
                if submit {
                    let _ = self.state.submit_repin(&self.outer);
                    clear_egui_sensitive_memory(ctx);
                } else if close {
                    self.state.close_dialog();
                    clear_egui_sensitive_memory(ctx);
                }
            }
            ActiveDialog::Migrate { .. } => {
                let mut submit = false;
                let mut close = false;
                egui::Window::new("Migrate Legacy Entries")
                    .collapsible(false)
                    .resizable(false)
                    .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                    .show(ctx, |ui| {
                        if let ActiveDialog::Migrate {
                            ref mut pin,
                            ref error,
                        } = self.state.active_dialog
                        {
                            ui.label("Upgrade legacy pin-vault1/2/3 entries to pin-vault4.");
                            ui.label("PIN:");
                            let resp = show_sensitive_singleline(
                                ui,
                                egui::Id::new("migrate_pin_input"),
                                &mut *pin,
                                "Vault PIN",
                                take_focus,
                                true,
                            );
                            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                submit = true;
                            }
                            if let Some(err) = error {
                                ui.colored_label(egui::Color32::LIGHT_RED, err);
                            }
                            ui.horizontal(|ui| {
                                if ui.button("Migrate").clicked() {
                                    submit = true;
                                }
                                if ui.button("Cancel").clicked()
                                    || ui.input(|i| i.key_pressed(egui::Key::Escape))
                                {
                                    close = true;
                                }
                            });
                        }
                    });
                if submit {
                    let _ = self.state.submit_migrate(&self.outer);
                    clear_egui_sensitive_memory(ctx);
                } else if close {
                    self.state.close_dialog();
                    clear_egui_sensitive_memory(ctx);
                }
            }
        }
    }
}

impl eframe::App for ManagerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let now = Instant::now();
        self.state.tick(now);

        if self.state.take_clipboard_wipe_request() {
            ctx.copy_text(String::new());
        }

        if self.closing_after_wipe {
            clear_egui_sensitive_memory(ctx);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        if ctx.input(|i| i.viewport().close_requested()) {
            self.state.on_exit();
            let needs_wipe = self.state.take_clipboard_wipe_request();
            close_with_clipboard_wipe(ctx, needs_wipe, &mut self.closing_after_wipe);
            if self.closing_after_wipe {
                return;
            }
        }

        if self.state.has_active_timers() {
            ctx.request_repaint_after(Duration::from_secs(1));
        }

        egui::TopBottomPanel::top("manager_top").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.strong("pin-vault");
                ui.label(format!("Vault: {}", self.state.vault_dir.display()));
                ui.label(format!(
                    "| {} entries ({} legacy)",
                    self.state.entries.len(),
                    self.state.legacy_count()
                ));
            });
            ui.separator();
            self.render_toolbar(ui);
            ui.separator();
            self.render_filters(ui);
        });

        if let Some(ref banner) = self.state.status_banner {
            let color = match banner.kind {
                BannerKind::Info => egui::Color32::LIGHT_BLUE,
                BannerKind::Success => egui::Color32::LIGHT_GREEN,
                BannerKind::Error => egui::Color32::LIGHT_RED,
            };
            egui::TopBottomPanel::bottom("manager_status").show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.colored_label(color, &banner.message);
                });
            });
        }

        egui::SidePanel::left("manager_entry_list")
            .default_width(300.0)
            .resizable(true)
            .show(ctx, |ui| {
                self.render_entry_list(ui);
            });

        egui::CentralPanel::default().show(ctx, |ui| {
            self.render_detail_pane(ctx, ui, now);
        });

        self.render_active_dialog(ctx);
        *self.exit_code.lock().unwrap() = 0;
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.state.on_exit();
        if let Some(ref ctx) = self.egui_ctx {
            clear_egui_sensitive_memory(ctx);
            if self.state.take_clipboard_wipe_request() {
                ctx.copy_text(String::new());
            }
        }
    }
}

/// `eframe::App` wrapper for Mode 2 (`--prompt-pin`).
pub struct PromptPinApp {
    state: PinPromptState,
    egui_ctx: Option<egui::Context>,
    exit_code: Arc<Mutex<i32>>,
    focus_armed: bool,
}

impl PromptPinApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        state: PinPromptState,
        exit_code: Arc<Mutex<i32>>,
    ) -> Self {
        Self {
            state,
            egui_ctx: Some(cc.egui_ctx.clone()),
            exit_code,
            focus_armed: true,
        }
    }
}

impl eframe::App for PromptPinApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if ctx.input(|i| i.viewport().close_requested()) {
            self.state.cancel();
            clear_egui_sensitive_memory(ctx);
            *self.exit_code.lock().unwrap() = self.state.exit_code;
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading(&self.state.title);
            if let Some(count) = self.state.entries {
                ui.label(format!("Entries to unlock: {count}"));
            }
            ui.add_space(8.0);
            ui.label("Enter PIN:");

            let take_focus = std::mem::take(&mut self.focus_armed);
            let resp = show_sensitive_singleline(
                ui,
                egui::Id::new("prompt_pin_input"),
                &mut self.state.pin_input,
                "PIN",
                take_focus,
                true,
            );
            let enter_pressed =
                resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));

            if let Some(ref err) = self.state.error {
                ui.add_space(4.0);
                ui.colored_label(egui::Color32::LIGHT_RED, err);
            }

            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button("Unlock").clicked() || enter_pressed {
                    let mut stdout = std::io::stdout().lock();
                    self.state.submit(&mut stdout);
                    let _ = stdout.flush();
                    clear_egui_sensitive_memory(ctx);
                }
                if ui.button("Cancel").clicked()
                    || ui.input(|i| i.key_pressed(egui::Key::Escape))
                {
                    self.state.cancel();
                    clear_egui_sensitive_memory(ctx);
                }
            });
        });

        *self.exit_code.lock().unwrap() = self.state.exit_code;
        if self.state.should_close {
            clear_egui_sensitive_memory(ctx);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.state.on_exit();
        *self.exit_code.lock().unwrap() = self.state.exit_code;
        if let Some(ref ctx) = self.egui_ctx {
            clear_egui_sensitive_memory(ctx);
        }
    }
}

/// `eframe::App` wrapper for Mode 3 (`--unlock-on-logon`).
pub struct LogonUnlockApp {
    state: LogonState,
    outer: DefaultOuterLayer,
    deliverer: CoreSecretDeliverer,
    egui_ctx: Option<egui::Context>,
    exit_code: Arc<Mutex<i32>>,
    focus_armed: bool,
}

impl LogonUnlockApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        state: LogonState,
        exit_code: Arc<Mutex<i32>>,
    ) -> Self {
        Self {
            state,
            outer: DefaultOuterLayer,
            deliverer: CoreSecretDeliverer,
            egui_ctx: Some(cc.egui_ctx.clone()),
            exit_code,
            focus_armed: true,
        }
    }
}

impl eframe::App for LogonUnlockApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let now = Instant::now();
        self.state.tick(now);

        if ctx.input(|i| i.viewport().close_requested()) {
            self.state.dismiss_or_cancel();
            clear_egui_sensitive_memory(ctx);
        }

        egui::CentralPanel::default().show(ctx, |ui| match self.state.phase.clone() {
            LogonPhase::EmptyNotice { .. } => {
                ui.heading("pin-vault logon unlock");
                ui.add_space(8.0);
                ui.label("Vault is empty — nothing to unlock.");
                ui.add_space(10.0);
                if ui.button("Close").clicked()
                    || ui.input(|i| i.key_pressed(egui::Key::Escape))
                {
                    self.state.dismiss_or_cancel();
                }
                ctx.request_repaint_after(Duration::from_millis(200));
            }
            LogonPhase::PromptPin { error, .. } => {
                ui.heading("Unlock pin-vault");
                ui.label(format!(
                    "Unlocking {} entry(s).",
                    self.state.entries.len()
                ));
                ui.add_space(8.0);
                ui.label("Enter PIN:");
                let take_focus = std::mem::take(&mut self.focus_armed);
                let resp = show_sensitive_singleline(
                    ui,
                    egui::Id::new("logon_pin_input"),
                    &mut self.state.pin_input,
                    "PIN",
                    take_focus,
                    true,
                );
                let enter_pressed =
                    resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));

                if let Some(err) = error {
                    ui.add_space(4.0);
                    ui.colored_label(egui::Color32::LIGHT_RED, err);
                }

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button("Unlock").clicked() || enter_pressed {
                        self.state.submit_pin(&self.outer, &self.deliverer);
                        clear_egui_sensitive_memory(ctx);
                        self.focus_armed = true;
                    }
                    if ui.button("Cancel").clicked()
                        || ui.input(|i| i.key_pressed(egui::Key::Escape))
                    {
                        self.state.dismiss_or_cancel();
                        clear_egui_sensitive_memory(ctx);
                    }
                });
            }
            LogonPhase::Error { title, message, .. } => {
                ui.heading(title);
                ui.add_space(8.0);
                ui.colored_label(egui::Color32::LIGHT_RED, message);
                ui.add_space(12.0);
                if ui.button("Dismiss").clicked()
                    || ui.input(|i| i.key_pressed(egui::Key::Escape))
                {
                    self.state.dismiss_or_cancel();
                }
            }
            LogonPhase::Done => {
                ui.label("Unlocked.");
            }
        });

        *self.exit_code.lock().unwrap() = self.state.exit_code;
        if self.state.should_close {
            clear_egui_sensitive_memory(ctx);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.state.on_exit();
        *self.exit_code.lock().unwrap() = self.state.exit_code;
        if let Some(ref ctx) = self.egui_ctx {
            clear_egui_sensitive_memory(ctx);
        }
    }
}
