use pin_vault_core::meta::validate_tag;
use pin_vault_core::storage::decrypt_entry_record;
use pin_vault_core::{CoreError, OuterLayer, PinBuffer};
use zeroize::Zeroizing;

use crate::errors::friendly_error_message;

use super::{
    deliver_v3_receiver, ActiveDialog, CoreErrorExt, DialogWorkerKind, LogonDeliveryStatus,
    SecretDeliverer, StatusBanner, VaultUiState,
};

/// Outcome for one entry during an unlock batch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryUnlockOutcome {
    Delivered,
    SkippedNoReceiver,
    Failed(String),
}

/// Per-entry delivery result displayed after unlock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryUnlockStatus {
    pub name: String,
    pub outcome: EntryUnlockOutcome,
}

/// Summary of an unlock operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnlockReport {
    pub results: Vec<EntryUnlockStatus>,
}

impl UnlockReport {
    pub fn failure_count(&self) -> usize {
        self.results
            .iter()
            .filter(|r| matches!(r.outcome, EntryUnlockOutcome::Failed(_)))
            .count()
    }

    pub fn delivered_count(&self) -> usize {
        self.results
            .iter()
            .filter(|r| matches!(r.outcome, EntryUnlockOutcome::Delivered))
            .count()
    }

    pub fn skipped_count(&self) -> usize {
        self.results
            .iter()
            .filter(|r| matches!(r.outcome, EntryUnlockOutcome::SkippedNoReceiver))
            .count()
    }
}

/// Target scope for an unlock prompt in the desktop manager.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnlockScope {
    All,
    Selected(String),
    ByTag,
    ByTarget,
    EntryTarget { entry: String, target: String },
}

/// Live streaming state for the focused S4a/S4b Unlock modal.
pub struct DialogUnlockLive {
    pub statuses: Vec<(String, LogonDeliveryStatus)>,
    pub output: crate::worker::CapturedOutputBuffer,
    pub output_expanded: bool,
    pub output_filter: crate::kit::primitives::OutputFilter,
    pub summary: Option<crate::worker::UnlockBatchResult>,
    pub target_input: String,
}

impl Default for DialogUnlockLive {
    fn default() -> Self {
        Self {
            statuses: Vec::new(),
            output: crate::worker::CapturedOutputBuffer::new(),
            output_expanded: false,
            output_filter: crate::kit::primitives::OutputFilter::All,
            summary: None,
            target_input: String::new(),
        }
    }
}

impl DialogUnlockLive {
    pub fn clear(&mut self) {
        self.statuses.clear();
        self.output.clear();
        self.output_expanded = false;
        self.output_filter = crate::kit::primitives::OutputFilter::All;
        self.summary = None;
        self.target_input.clear();
    }

    pub fn upsert_status(&mut self, label: String, status: LogonDeliveryStatus) {
        if let Some(row) = self.statuses.iter_mut().find(|(l, _)| *l == label) {
            row.1 = status;
        } else {
            self.statuses.push((label, status));
        }
    }
}

struct ResolvedUnlockScope {
    entry_names: Vec<String>,
    targets: Vec<String>,
    tags: Vec<String>,
}

impl VaultUiState {
    fn resolve_unlock_scope(
        &self,
        scope: &UnlockScope,
        tag_input: &str,
        target_in: &str,
    ) -> Result<ResolvedUnlockScope, CoreError> {
        let (entry_names, targets, tags) = match scope {
            UnlockScope::All => (self.entries.iter().map(|e| e.name.clone()).collect(), Vec::new(), Vec::new()),
            UnlockScope::Selected(name) => (vec![name.clone()], Vec::new(), Vec::new()),
            UnlockScope::ByTag => {
                validate_tag(tag_input)?;
                let names = self.entries.iter().filter(|e| e.matches_tag(tag_input)).map(|e| e.name.clone()).collect();
                (names, Vec::new(), vec![tag_input.to_string()])
            }
            UnlockScope::ByTarget => {
                if target_in.is_empty() {
                    return Err(CoreError::InvalidInput("Enter a target name.".into()));
                }
                let names = self.entries.iter().filter(|e| e.receivers.iter().any(|r| r.target == target_in)).map(|e| e.name.clone()).collect();
                (names, vec![target_in.to_string()], Vec::new())
            }
            UnlockScope::EntryTarget { entry, target } => {
                if target.trim().is_empty() {
                    return Err(CoreError::InvalidInput("Enter a target name.".into()));
                }
                (vec![entry.clone()], vec![target.clone()], Vec::new())
            }
        };
        if entry_names.is_empty() {
            return Err(CoreError::NotFound("No matching entries to unlock.".into()));
        }
        Ok(ResolvedUnlockScope { entry_names, targets, tags })
    }

