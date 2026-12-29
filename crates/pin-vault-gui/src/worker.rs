use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use eframe::egui;
use pin_vault_core::delivery::{
    deliver_plan, plan_entry_delivery, DeliveryEvent, DeliveryFilter, DeliveryOptions,
    DeliveryOutputChunk, OutputStream, ReceiverDeliveryResult,
};
use pin_vault_core::meta::{EntryMetadata, MetaStore};
use pin_vault_core::storage::{
    decrypt_entry_record, encrypt_and_store_entry_receivers,
    encrypt_and_store_record, remove_entry, repin_all, verify_pin_any,
};
use pin_vault_core::{CoreError, OuterLayer, PinBuffer, ReceiverSpec, SecretBytes};
use zeroize::Zeroizing;

use crate::output_model::OutputLine;

/// Bounded RAM-only captured receiver output buffer that zeroizes on drop.
#[derive(Debug, Default)]
pub struct CapturedOutputBuffer {
    lines: Vec<OutputLine>,
    has_stderr: bool,
}

impl CapturedOutputBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_chunk(&mut self, chunk: &DeliveryOutputChunk) {
        if chunk.stream == OutputStream::Stderr {
            self.has_stderr = true;
        }
        let label = chunk.label();
        let text = Zeroizing::new(String::from_utf8_lossy(&chunk.data).into_owned());
        for raw in text.lines() {
            self.lines.push(OutputLine {
                label: label.clone(),
                stream: chunk.stream,
                text: Zeroizing::new(raw.trim_end_matches('\r').to_string()),
            });
        }
    }

    pub fn lines(&self) -> &[OutputLine] {
        &self.lines
    }

    pub fn has_stderr(&self) -> bool {
        self.has_stderr
    }

    pub fn clear(&mut self) {
        self.lines.clear();
        self.has_stderr = false;
    }

    pub fn to_copy_text(&self) -> Zeroizing<String> {
        let joined = self
            .lines
            .iter()
            .map(|l| format!("[{}] {}", l.label, l.text.as_str()))
            .collect::<Vec<_>>()
            .join("\n");
        Zeroizing::new(joined)
    }
}

impl Drop for CapturedOutputBuffer {
    fn drop(&mut self) {
        self.clear();
    }
}

/// Outcome status for one vault entry during unlock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnlockEntryStatus {
    Delivered,
    Skipped,
    Failed(String),
}

/// Per-entry result record emitted by `spawn_unlock_entries`.
#[derive(Debug)]
pub struct UnlockEntryOutcome {
    pub entry: String,
    pub status: UnlockEntryStatus,
    pub receivers: Vec<ReceiverDeliveryResult>,
}

/// Aggregate result for a background unlock batch.
#[derive(Debug)]
pub struct UnlockBatchResult {
    pub outcomes: Vec<UnlockEntryOutcome>,
}

impl UnlockBatchResult {
    pub fn delivered_count(&self) -> usize {
        self.outcomes.iter().filter(|o| matches!(o.status, UnlockEntryStatus::Delivered)).count()
    }

    pub fn skipped_count(&self) -> usize {
        self.outcomes.iter().filter(|o| matches!(o.status, UnlockEntryStatus::Skipped)).count()
    }

    pub fn failed_count(&self) -> usize {
        self.outcomes.iter().filter(|o| matches!(o.status, UnlockEntryStatus::Failed(_))).count()
    }

    pub fn has_failures(&self) -> bool {
        self.failed_count() > 0
    }
}

/// Final completion payload emitted by a background worker.
#[derive(Debug)]
pub enum WorkerResult {
    Unlock(Result<UnlockBatchResult, CoreError>),
    Reveal(Result<pin_vault_core::model::DecryptedRecord, CoreError>),
    Save(Result<(), CoreError>),
    Delete(Result<(), CoreError>),
    Repin(Result<usize, CoreError>),
    VerifyPin(Result<String, CoreError>),
}

/// Streaming update sent from a background worker to the UI thread.
#[derive(Debug)]
pub enum WorkerUpdate {
    Progress { completed: usize, total: usize, message: String },
    Delivery(DeliveryEvent),
    Finished(WorkerResult),
}

/// Non-blocking handle to a background KDF/delivery worker.
pub struct WorkerHandle {
    rx: Receiver<WorkerUpdate>,
    join: Option<JoinHandle<()>>,
    finished: bool,
}

