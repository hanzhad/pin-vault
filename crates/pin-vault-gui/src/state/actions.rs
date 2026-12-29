use std::time::Instant;

use pin_vault_core::{CoreError, PinBuffer};

use crate::errors::friendly_error_message;

use super::{
    validate_add_entry_form, validate_update_entry_form, ActiveDialog, DialogStep,
    DialogWorkerKind, LogonDeliveryStatus, StatusBanner, VaultUiState, ViewedSecretState,
    MIN_NEW_PIN_CHARS,
};

impl VaultUiState {
    pub fn is_dialog_busy(&self) -> bool {
        self.dialog_worker.is_some()
    }

    pub fn dialog_busy_message(&self) -> Option<&str> {
        self.dialog_busy_message.as_deref()
    }

    /// Start a non-blocking add-entry worker from Step 2 of `AddEntry`.
    pub fn start_add_entry_async(&mut self, ctx: Option<eframe::egui::Context>) -> bool {
        use crate::worker::{spawn_add_entry, AddEntryRequest};
        let Some(outer) = self.async_outer.clone() else {
            return false;
        };
        if self.dialog_worker.is_some() {
            return true;
        }
        self.dialog_pin_revealed = false;
        let prepared = match &mut self.active_dialog {
            ActiveDialog::AddEntry(form) => {
                form.error = None;
                if form.step != DialogStep::Pin {
                    Err(CoreError::InvalidInput("complete entry fields before submitting PIN".into()))
                } else {
                    let pin_text = std::mem::take(&mut form.pin);
                    let confirm_text = std::mem::take(&mut form.confirm_pin);
                    validate_add_entry_form(&self.vault_dir, form).map(|v| (v, pin_text, confirm_text))
                }
            }
            _ => return false,
        };
        let (validated, pin_text, confirm_text) = match prepared {
            Ok(v) => v,
            Err(err) => {
                self.record_add_error(&err);
                return false;
            }
        };
        let pin = PinBuffer::from_string((*pin_text).clone());
        let confirm = PinBuffer::from_string((*confirm_text).clone());
        drop(pin_text);
        drop(confirm_text);
        let existing_names: Vec<String> = self.entries.iter().map(|e| e.name.clone()).collect();
        let pin_check = if pin.is_empty() {
            Err(CoreError::AuthFailed("no PIN given".into()))
        } else if existing_names.is_empty() {
            match pin.char_count() {
                Ok(n) if n < MIN_NEW_PIN_CHARS => Err(CoreError::InvalidInput(format!(
                    "PIN must be at least {MIN_NEW_PIN_CHARS} characters"
                ))),
                Err(e) => Err(e),
                Ok(_) if pin != confirm => Err(CoreError::InvalidInput("PIN confirmation does not match".into())),
                Ok(_) => Ok(()),
            }
        } else {
            Ok(())
        };
        if let Err(err) = pin_check {
            self.record_add_error(&err);
            return false;
        }
        let name = validated.name.clone();
        self.dialog_worker_kind = Some(DialogWorkerKind::Add { name: name.clone() });
        self.dialog_busy_message = Some(format!("Encrypting {name}..."));
        self.dialog_worker = Some(spawn_add_entry(
            AddEntryRequest {
                vault_dir: self.vault_dir.clone(),
                name,
                pin,
                existing_names,
                receivers: validated.receivers,
                secret: validated.secret,
                note: validated.note,
                meta: validated.meta,
                v3_record: validated.v3_record,
            },
            outer,
            ctx,
        ));
        true
    }

    /// Start a non-blocking update-entry worker from Step 2 of `UpdateEntry`.
    pub fn start_update_entry_async(&mut self, ctx: Option<eframe::egui::Context>) -> bool {
        use crate::worker::{spawn_update_entry, UpdateEntryRequest};
        let Some(outer) = self.async_outer.clone() else {
            return false;
        };
        if self.dialog_worker.is_some() {
            return true;
        }
        self.dialog_pin_revealed = false;
        let prepared = match &mut self.active_dialog {
            ActiveDialog::UpdateEntry(form) => {
                form.error = None;
                if form.step != DialogStep::Pin {
                    Err(CoreError::InvalidInput("complete entry fields before submitting PIN".into()))
                } else {
                    let pin_text = std::mem::take(&mut form.pin);
                    validate_update_entry_form(form).map(|v| (v, pin_text))
                }
            }
            _ => return false,
        };
        let (validated, pin_text) = match prepared {
            Ok(v) => v,
            Err(err) => {
                self.record_update_error(&err);
                return false;
            }
        };
        if pin_text.is_empty() {
            self.record_update_error(&CoreError::AuthFailed("no PIN given".into()));
            return false;
        }
        let pin = PinBuffer::from_string((*pin_text).clone());
        drop(pin_text);
        let name = validated.entry_name.clone();
        self.dialog_worker_kind = Some(DialogWorkerKind::Update { name: name.clone() });
        self.dialog_busy_message = Some(format!("Updating {name}..."));
        self.dialog_worker = Some(spawn_update_entry(
            UpdateEntryRequest {
                vault_dir: self.vault_dir.clone(),
                entry_name: validated.entry_name,
                pin,
                new_secret: validated.new_secret,
                login_creds: validated.login_creds,
                new_receivers: validated.new_receivers,
                replace_note: validated.replace_note,
                note: validated.note,
                kind: validated.kind,
                description: validated.description,
                tags: validated.tags,
                expects: validated.expects,
                receiver_target: validated.receiver_target,
                existing_meta: self.entry_meta.get(&name).cloned(),
            },
            outer,
            ctx,
        ));
        true
    }