    /// Start a non-blocking unlock worker using `DeliveryOptions::gui()`.
    pub fn start_unlock_async(&mut self, ctx: Option<eframe::egui::Context>) -> bool {
        use crate::worker::{spawn_unlock_entries, UnlockRequest};
        use pin_vault_core::delivery::DeliveryOptions;
        let Some(outer) = self.async_outer.clone() else {
            return false;
        };
        if self.dialog_worker.is_some() {
            return true;
        }
        self.dialog_pin_revealed = false;
        let (scope, tag_input, pin_text) = match &mut self.active_dialog {
            ActiveDialog::Unlock { scope, tag_input, pin, error } => {
                *error = None;
                (scope.clone(), tag_input.trim().to_string(), std::mem::take(pin))
            }
            _ => return false,
        };
        if pin_text.is_empty() {
            if let ActiveDialog::Unlock { error, .. } = &mut self.active_dialog {
                *error = Some("Enter a PIN.".into());
            }
            return false;
        }
        let target_in = self.unlock_live.target_input.trim().to_string();
        let resolved = match self.resolve_unlock_scope(&scope, &tag_input, &target_in) {
            Ok(v) => v,
            Err(err) => {
                if let ActiveDialog::Unlock { error, .. } = &mut self.active_dialog {
                    *error = Some(friendly_error_message(&err));
                }
                return false;
            }
        };
        let pin = PinBuffer::from_string((*pin_text).clone());
        drop(pin_text);
        self.unlock_live.statuses.clear();
        self.unlock_live.output.clear();
        self.unlock_live.output_expanded = false;
        self.unlock_live.output_filter = crate::kit::primitives::OutputFilter::All;
        self.unlock_live.summary = None;
        self.dialog_worker_kind = Some(DialogWorkerKind::Unlock);
        self.dialog_busy_message = Some("Decrypting...".into());
        self.dialog_worker = Some(spawn_unlock_entries(
            UnlockRequest {
                vault_dir: self.vault_dir.clone(),
                entry_names: resolved.entry_names,
                pin,
                targets: resolved.targets,
                tags: resolved.tags,
                options: DeliveryOptions::gui(),
            },
            outer,
            ctx,
        ));
        true
    }

    /// Open the Unlock dialog for the requested scope.
    pub fn open_unlock_dialog(&mut self, scope: UnlockScope) {
        self.close_dialog();
        let default_tag = if matches!(scope, UnlockScope::ByTag) {
            self.tag_filter.clone().unwrap_or_default()
        } else {
            String::new()
        };
        self.active_dialog = ActiveDialog::Unlock {
            scope,
            tag_input: default_tag,
            pin: Zeroizing::new(String::new()),
            error: None,
        };
    }

    /// Submit the active Unlock dialog.
    pub fn submit_unlock_dialog(
        &mut self,
        outer: &dyn OuterLayer,
        deliverer: &dyn SecretDeliverer,
    ) -> Result<(), CoreError> {
        let (scope, tag_input, pin_text) = match &mut self.active_dialog {
            ActiveDialog::Unlock {
                scope,
                tag_input,
                pin,
                error,
            } => {
                *error = None;
                (scope.clone(), tag_input.trim().to_string(), std::mem::take(&mut *pin))
            }
            _ => return Ok(()),
        };

        if pin_text.is_empty() {
            self.dialog_pin_revealed = false;
            if let ActiveDialog::Unlock { error, .. } = &mut self.active_dialog {
                *error = Some("Enter a PIN.".into());
            }
            return Err(CoreError::AuthFailed("no PIN given".into()));
        }

        let target_in = self.unlock_live.target_input.trim().to_string();
        let resolved = match self.resolve_unlock_scope(&scope, &tag_input, &target_in) {
            Ok(v) => v,
            Err(err) => {
                self.dialog_pin_revealed = false;
                if let ActiveDialog::Unlock { error, .. } = &mut self.active_dialog {
                    *error = Some(friendly_error_message(&err));
                }
                return Err(err);
            }
        };

        let pin = PinBuffer::from_string((*pin_text).clone());
        drop(pin_text);

        let res = self.execute_unlock(
            &resolved.entry_names,
            &resolved.targets,
            &resolved.tags,
            &pin,
            outer,
            deliverer,
        );
        drop(pin);

        self.dialog_pin_revealed = false;
        match res {
            Ok(report) => {
                let failures = report.failure_count();
                let delivered = report.delivered_count();
                let skipped = report.skipped_count();
                self.unlock_report = Some(report);
                self.close_dialog();
                if failures > 0 {
                    self.status_banner = Some(StatusBanner::error(format!(
                        "Unlock completed with {failures} failure(s) ({delivered} delivered, {skipped} skipped)."
                    )));
                    Err(CoreError::ExecutionErrorSummary(failures))
                } else {
                    self.status_banner = Some(StatusBanner::success(format!(
                        "Unlocked {delivered} entry(s), skipped {skipped} without receiver."
                    )));
                    Ok(())
                }
            }
            Err(err) => {
                if let ActiveDialog::Unlock { error, .. } = &mut self.active_dialog {
                    *error = Some(friendly_error_message(&err));
                }
                Err(err)
            }
        }
    }