impl WorkerHandle {
    pub fn poll(&mut self) -> Vec<WorkerUpdate> {
        let mut updates = Vec::new();
        loop {
            match self.rx.try_recv() {
                Ok(upd) => {
                    if matches!(upd, WorkerUpdate::Finished(_)) {
                        self.finished = true;
                    }
                    updates.push(upd);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.finished = true;
                    break;
                }
            }
        }
        if self.finished {
            if let Some(h) = self.join.take() {
                let _ = h.join();
            }
        }
        updates
    }

    pub fn is_running(&self) -> bool {
        !self.finished
    }
}

pub struct UnlockRequest {
    pub vault_dir: PathBuf,
    pub entry_names: Vec<String>,
    pub pin: PinBuffer,
    pub targets: Vec<String>,
    pub tags: Vec<String>,
    pub options: DeliveryOptions,
}

pub struct SaveEntryRequest {
    pub vault_dir: PathBuf,
    pub name: String,
    pub pin: PinBuffer,
    pub receivers: Vec<ReceiverSpec>,
    pub secret: SecretBytes,
    pub note: Zeroizing<String>,
    pub meta: EntryMetadata,
}

pub struct AddEntryRequest {
    pub vault_dir: PathBuf,
    pub name: String,
    pub pin: PinBuffer,
    pub existing_names: Vec<String>,
    pub receivers: Vec<ReceiverSpec>,
    pub secret: SecretBytes,
    pub note: Zeroizing<String>,
    pub meta: EntryMetadata,
    pub v3_record: Option<pin_vault_core::model::DecryptedRecord>,
}

/// Per-credential edit patch applied when updating a login entry.
pub struct LoginCredPatch {
    pub original_key: Option<String>,
    pub key: String,
    pub service: Option<String>,
    pub login: Option<String>,
    pub new_password: Option<SecretBytes>,
}

pub struct UpdateEntryRequest {
    pub vault_dir: PathBuf,
    pub entry_name: String,
    pub pin: PinBuffer,
    pub new_secret: Option<SecretBytes>,
    pub login_creds: Option<Vec<LoginCredPatch>>,
    pub new_receivers: Option<Vec<ReceiverSpec>>,
    pub replace_note: bool,
    pub note: Zeroizing<String>,
    pub kind: Option<String>,
    pub description: Option<String>,
    pub tags: Vec<String>,
    pub expects: Option<String>,
    pub receiver_target: Option<String>,
    pub existing_meta: Option<EntryMetadata>,
}

fn emit(tx: &Sender<WorkerUpdate>, ctx: &Option<egui::Context>, update: WorkerUpdate) {
    let _ = tx.send(update);
    if let Some(c) = ctx {
        c.request_repaint();
    }
}

fn spawn_job<F>(ctx: Option<egui::Context>, job: F) -> WorkerHandle
where
    F: FnOnce(&Sender<WorkerUpdate>, &Option<egui::Context>) -> WorkerResult + Send + 'static,
{
    let (tx, rx) = mpsc::channel();
    let join = thread::spawn(move || {
        let result = job(&tx, &ctx);
        emit(&tx, &ctx, WorkerUpdate::Finished(result));
    });
    WorkerHandle { rx, join: Some(join), finished: false }
}