    fn record_add_error(&mut self, err: &CoreError) {
        let msg = friendly_error_message(err);
        if let ActiveDialog::AddEntry(ref mut form) = self.active_dialog {
            form.clear_pins();
            form.reset_reveal_flags();
            form.error = Some(msg.clone());
            if form.step == DialogStep::Pin {
                if msg.contains("confirmation") {
                    form.field_errors.confirm_pin = Some(msg);
                } else {
                    form.field_errors.pin = Some(msg);
                }
            }
        }
    }

    fn record_update_error(&mut self, err: &CoreError) {
        let msg = friendly_error_message(err);
        if let ActiveDialog::UpdateEntry(ref mut form) = self.active_dialog {
            form.clear_pins();
            form.reset_reveal_flags();
            form.error = Some(msg.clone());
            if form.step == DialogStep::Pin {
                form.field_errors.pin = Some(msg);
            }
        }
    }

    /// Start a non-blocking reveal worker for `ViewSecretPrompt`.
    pub fn start_reveal_async(&mut self, ctx: Option<eframe::egui::Context>) -> bool {
        use crate::worker::spawn_reveal_entry;
        let Some(outer) = self.async_outer.clone() else { return false; };
        if self.dialog_worker.is_some() { return true; }
        self.dialog_pin_revealed = false;
        let (entry_name, pin_text) = match &mut self.active_dialog {
            ActiveDialog::ViewSecretPrompt { entry_name, pin, error } => {
                *error = None;
                (entry_name.clone(), std::mem::take(pin))
            }
            _ => return false,
        };
        if pin_text.is_empty() {
            if let ActiveDialog::ViewSecretPrompt { error, .. } = &mut self.active_dialog {
                *error = Some("Enter a PIN.".into());
            }
            return false;
        }
        let pin = PinBuffer::from_string((*pin_text).clone());
        drop(pin_text);
        self.dialog_worker_kind = Some(DialogWorkerKind::Reveal { name: entry_name.clone() });
        self.dialog_busy_message = Some(format!("Decrypting {entry_name}..."));
        self.dialog_worker = Some(spawn_reveal_entry(self.vault_dir.clone(), entry_name, pin, outer, ctx));
        true
    }

    /// Start a non-blocking reveal worker to unlock only the note inside `UpdateEntry`.
    pub fn start_unlock_edit_note_async(&mut self, ctx: Option<eframe::egui::Context>) -> bool {
        use crate::worker::spawn_reveal_entry;
        let Some(outer) = self.async_outer.clone() else { return false; };
        if self.dialog_worker.is_some() { return true; }
        let (entry_name, pin_text) = match &mut self.active_dialog {
            ActiveDialog::UpdateEntry(form) => {
                form.note_unlock_error = None;
                form.note_unlock_pin_revealed = false;
                (form.entry_name.clone(), std::mem::take(&mut form.note_unlock_pin))
            }
            _ => return false,
        };
        if pin_text.is_empty() {
            if let ActiveDialog::UpdateEntry(ref mut form) = self.active_dialog { form.fail_note_unlock("Enter a PIN.".into()); }
            return false;
        }
        let pin = PinBuffer::from_string((*pin_text).clone());
        drop(pin_text);
        self.dialog_worker_kind = Some(DialogWorkerKind::UnlockEditNote { name: entry_name.clone() });
        self.dialog_busy_message = Some(format!("Unlocking note for {entry_name}..."));
        self.dialog_worker = Some(spawn_reveal_entry(self.vault_dir.clone(), entry_name, pin, outer, ctx));
        true
    }