    fn execute_unlock(
        &self,
        target_names: &[String],
        targets: &[String],
        tags: &[String],
        pin: &PinBuffer,
        outer: &dyn OuterLayer,
        deliverer: &dyn SecretDeliverer,
    ) -> Result<UnlockReport, CoreError> {
        let mut results = Vec::with_capacity(target_names.len());
        let mut any_decrypted = false;

        for name in target_names {
            match decrypt_entry_record(&self.vault_dir, name, pin, outer) {
                Ok(rec) => {
                    any_decrypted = true;
                    let entry_tags = self
                        .entries
                        .iter()
                        .find(|e| e.name == *name)
                        .map(|e| e.tags.as_slice())
                        .unwrap_or(&[]);
                    let entry_meta = pin_vault_core::meta::MetaStore::read_entry_meta(&self.vault_dir, name);
                    let selected: Vec<&pin_vault_core::model::ReceiverSpec> = rec
                        .receivers
                        .iter()
                        .filter(|recv| {
                            let target_ok =
                                targets.is_empty() || targets.iter().any(|t| t == &recv.target);
                            let tag_ok = tags.is_empty()
                                || tags.iter().any(|tag| {
                                    entry_tags.iter().any(|et| et == tag)
                                        || recv.tags.iter().any(|rt| rt == tag)
                                        || entry_meta.as_ref().is_some_and(|em| {
                                            em.secrets.iter().any(|sm| {
                                                let bound = match &recv.binding {
                                                    pin_vault_core::meta::SecretBinding::All => true,
                                                    pin_vault_core::meta::SecretBinding::Keys(keys) => {
                                                        keys.iter().any(|k| k == &sm.key)
                                                    }
                                                };
                                                bound && sm.tags.iter().any(|st| st == tag)
                                            })
                                        })
                                });
                            target_ok && tag_ok
                        })
                        .collect();
                    if selected.is_empty() {
                        results.push(EntryUnlockStatus {
                            name: name.clone(),
                            outcome: EntryUnlockOutcome::SkippedNoReceiver,
                        });
                    } else if selected.len() == 1 {
                        match deliver_v3_receiver(name, selected[0], &rec, deliverer) {
                            Ok(()) => results.push(EntryUnlockStatus {
                                name: name.clone(),
                                outcome: EntryUnlockOutcome::Delivered,
                            }),
                            Err(err) => results.push(EntryUnlockStatus {
                                name: name.clone(),
                                outcome: EntryUnlockOutcome::Failed(friendly_error_message(&err)),
                            }),
                        }
                    } else {
                        for recv in selected {
                            let label = if recv.target.is_empty() {
                                name.clone()
                            } else {
                                format!("{name} ({})", recv.target)
                            };
                            match deliver_v3_receiver(name, recv, &rec, deliverer) {
                                Ok(()) => results.push(EntryUnlockStatus {
                                    name: label,
                                    outcome: EntryUnlockOutcome::Delivered,
                                }),
                                Err(err) => results.push(EntryUnlockStatus {
                                    name: label,
                                    outcome: EntryUnlockOutcome::Failed(friendly_error_message(
                                        &err,
                                    )),
                                }),
                            }
                        }
                    }
                }
                Err(err @ CoreError::OuterLayer(_)) => return Err(err),
                Err(err @ CoreError::AuthFailed(_)) if !any_decrypted => return Err(err),
                Err(err) => {
                    results.push(EntryUnlockStatus {
                        name: name.clone(),
                        outcome: EntryUnlockOutcome::Failed(friendly_error_message(&err)),
                    });
                }
            }
        }

        Ok(UnlockReport { results })
    }
}