pub fn spawn_unlock_entries(
    req: UnlockRequest,
    outer: Arc<dyn OuterLayer>,
    ctx: Option<egui::Context>,
) -> WorkerHandle {
    spawn_job(ctx, move |tx, ctx| {
        let total = req.entry_names.len();
        let meta_entries = MetaStore::list_entries(&req.vault_dir).unwrap_or_default();
        let mut outcomes = Vec::with_capacity(total);
        let mut any_decrypted = false;

        for (idx, name) in req.entry_names.iter().enumerate() {
            emit(tx, ctx, WorkerUpdate::Progress {
                completed: idx,
                total,
                message: format!("Decrypting {name}..."),
            });
            let record = match decrypt_entry_record(&req.vault_dir, name, &req.pin, outer.as_ref()) {
                Ok(rec) => {
                    any_decrypted = true;
                    rec
                }
                Err(err @ CoreError::OuterLayer(_)) => {
                    return WorkerResult::Unlock(Err(err));
                }
                Err(err @ CoreError::AuthFailed(_)) if !any_decrypted => {
                    return WorkerResult::Unlock(Err(err));
                }
                Err(err) => {
                    outcomes.push(UnlockEntryOutcome {
                        entry: name.clone(),
                        status: UnlockEntryStatus::Failed(err.to_string()),
                        receivers: Vec::new(),
                    });
                    continue;
                }
            };

            let meta_entry = meta_entries.iter().find(|e| &e.name == name);
            let entry_tags = meta_entry.map(|e| e.tags.as_slice()).unwrap_or(&[]);
            let secret_tags_by_key: BTreeMap<String, Vec<String>> =
                MetaStore::read_entry_meta(&req.vault_dir, name)
                    .map(|m| {
                        m.secrets
                            .into_iter()
                            .map(|s| (s.key, s.tags))
                            .collect()
                    })
                    .unwrap_or_default();
            let filter = DeliveryFilter {
                targets: req.targets.clone(),
                tags: req.tags.clone(),
                secrets: Vec::new(),
            };
            let plan = match plan_entry_delivery(name, entry_tags, &secret_tags_by_key, &record, &filter) {
                Ok(plan) => plan,
                Err(err) => {
                    outcomes.push(UnlockEntryOutcome {
                        entry: name.clone(),
                        status: UnlockEntryStatus::Failed(err.to_string()),
                        receivers: Vec::new(),
                    });
                    continue;
                }
            };

            if plan.targets.is_empty() {
                outcomes.push(UnlockEntryOutcome {
                    entry: name.clone(),
                    status: UnlockEntryStatus::Skipped,
                    receivers: Vec::new(),
                });
                continue;
            }

            let mut on_event = |ev: DeliveryEvent| emit(tx, ctx, WorkerUpdate::Delivery(ev));
            let results = deliver_plan(&plan, req.options, &mut on_event);
            let status = match results.iter().find_map(|r| r.result.as_ref().err()) {
                Some(err) => UnlockEntryStatus::Failed(err.to_string()),
                None => UnlockEntryStatus::Delivered,
            };
            outcomes.push(UnlockEntryOutcome { entry: name.clone(), status, receivers: results });
        }

        WorkerResult::Unlock(Ok(UnlockBatchResult { outcomes }))
    })
}

pub fn spawn_reveal_entry(
    vault_dir: PathBuf,
    name: String,
    pin: PinBuffer,
    outer: Arc<dyn OuterLayer>,
    ctx: Option<egui::Context>,
) -> WorkerHandle {
    spawn_job(ctx, move |tx, ctx| {
        emit(tx, ctx, WorkerUpdate::Progress { completed: 0, total: 1, message: format!("Decrypting {name}...") });
        WorkerResult::Reveal(decrypt_entry_record(&vault_dir, &name, &pin, outer.as_ref()))
    })
}

pub fn spawn_save_entry(
    req: SaveEntryRequest,
    outer: Arc<dyn OuterLayer>,
    ctx: Option<egui::Context>,
) -> WorkerHandle {
    spawn_job(ctx, move |tx, ctx| {
        emit(tx, ctx, WorkerUpdate::Progress { completed: 0, total: 1, message: format!("Encrypting {}...", req.name) });
        WorkerResult::Save(encrypt_and_store_entry_receivers(
            &req.vault_dir, &req.name, &req.pin, &req.receivers, &req.secret, req.note.as_str(), &req.meta, outer.as_ref(),
        ))
    })
}

pub fn spawn_add_entry(
    req: AddEntryRequest,
    outer: Arc<dyn OuterLayer>,
    ctx: Option<egui::Context>,
) -> WorkerHandle {
    spawn_job(ctx, move |tx, ctx| {
        if !req.existing_names.is_empty() {
            emit(tx, ctx, WorkerUpdate::Progress { completed: 0, total: 2, message: "Verifying PIN...".into() });
            if let Err(err) = verify_pin_any(&req.vault_dir, &req.existing_names, &req.pin, outer.as_ref()) {
                return WorkerResult::Save(Err(err));
            }
        }
        emit(tx, ctx, WorkerUpdate::Progress { completed: 1, total: 2, message: format!("Encrypting {}...", req.name) });
        let res = match req.v3_record {
            Some(ref rec) => encrypt_and_store_record(&req.vault_dir, &req.name, &req.pin, rec, &req.meta, outer.as_ref()),
            None => encrypt_and_store_entry_receivers(
                &req.vault_dir, &req.name, &req.pin, &req.receivers, &req.secret, req.note.as_str(), &req.meta, outer.as_ref(),
            ),
        };
        WorkerResult::Save(res)
    })
}