    /// Start a non-blocking delete worker for `RemoveEntry` Step 2.
    pub fn start_delete_async(&mut self, ctx: Option<eframe::egui::Context>) -> bool {
        use crate::worker::spawn_delete_entry;
        let Some(outer) = self.async_outer.clone() else { return false; };
        if self.dialog_worker.is_some() { return true; }
        self.dialog_pin_revealed = false;
        let (entry_name, pin_text) = match &mut self.active_dialog {
            ActiveDialog::RemoveEntry { entry_name, step, pin, confirmed, error } => {
                *error = None;
                if !*confirmed {
                    *error = Some("Check confirmation before removing this entry.".into());
                    return false;
                }
                if *step != DialogStep::Pin {
                    *step = DialogStep::Pin;
                }
                (entry_name.clone(), std::mem::take(pin))
            }
            _ => return false,
        };
        if pin_text.is_empty() {
            if let ActiveDialog::RemoveEntry { error, .. } = &mut self.active_dialog {
                *error = Some("Enter a PIN.".into());
            }
            return false;
        }
        let pin = PinBuffer::from_string((*pin_text).clone());
        drop(pin_text);
        self.dialog_worker_kind = Some(DialogWorkerKind::Delete { name: entry_name.clone() });
        self.dialog_busy_message = Some(format!("Deleting {entry_name}..."));
        self.dialog_worker = Some(spawn_delete_entry(self.vault_dir.clone(), entry_name, pin, outer, ctx));
        true
    }

    /// Start a non-blocking atomic repin worker for `Repin`.
    pub fn start_repin_async(&mut self, ctx: Option<eframe::egui::Context>) -> bool {
        use crate::worker::spawn_repin_all;
        let Some(outer) = self.async_outer.clone() else { return false; };
        if self.dialog_worker.is_some() { return true; }
        self.dialog_pin_revealed = false;
        let (old_text, new_text, confirm_text) = match &mut self.active_dialog {
            ActiveDialog::Repin { old_pin, new_pin, confirm_pin, error } => {
                *error = None;
                (std::mem::take(old_pin), std::mem::take(new_pin), std::mem::take(confirm_pin))
            }
            _ => return false,
        };
        let old_pin = PinBuffer::from_string((*old_text).clone());
        let new_pin = PinBuffer::from_string((*new_text).clone());
        let confirm = PinBuffer::from_string((*confirm_text).clone());
        drop(old_text);
        drop(new_text);
        drop(confirm_text);
        let err_msg = if old_pin.is_empty() {
            Some("Enter the current vault PIN.".to_string())
        } else if new_pin.char_count().unwrap_or(0) < MIN_NEW_PIN_CHARS {
            Some(format!("New PIN must be at least {MIN_NEW_PIN_CHARS} characters."))
        } else if new_pin != confirm {
            Some("New PIN confirmation does not match.".to_string())
        } else {
            None
        };
        if let Some(msg) = err_msg {
            if let ActiveDialog::Repin { error, .. } = &mut self.active_dialog {
                *error = Some(msg);
            }
            return false;
        }
        self.dialog_worker_kind = Some(DialogWorkerKind::Repin);
        self.dialog_busy_message = Some("Re-encrypting vault entries...".into());
        self.dialog_worker = Some(spawn_repin_all(self.vault_dir.clone(), old_pin, new_pin, outer, ctx));
        true
    }

    /// Poll any active non-blocking dialog worker without blocking the UI thread.
    pub fn poll_dialog_worker(&mut self) {
        self.poll_dialog_worker_at(Instant::now());
    }