pub fn update_entry_single_decrypt(
    req: &UpdateEntryRequest,
    outer: &dyn OuterLayer,
) -> Result<(), CoreError> {
    let mut record = decrypt_entry_record(&req.vault_dir, &req.entry_name, &req.pin, outer)?;
    let mut updated_login_meta: Option<Vec<pin_vault_core::meta::SecretMetadata>> = None;
    if let Some(ref patches) = req.login_creds {
        use pin_vault_core::meta::{SecretMetadata, ATTR_LOGIN, ATTR_SERVICE};
        use pin_vault_core::model::SecretItem;
        if patches.is_empty() {
            return Err(CoreError::InvalidInput("at least one login credential is required".into()));
        }
        let mut new_secrets = Vec::with_capacity(patches.len());
        let mut new_metas = Vec::with_capacity(patches.len());
        let old_metas = req.existing_meta.as_ref().map(|m| m.secrets.as_slice()).unwrap_or(&[]);
        for patch in patches {
            let (value, note, mut sec_meta) = if let Some(ref orig_key) = patch.original_key {
                let old_item = record.secrets.iter().find(|s| s.key == *orig_key)
                    .ok_or_else(|| CoreError::NotFound(format!("login key '{orig_key}' not found")))?;
                let val = patch.new_password.clone().unwrap_or_else(|| old_item.value.clone());
                let meta = old_metas.iter().find(|m| m.key == *orig_key).cloned().unwrap_or_else(|| SecretMetadata {
                    key: patch.key.clone(), kind: None, description: None, tags: Vec::new(), expects: None, attributes: Default::default(),
                });
                (val, old_item.note.clone(), meta)
            } else {
                let val = patch.new_password.clone()
                    .ok_or_else(|| CoreError::InvalidInput(format!("password required for new login '{}'", patch.key)))?;
                let meta = SecretMetadata {
                    key: patch.key.clone(), kind: None, description: None, tags: Vec::new(), expects: None, attributes: Default::default(),
                };
                (val, Zeroizing::new(String::new()), meta)
            };
            sec_meta.key = patch.key.clone();
            match patch.service { Some(ref s) => { sec_meta.attributes.insert(ATTR_SERVICE.to_owned(), s.clone()); } None => { sec_meta.attributes.remove(ATTR_SERVICE); } }
            match patch.login { Some(ref l) => { sec_meta.attributes.insert(ATTR_LOGIN.to_owned(), l.clone()); } None => { sec_meta.attributes.remove(ATTR_LOGIN); } }
            new_secrets.push(SecretItem { key: patch.key.clone(), value, note });
            new_metas.push(sec_meta);
        }
        record.secrets = new_secrets;
        updated_login_meta = Some(new_metas);
    } else if let Some(ref s) = req.new_secret {
        if let Some(first) = record.secrets.first_mut() { first.value = s.clone(); }
    }
    if let Some(ref rxs) = req.new_receivers {
        use pin_vault_core::meta::{DeliveryPayloadMode, SecretBinding, DEFAULT_SECRET_KEY};
        let prev = std::mem::take(&mut record.receivers);
        record.receivers = rxs.iter().map(|r| {
            let old = prev.iter().find(|p| !r.target.is_empty() && p.target == r.target);
            let binding = old.map(|p| p.binding.clone()).unwrap_or_else(|| SecretBinding::Keys(vec![DEFAULT_SECRET_KEY.to_owned()]));
            let payload_mode = old.map_or(DeliveryPayloadMode::Auto, |p| p.payload_mode);
            pin_vault_core::model::ReceiverSpec { target: r.target.clone(), argv: r.argv.clone(), tags: r.tags.clone(), binding, payload_mode }
        }).collect();
    }
    if req.replace_note { record.note = req.note.clone(); }
    let mut meta = EntryMetadata::new_v2(
        !record.receivers.is_empty(), req.kind.clone(), req.description.clone(),
        req.tags.clone(), req.expects.clone(), req.receiver_target.clone(),
    )?;
    let needs_v3 = updated_login_meta.is_some()
        || record.secrets.len() > 1
        || record.receivers.iter().any(|r| {
            r.payload_mode != pin_vault_core::meta::DeliveryPayloadMode::Auto
                || r.binding != pin_vault_core::meta::SecretBinding::Keys(vec![pin_vault_core::meta::DEFAULT_SECRET_KEY.to_owned()])
        })
        || req.existing_meta.as_ref().is_some_and(|m| m.schema >= 3 || !m.attributes.is_empty());
    if let Some(em) = req.existing_meta.as_ref().filter(|_| needs_v3) {
        meta.schema = em.schema.max(3); meta.format = em.format.clone();
        meta.attributes = em.attributes.clone(); meta.secrets = em.secrets.clone(); meta.receivers = em.receivers.clone();
    }
    if let Some(new_metas) = updated_login_meta {
        use pin_vault_core::meta::{ATTR_LOGIN, ATTR_SERVICE};
        meta.schema = 3;
        meta.attributes.remove(ATTR_SERVICE);
        meta.attributes.remove(ATTR_LOGIN);
        meta.secrets = new_metas;
    }
    if needs_v3 {
        return encrypt_and_store_record(&req.vault_dir, &req.entry_name, &req.pin, &record, &meta, outer);
    }
    let secret = record.secrets.first().map(|s| s.value.clone())
        .ok_or_else(|| CoreError::AuthFailed("entry has no secrets".into()))?;
    let rxs: Vec<ReceiverSpec> = record.receivers.iter()
        .map(|r| ReceiverSpec { target: r.target.clone(), argv: r.argv.clone(), tags: r.tags.clone() }).collect();
    encrypt_and_store_entry_receivers(&req.vault_dir, &req.entry_name, &req.pin, &rxs, &secret, record.note.as_str(), &meta, outer)
}