    /// Poll any active non-blocking dialog worker using the supplied timestamp.
    pub fn poll_dialog_worker_at(&mut self, now: Instant) {
        use crate::worker::{WorkerResult, WorkerUpdate};
        use pin_vault_core::delivery::DeliveryEvent;
        let updates = match self.dialog_worker.as_mut() {
            Some(handle) => handle.poll(),
            None => return,
        };
        let mut finished = None;
        for upd in updates {
            match upd {
                WorkerUpdate::Progress { message, .. } => {
                    self.dialog_busy_message = Some(message);
                }
                WorkerUpdate::Delivery(ev) => match ev {
                    DeliveryEvent::Started { entry, target, .. } => {
                        let lbl = if target.is_empty() { entry } else { format!("{entry} · {target}") };
                        self.unlock_live.upsert_status(lbl, LogonDeliveryStatus::Delivering);
                    }
                    DeliveryEvent::Output(chunk) => {
                        self.unlock_live.output.push_chunk(&chunk);
                    }
                    DeliveryEvent::OutputTruncated { .. } => {}
                    DeliveryEvent::Finished { entry, target, result } => {
                        let lbl = if target.is_empty() { entry } else { format!("{entry} · {target}") };
                        let st = match result {
                            Ok(()) => LogonDeliveryStatus::Delivered,
                            Err(e) => LogonDeliveryStatus::Failed(e.to_string()),
                        };
                        self.unlock_live.upsert_status(lbl, st);
                    }
                },
                WorkerUpdate::Finished(res) => finished = Some(res),
            }
        }
        let disconnected = self.dialog_worker.as_ref().is_some_and(|h| !h.is_running());
        if finished.is_none() && !disconnected {
            return;
        }
        self.dialog_worker = None;
        self.dialog_busy_message = None;
        let kind = self.dialog_worker_kind.take();
        match (kind, finished) {
            (Some(DialogWorkerKind::Add { name }), Some(WorkerResult::Save(Ok(())))) => {
                self.close_dialog();
                let _ = self.refresh();
                self.selected_entry = Some(name.clone());
                self.status_banner = Some(StatusBanner::success(format!("Added entry '{name}'.")));
            }
            (Some(DialogWorkerKind::Add { .. }), Some(WorkerResult::Save(Err(err)))) => self.record_add_error(&err),
            (Some(DialogWorkerKind::Update { name }), Some(WorkerResult::Save(Ok(())))) => {
                self.close_dialog();
                let _ = self.refresh();
                self.selected_entry = Some(name.clone());
                self.status_banner = Some(StatusBanner::success(format!("Updated entry '{name}'.")));
            }
            (Some(DialogWorkerKind::Update { .. }), Some(WorkerResult::Save(Err(err)))) => self.record_update_error(&err),
            (Some(DialogWorkerKind::Unlock), Some(WorkerResult::Unlock(Ok(batch)))) => {
                self.unlock_live.output_expanded = batch.has_failures();
                self.unlock_live.summary = Some(batch);
            }
            (Some(DialogWorkerKind::Unlock), Some(WorkerResult::Unlock(Err(err)))) => {
                let msg = friendly_error_message(&err);
                if let ActiveDialog::Unlock { error, .. } = &mut self.active_dialog {
                    *error = Some(msg);
                }
            }
            (Some(DialogWorkerKind::Reveal { name }), Some(WorkerResult::Reveal(Ok(rec)))) => {
                self.clear_viewed_secret();
                self.viewed_secret = Some(ViewedSecretState::from_v3_record(name.clone(), rec, now));
                self.close_dialog();
                self.status_banner = Some(StatusBanner::info(format!("Decrypted '{name}' (masked). Auto-clears in 30 seconds.")));
            }
            (Some(DialogWorkerKind::Reveal { .. }), Some(WorkerResult::Reveal(Err(err)))) => {
                let msg = friendly_error_message(&err);
                if let ActiveDialog::ViewSecretPrompt { error, .. } = &mut self.active_dialog {
                    *error = Some(msg);
                }
            }
            (Some(DialogWorkerKind::UnlockEditNote { name }), Some(WorkerResult::Reveal(Ok(rec)))) => {
                if let ActiveDialog::UpdateEntry(ref mut form) = self.active_dialog {
                    if form.entry_name == name {
                        match super::extract_edit_note_from_record(rec, form.is_note_entry) {
                            Ok(note) => form.complete_note_unlock(note),
                            Err(err) => form.fail_note_unlock(friendly_error_message(&err)),
                        }
                    }
                }
            }
            (Some(DialogWorkerKind::UnlockEditNote { name }), Some(WorkerResult::Reveal(Err(err)))) => {
                let msg = friendly_error_message(&err);
                if let ActiveDialog::UpdateEntry(ref mut form) = self.active_dialog {
                    if form.entry_name == name {
                        form.fail_note_unlock(msg);
                    }
                }
            }
            (Some(DialogWorkerKind::Delete { name }), Some(WorkerResult::Delete(Ok(())))) => {
                if self.viewed_secret.as_ref().is_some_and(|v| v.entry_name == name) {
                    self.clear_viewed_secret();
                }
                self.close_dialog();
                let _ = self.refresh();
                self.status_banner = Some(StatusBanner::success(format!("Removed entry '{name}'.")));
            }
            (Some(DialogWorkerKind::Delete { .. }), Some(WorkerResult::Delete(Err(err)))) => {
                let msg = friendly_error_message(&err);
                if let ActiveDialog::RemoveEntry { error, .. } = &mut self.active_dialog {
                    *error = Some(msg);
                }
            }
            (Some(DialogWorkerKind::Repin), Some(WorkerResult::Repin(Ok(count)))) => {
                self.close_dialog();
                let _ = self.refresh();
                self.status_banner = Some(StatusBanner::success(format!("Re-encrypted {count} entry(s) with the new PIN.")));
            }
            (Some(DialogWorkerKind::Repin), Some(WorkerResult::Repin(Err(err)))) => {
                let msg = friendly_error_message(&err);
                if let ActiveDialog::Repin { error, .. } = &mut self.active_dialog {
                    *error = Some(msg);
                }
            }
            _ => {}
        }
    }
}