pub fn spawn_update_entry(
    req: UpdateEntryRequest,
    outer: Arc<dyn OuterLayer>,
    ctx: Option<egui::Context>,
) -> WorkerHandle {
    spawn_job(ctx, move |tx, ctx| {
        emit(tx, ctx, WorkerUpdate::Progress { completed: 0, total: 1, message: format!("Updating {}...", req.entry_name) });
        WorkerResult::Save(update_entry_single_decrypt(&req, outer.as_ref()))
    })
}

pub fn spawn_delete_entry(
    vault_dir: PathBuf,
    name: String,
    pin: PinBuffer,
    outer: Arc<dyn OuterLayer>,
    ctx: Option<egui::Context>,
) -> WorkerHandle {
    spawn_job(ctx, move |tx, ctx| {
        emit(tx, ctx, WorkerUpdate::Progress { completed: 0, total: 1, message: format!("Removing {name}...") });
        WorkerResult::Delete(remove_entry(&vault_dir, &name, &pin, outer.as_ref()))
    })
}

pub fn spawn_repin_all(
    vault_dir: PathBuf,
    old_pin: PinBuffer,
    new_pin: PinBuffer,
    outer: Arc<dyn OuterLayer>,
    ctx: Option<egui::Context>,
) -> WorkerHandle {
    spawn_job(ctx, move |tx, ctx| {
        emit(tx, ctx, WorkerUpdate::Progress { completed: 0, total: 1, message: "Re-encrypting vault entries...".to_string() });
        WorkerResult::Repin(repin_all(&vault_dir, &old_pin, &new_pin, outer.as_ref()))
    })
}

pub fn spawn_verify_pin(
    vault_dir: PathBuf,
    names: Vec<String>,
    pin: PinBuffer,
    outer: Arc<dyn OuterLayer>,
    ctx: Option<egui::Context>,
) -> WorkerHandle {
    spawn_job(ctx, move |tx, ctx| {
        emit(tx, ctx, WorkerUpdate::Progress { completed: 0, total: 1, message: "Verifying PIN...".to_string() });
        WorkerResult::VerifyPin(
            verify_pin_any(&vault_dir, &names, &pin, outer.as_ref()).map(|(matched, _)| matched),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn worker_handle_transitions_to_not_running_on_panic_disconnect() {
        let mut handle = spawn_job(None, |_tx, _ctx| {
            panic!("simulated worker panic");
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        while handle.is_running() && Instant::now() < deadline {
            let _ = handle.poll();
            thread::sleep(Duration::from_millis(5));
        }
        assert!(!handle.is_running());
        assert!(handle.join.is_none());
    }
}
