use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use pin_vault_core::crypto::validate_note;
use pin_vault_core::delivery::{
    deliver_secret, format_receiver_argv, resolve_executable, tokenize_receiver,
    validate_receiver_argv,
};
use pin_vault_core::memory::MAX_SECRET_BYTES;
use pin_vault_core::meta::{
    normalize_tags, validate_description, validate_kind, validate_non_empty_label, validate_tag,
    EntryFormat, EntryMetadata, MetaStore, VaultEntryInfo,
};
use pin_vault_core::{
    decrypt_entry, encrypt_and_store_entry_receivers, remove_entry, repin_all, resolve_vault_dir,
    validate_entry_name, validate_receivers, verify_pin_any, CoreError, DecryptedRecord, ExitCode,
    OuterLayer, PinBuffer, ReceiverSpec, SecretBytes,
};
use zeroize::{Zeroize, Zeroizing};

use crate::errors::friendly_error_message;
use crate::update_check::{
    available_update, current_app_version, load_update_cache, spawn_background_check_if_stale,
    spawn_manual_update_check, UpdateCheckResult,
};

/// Duration before a viewed secret or copied clipboard entry is cleared.
pub const SECRET_AUTO_CLEAR_DURATION: Duration = Duration::from_secs(30);

/// Duration before a transient status toast auto-dismisses.
pub const TOAST_AUTO_DISMISS_DURATION: Duration = Duration::from_secs(4);

/// Duration for displaying the empty-vault notice in `--unlock-on-logon` mode.
pub const LOGON_EMPTY_NOTICE_DURATION: Duration = Duration::from_millis(1500);

/// Minimum required character count for a newly created PIN.
pub const MIN_NEW_PIN_CHARS: usize = 6;

/// Delivery seam allowing headless unit tests to observe secret delivery without spawning processes.
pub trait SecretDeliverer {
    fn deliver(
        &self,
        entry_name: &str,
        argv: &[String],
        secret: &SecretBytes,
    ) -> Result<(), CoreError>;
}

/// Production secret deliverer backed by `pin_vault_core::delivery::deliver_secret`.
#[derive(Debug, Default, Clone, Copy)]
pub struct CoreSecretDeliverer;

impl SecretDeliverer for CoreSecretDeliverer {
    fn deliver(
        &self,
        entry_name: &str,
        argv: &[String],
        secret: &SecretBytes,
    ) -> Result<(), CoreError> {
        deliver_secret(entry_name, argv, secret)
    }
}

/// Severity of the transient status banner in the manager UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BannerKind {
    Info,
    Success,
    Error,
}

/// Transient feedback banner shown in the manager window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusBanner {
    pub kind: BannerKind,
    pub message: String,
}

impl StatusBanner {
    pub fn info(message: impl Into<String>) -> Self {
        Self {
            kind: BannerKind::Info,
            message: message.into(),
        }
    }

    pub fn success(message: impl Into<String>) -> Self {
        Self {
            kind: BannerKind::Success,
            message: message.into(),
        }
    }

    pub fn error(message: impl Into<String>) -> Self {
        Self {
            kind: BannerKind::Error,
            message: message.into(),
        }
    }
}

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

/// AEAD-verified receiver entry displayed in the S2b revealed secret panel.
pub struct VerifiedReceiverDisplay {
    pub target: String,
    pub tags: Vec<String>,
    pub command: Zeroizing<String>,
}

/// Decrypted secret held in zeroizing memory for the View Secret panel.
pub struct ViewedSecretState {
    pub entry_name: String,
    pub format: EntryFormat,
    pub secret_utf8: Option<Zeroizing<String>>,
    pub secret_len: usize,
    pub note: Zeroizing<String>,
    pub receiver_count: usize,
    pub receiver_command: Zeroizing<String>,
    pub verified_receivers: Vec<VerifiedReceiverDisplay>,
    pub revealed: bool,
    pub expires_at: Instant,
}

impl ViewedSecretState {
    fn from_record(entry_name: String, rec: DecryptedRecord, now: Instant) -> Self {
        let secret_len = rec.secret.len();
        let secret_utf8 = std::str::from_utf8(rec.secret.as_bytes()).ok().map(|s| {
            let mut z = Zeroizing::new(String::with_capacity(s.len()));
            z.push_str(s);
            z
        });
        let mut note = Zeroizing::new(String::with_capacity(rec.note.len()));
        note.push_str(rec.note.as_str());
        let receiver_count = rec.receiver_argv.len();
        let receiver_command = Zeroizing::new(format_receiver_argv(&rec.receiver_argv));
        let verified_receivers = rec
            .receivers
            .iter()
            .map(|r| VerifiedReceiverDisplay {
                target: r.target.clone(),
                tags: r.tags.clone(),
                command: Zeroizing::new(format_receiver_argv(&r.argv)),
            })
            .collect();
        Self {
            entry_name,
            format: rec.format,
            secret_utf8,
            secret_len,
            note,
            receiver_count,
            receiver_command,
            verified_receivers,
            revealed: false,
            expires_at: now + SECRET_AUTO_CLEAR_DURATION,
        }
    }

    /// Return remaining seconds until automatic secret clearance.
    pub fn remaining_secs(&self, now: Instant) -> u64 {
        self.expires_at.saturating_duration_since(now).as_secs()
    }

    /// Zeroize sensitive strings explicitly.
    pub fn clear_secrets(&mut self) {
        if let Some(ref mut s) = self.secret_utf8 {
            s.zeroize();
        }
        self.secret_utf8 = None;
        self.note.zeroize();
        self.receiver_command.zeroize();
        for recv in &mut self.verified_receivers {
            recv.command.zeroize();
        }
        self.verified_receivers.clear();
        self.receiver_count = 0;
        self.revealed = false;
    }
}

impl Drop for ViewedSecretState {
    fn drop(&mut self) {
        self.clear_secrets();
    }
}

/// Top-level view in the desktop vault manager.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ManagerView {
    #[default]
    Entries,
    VaultSettings,
}

/// Theme preference for the GUI windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

/// Receiver mode selection for entry add/update forms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReceiverMode {
    #[default]
    None,
    Command,
}

/// Quick receiver command preset chips shown in entry forms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiverPreset {
    CustomPath,
    SystemToolStdin,
}

impl ReceiverPreset {
    pub fn all() -> &'static [Self] {
        &[Self::CustomPath, Self::SystemToolStdin]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::CustomPath => "Custom path",
            Self::SystemToolStdin => "System tool (stdin)",
        }
    }

    pub fn template(self) -> &'static str {
        match self {
            Self::CustomPath => "",
            #[cfg(windows)]
            Self::SystemToolStdin => "cmd.exe /c more",
            #[cfg(not(windows))]
            Self::SystemToolStdin => "cat",
        }
    }
}

/// Cached outcome of probing `resolve_executable` for an `argv[0]` token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReceiverProbeResult {
    Found(PathBuf),
    Error(String),
}

/// Cache of `resolve_executable` probes keyed by `argv[0]` so PATH checks never run per frame.
#[derive(Debug, Default, Clone)]
pub struct ReceiverProbeCache {
    entries: HashMap<String, ReceiverProbeResult>,
    probe_count: usize,
}

impl ReceiverProbeCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Resolve `argv0` using cached results when already probed.
    pub fn probe(&mut self, argv0: &str) -> &ReceiverProbeResult {
        if !self.entries.contains_key(argv0) {
            self.probe_count += 1;
            let result = match resolve_executable(argv0) {
                Ok(path) => ReceiverProbeResult::Found(path),
                Err(err) => ReceiverProbeResult::Error(friendly_error_message(&err)),
            };
            self.entries.insert(argv0.to_string(), result);
        }
        &self.entries[argv0]
    }

    pub fn probe_count(&self) -> usize {
        self.probe_count
    }

    pub fn cached_len(&self) -> usize {
        self.entries.len()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

/// Per-field inline validation errors for entry forms.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FieldErrors {
    pub name: Option<String>,
    pub secret: Option<String>,
    pub receiver: Option<String>,
    pub note: Option<String>,
    pub kind: Option<String>,
    pub description: Option<String>,
    pub tags: Option<String>,
    pub expects: Option<String>,
    pub receiver_target: Option<String>,
    pub pin: Option<String>,
    pub confirm_pin: Option<String>,
}

impl FieldErrors {
    pub fn is_empty(&self) -> bool {
        self.name.is_none()
            && self.secret.is_none()
            && self.receiver.is_none()
            && self.note.is_none()
            && self.kind.is_none()
            && self.description.is_none()
            && self.tags.is_none()
            && self.expects.is_none()
            && self.receiver_target.is_none()
            && self.pin.is_none()
            && self.confirm_pin.is_none()
    }

    pub fn first_message(&self) -> Option<&str> {
        self.name
            .as_deref()
            .or(self.secret.as_deref())
            .or(self.receiver.as_deref())
            .or(self.note.as_deref())
            .or(self.kind.as_deref())
            .or(self.description.as_deref())
            .or(self.tags.as_deref())
            .or(self.expects.as_deref())
            .or(self.receiver_target.as_deref())
            .or(self.pin.as_deref())
            .or(self.confirm_pin.as_deref())
    }
}

/// Tokenize a receiver command string for live `argv` preview in forms.
pub fn tokenize_receiver_preview(raw: &str) -> Result<Vec<String>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    tokenize_receiver(trimmed).map_err(|err| friendly_error_message(&err))
}

/// Count how many entries match `tag` on entry tags or receiver tags (after trimming whitespace).
pub fn tag_match_count(entries: &[VaultEntryInfo], tag: &str) -> usize {
    let needle = tag.trim();
    if needle.is_empty() {
        return 0;
    }
    entries
        .iter()
        .filter(|entry| entry.matches_tag(needle))
        .count()
}

/// Editable receiver row in Add and Update entry forms.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReceiverDraft {
    pub target: String,
    pub command: String,
    pub tags_csv: String,
}

/// Step in a two-step modal dialog that separates entry fields from the vault PIN prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogStep {
    Form,
    Pin,
}

/// Form state for adding a new vault entry.
pub struct AddEntryForm {
    pub step: DialogStep,
    pub name: String,
    pub secret: Zeroizing<String>,
    pub secret_revealed: bool,
    pub receiver_mode: ReceiverMode,
    pub receiver: String,
    pub receivers: Vec<ReceiverDraft>,
    pub note: Zeroizing<String>,
    pub kind: String,
    pub description: String,
    pub tags_csv: String,
    pub expects: String,
    pub receiver_target: String,
    pub pin: Zeroizing<String>,
    pub confirm_pin: Zeroizing<String>,
    pub pin_revealed: bool,
    pub delivery_section_open: bool,
    pub org_section_open: bool,
    pub field_errors: FieldErrors,
    pub error: Option<String>,
}

impl AddEntryForm {
    pub fn new() -> Self {
        Self {
            step: DialogStep::Form,
            name: String::new(),
            secret: Zeroizing::new(String::new()),
            secret_revealed: false,
            receiver_mode: ReceiverMode::None,
            receiver: String::new(),
            receivers: Vec::new(),
            note: Zeroizing::new(String::new()),
            kind: String::new(),
            description: String::new(),
            tags_csv: String::new(),
            expects: String::new(),
            receiver_target: String::new(),
            pin: Zeroizing::new(String::new()),
            confirm_pin: Zeroizing::new(String::new()),
            pin_revealed: false,
            delivery_section_open: false,
            org_section_open: false,
            field_errors: FieldErrors::default(),
            error: None,
        }
    }

    pub fn effective_receiver_mode(&self) -> ReceiverMode {
        if !self.receivers.is_empty() || !self.receiver.trim().is_empty() {
            ReceiverMode::Command
        } else {
            self.receiver_mode
        }
    }

    pub fn sync_receiver_mode(&mut self) {
        if !self.receivers.is_empty() || !self.receiver.trim().is_empty() {
            self.receiver_mode = ReceiverMode::Command;
        }
    }

    pub fn set_receiver_mode(&mut self, mode: ReceiverMode) {
        self.receiver_mode = mode;
        if mode == ReceiverMode::None {
            self.receiver.clear();
            self.receivers.clear();
        }
    }

    pub fn apply_receiver_preset(&mut self, preset: ReceiverPreset) {
        self.receiver_mode = ReceiverMode::Command;
        self.receiver = preset.template().to_string();
    }

    pub fn reset_reveal_flags(&mut self) {
        self.secret_revealed = false;
        self.pin_revealed = false;
    }

    pub fn clear_pins(&mut self) {
        self.pin.zeroize();
        self.confirm_pin.zeroize();
        self.pin_revealed = false;
    }

    pub fn zeroize_sensitive(&mut self) {
        self.secret.zeroize();
        self.note.zeroize();
        self.secret_revealed = false;
        self.clear_pins();
    }
}

impl Default for AddEntryForm {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for AddEntryForm {
    fn drop(&mut self) {
        self.zeroize_sensitive();
    }
}

/// Form state for updating an existing vault entry.
pub struct UpdateEntryForm {
    pub step: DialogStep,
    pub entry_name: String,
    pub replace_secret: bool,
    pub secret: Zeroizing<String>,
    pub secret_revealed: bool,
    pub replace_receiver: bool,
    pub receiver_mode: ReceiverMode,
    pub receiver: String,
    pub receivers: Vec<ReceiverDraft>,
    pub replace_note: bool,
    pub note: Zeroizing<String>,
    pub kind: String,
    pub description: String,
    pub tags_csv: String,
    pub expects: String,
    pub receiver_target: String,
    pub pin: Zeroizing<String>,
    pub pin_revealed: bool,
    pub delivery_section_open: bool,
    pub field_errors: FieldErrors,
    pub error: Option<String>,
}

impl UpdateEntryForm {
    pub fn from_entry(info: &VaultEntryInfo) -> Self {
        let receivers = info
            .receivers
            .iter()
            .map(|r| ReceiverDraft {
                target: r.target.clone(),
                command: r.command.clone(),
                tags_csv: r.tags.join(", "),
            })
            .collect();
        Self {
            step: DialogStep::Form,
            entry_name: info.name.clone(),
            replace_secret: false,
            secret: Zeroizing::new(String::new()),
            secret_revealed: false,
            replace_receiver: false,
            receiver_mode: ReceiverMode::None,
            receiver: String::new(),
            receivers,
            replace_note: false,
            note: Zeroizing::new(String::new()),
            kind: info.kind.clone().unwrap_or_default(),
            description: info.description.clone().unwrap_or_default(),
            tags_csv: info.tags.join(", "),
            expects: info.expects.clone().unwrap_or_default(),
            receiver_target: info.receiver_target.clone().unwrap_or_default(),
            pin: Zeroizing::new(String::new()),
            pin_revealed: false,
            delivery_section_open: false,
            field_errors: FieldErrors::default(),
            error: None,
        }
    }

    pub fn effective_receiver_mode(&self) -> ReceiverMode {
        if !self.receivers.is_empty() || !self.receiver.trim().is_empty() {
            ReceiverMode::Command
        } else {
            self.receiver_mode
        }
    }

    pub fn sync_receiver_mode(&mut self) {
        if !self.receivers.is_empty() || !self.receiver.trim().is_empty() {
            self.receiver_mode = ReceiverMode::Command;
        }
    }

    pub fn set_receiver_mode(&mut self, mode: ReceiverMode) {
        self.receiver_mode = mode;
        if mode == ReceiverMode::None {
            self.receiver.clear();
            self.receivers.clear();
        }
    }

    pub fn apply_receiver_preset(&mut self, preset: ReceiverPreset) {
        self.replace_receiver = true;
        self.receiver_mode = ReceiverMode::Command;
        self.receiver = preset.template().to_string();
    }

    pub fn reset_reveal_flags(&mut self) {
        self.secret_revealed = false;
        self.pin_revealed = false;
    }

    pub fn clear_pins(&mut self) {
        self.pin.zeroize();
        self.pin_revealed = false;
    }

    pub fn zeroize_sensitive(&mut self) {
        self.secret.zeroize();
        self.note.zeroize();
        self.secret_revealed = false;
        self.clear_pins();
    }
}

impl Drop for UpdateEntryForm {
    fn drop(&mut self) {
        self.zeroize_sensitive();
    }
}

/// Active modal dialog in the desktop vault manager.
pub enum ActiveDialog {
    None,
    Unlock {
        scope: UnlockScope,
        tag_input: String,
        pin: Zeroizing<String>,
        error: Option<String>,
    },
    ViewSecretPrompt {
        entry_name: String,
        pin: Zeroizing<String>,
        error: Option<String>,
    },
    AddEntry(AddEntryForm),
    UpdateEntry(UpdateEntryForm),
    RemoveEntry {
        entry_name: String,
        step: DialogStep,
        pin: Zeroizing<String>,
        confirmed: bool,
        error: Option<String>,
    },
    Repin {
        old_pin: Zeroizing<String>,
        new_pin: Zeroizing<String>,
        confirm_pin: Zeroizing<String>,
        error: Option<String>,
    },
}

impl ActiveDialog {
    /// Zeroize any PIN or secret strings held inside the active dialog.
    pub fn zeroize_sensitive(&mut self) {
        match self {
            Self::None => {}
            Self::Unlock { pin, .. }
            | Self::ViewSecretPrompt { pin, .. }
            | Self::RemoveEntry { pin, .. } => {
                pin.zeroize();
            }
            Self::AddEntry(form) => form.zeroize_sensitive(),
            Self::UpdateEntry(form) => form.zeroize_sensitive(),
            Self::Repin {
                old_pin,
                new_pin,
                confirm_pin,
                ..
            } => {
                old_pin.zeroize();
                new_pin.zeroize();
                confirm_pin.zeroize();
            }
        }
    }
}

fn optional_trimmed(s: &str) -> Option<String> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn parse_tags_csv(csv: &str) -> Result<Vec<String>, CoreError> {
    let raw: Vec<String> = csv
        .split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect();
    normalize_tags(raw)
}

fn validate_metadata_inputs(
    kind: &Option<String>,
    description: &Option<String>,
    tags: &[String],
    expects: &Option<String>,
    receiver_target: &Option<String>,
) -> Result<(), CoreError> {
    if let Some(ref k) = kind {
        validate_kind(k)?;
    }
    if let Some(ref d) = description {
        validate_description(d)?;
    }
    for t in tags {
        validate_tag(t)?;
    }
    if let Some(ref e) = expects {
        validate_non_empty_label(e, "expects")?;
    }
    if let Some(ref rt) = receiver_target {
        validate_non_empty_label(rt, "receiver_target")?;
    }
    Ok(())
}

fn parse_receiver_drafts(
    drafts: &[ReceiverDraft],
    fallback_cmd: &str,
    fallback_target: &str,
) -> Result<Vec<ReceiverSpec>, CoreError> {
    if drafts.is_empty() {
        let raw = fallback_cmd.trim();
        if raw.is_empty() {
            return Ok(Vec::new());
        }
        let argv = tokenize_receiver(raw)?;
        validate_receiver_argv(&argv)?;
        let spec = ReceiverSpec::new(fallback_target.trim().to_string(), argv, Vec::new())?;
        return Ok(vec![spec]);
    }
    let mut specs = Vec::with_capacity(drafts.len());
    for draft in drafts {
        let raw = draft.command.trim();
        if raw.is_empty() {
            return Err(CoreError::InvalidInput(
                "receiver command must not be empty".into(),
            ));
        }
        let argv = tokenize_receiver(raw)?;
        validate_receiver_argv(&argv)?;
        let tags = parse_tags_csv(&draft.tags_csv)?;
        specs.push(ReceiverSpec::new(draft.target.trim().to_string(), argv, tags)?);
    }
    validate_receivers(&specs)?;
    Ok(specs)
}

struct ValidatedAddEntry {
    name: String,
    secret: SecretBytes,
    receivers: Vec<ReceiverSpec>,
    note: Zeroizing<String>,
    meta: EntryMetadata,
}

fn validate_add_entry_form(
    vault_dir: &Path,
    form: &AddEntryForm,
) -> Result<ValidatedAddEntry, CoreError> {
    let name = form.name.trim().to_string();
    validate_entry_name(&name)?;
    if vault_dir.join(format!("{name}.bin")).exists() {
        return Err(CoreError::InvalidInput(format!(
            "entry '{name}' already exists: use Update Entry instead"
        )));
    }

    let secret_bytes = Zeroizing::new(form.secret.as_bytes().to_vec());
    let secret = SecretBytes::from_zeroizing(secret_bytes)?;
    let receivers = parse_receiver_drafts(&form.receivers, &form.receiver, &form.receiver_target)?;

    validate_note(form.note.as_str())?;
    let kind = optional_trimmed(&form.kind);
    let description = optional_trimmed(&form.description);
    let tags = parse_tags_csv(&form.tags_csv)?;
    let expects = optional_trimmed(&form.expects);
    let receiver_target = optional_trimmed(&form.receiver_target);
    validate_metadata_inputs(&kind, &description, &tags, &expects, &receiver_target)?;
    let meta = EntryMetadata::new_v2(
        !receivers.is_empty(),
        kind,
        description,
        tags,
        expects,
        receiver_target,
    )?;

    Ok(ValidatedAddEntry {
        name,
        secret,
        receivers,
        note: form.note.clone(),
        meta,
    })
}

struct ValidatedUpdateEntry {
    entry_name: String,
    new_secret: Option<SecretBytes>,
    new_receivers: Option<Vec<ReceiverSpec>>,
    replace_note: bool,
    note: Zeroizing<String>,
    kind: Option<String>,
    description: Option<String>,
    tags: Vec<String>,
    expects: Option<String>,
    receiver_target: Option<String>,
}

fn validate_update_entry_form(form: &UpdateEntryForm) -> Result<ValidatedUpdateEntry, CoreError> {
    let new_secret = if form.replace_secret {
        let secret_bytes = Zeroizing::new(form.secret.as_bytes().to_vec());
        Some(SecretBytes::from_zeroizing(secret_bytes)?)
    } else {
        None
    };

    let new_receivers = if form.replace_receiver {
        Some(parse_receiver_drafts(
            &form.receivers,
            &form.receiver,
            &form.receiver_target,
        )?)
    } else {
        None
    };

    if form.replace_note {
        validate_note(form.note.as_str())?;
    }

    let kind = optional_trimmed(&form.kind);
    let description = optional_trimmed(&form.description);
    let tags = parse_tags_csv(&form.tags_csv)?;
    let expects = optional_trimmed(&form.expects);
    let receiver_target = optional_trimmed(&form.receiver_target);
    validate_metadata_inputs(&kind, &description, &tags, &expects, &receiver_target)?;

    Ok(ValidatedUpdateEntry {
        entry_name: form.entry_name.clone(),
        new_secret,
        new_receivers,
        replace_note: form.replace_note,
        note: form.note.clone(),
        kind,
        description,
        tags,
        expects,
        receiver_target,
    })
}

fn validate_receiver_drafts_inline(
    drafts: &[ReceiverDraft],
    fallback_cmd: &str,
    probe_cache: &mut ReceiverProbeCache,
) -> Option<String> {
    if drafts.is_empty() {
        return validate_receiver_inline(fallback_cmd, probe_cache);
    }
    let mut specs = Vec::with_capacity(drafts.len());
    for draft in drafts {
        let raw = draft.command.trim();
        if raw.is_empty() {
            return Some("Receiver command must not be empty.".to_string());
        }
        if let Some(err) = validate_receiver_inline(raw, probe_cache) {
            return Some(err);
        }
        let argv = match tokenize_receiver(raw) {
            Ok(argv) => argv,
            Err(err) => return Some(friendly_error_message(&err)),
        };
        let tags = match parse_tags_csv(&draft.tags_csv) {
            Ok(tags) => tags,
            Err(err) => return Some(friendly_error_message(&err)),
        };
        match ReceiverSpec::new(draft.target.trim().to_string(), argv, tags) {
            Ok(spec) => specs.push(spec),
            Err(err) => return Some(friendly_error_message(&err)),
        }
    }
    validate_receivers(&specs)
        .err()
        .map(|err| friendly_error_message(&err))
}

fn validate_receiver_inline(
    raw: &str,
    probe_cache: &mut ReceiverProbeCache,
) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    match tokenize_receiver(trimmed) {
        Ok(argv) => {
            if let Some(program) = argv.first() {
                if let ReceiverProbeResult::Error(msg) = probe_cache.probe(program) {
                    return Some(msg.clone());
                }
            }
            None
        }
        Err(err) => Some(friendly_error_message(&err)),
    }
}

fn validate_metadata_inline(
    kind: &str,
    description: &str,
    tags_csv: &str,
    expects: &str,
    receiver_target: &str,
    errors: &mut FieldErrors,
) {
    if let Some(k) = optional_trimmed(kind) {
        if let Err(err) = validate_kind(&k) {
            errors.kind = Some(friendly_error_message(&err));
        }
    }
    if let Some(d) = optional_trimmed(description) {
        if let Err(err) = validate_description(&d) {
            errors.description = Some(friendly_error_message(&err));
        }
    }
    if let Err(err) = parse_tags_csv(tags_csv) {
        errors.tags = Some(friendly_error_message(&err));
    }
    if let Some(e) = optional_trimmed(expects) {
        if let Err(err) = validate_non_empty_label(&e, "expects") {
            errors.expects = Some(friendly_error_message(&err));
        }
    }
    if let Some(rt) = optional_trimmed(receiver_target) {
        if let Err(err) = validate_non_empty_label(&rt, "receiver_target") {
            errors.receiver_target = Some(friendly_error_message(&err));
        }
    }
}

/// Validate `AddEntryForm` fields and return per-field inline error messages.
pub fn validate_add_fields_inline(
    vault_dir: &Path,
    form: &AddEntryForm,
    is_empty_vault: bool,
    probe_cache: &mut ReceiverProbeCache,
) -> FieldErrors {
    let mut errors = FieldErrors::default();

    let name = form.name.trim();
    if let Err(err) = validate_entry_name(name) {
        errors.name = Some(friendly_error_message(&err));
    } else if vault_dir.join(format!("{name}.bin")).exists() {
        errors.name = Some(format!(
            "Entry '{name}' already exists. Use Edit to update it."
        ));
    }

    if form.secret.is_empty() {
        errors.secret = Some("Secret value must not be empty.".to_string());
    } else if form.secret.len() > MAX_SECRET_BYTES {
        errors.secret = Some(format!("Secret value exceeds the {MAX_SECRET_BYTES}-byte limit."));
    }

    errors.receiver =
        validate_receiver_drafts_inline(&form.receivers, &form.receiver, probe_cache);

    if let Err(err) = validate_note(form.note.as_str()) {
        errors.note = Some(friendly_error_message(&err));
    }

    validate_metadata_inline(
        &form.kind,
        &form.description,
        &form.tags_csv,
        &form.expects,
        &form.receiver_target,
        &mut errors,
    );

    if form.step == DialogStep::Pin {
        if form.pin.is_empty() {
            errors.pin = Some("Enter a vault PIN.".to_string());
        } else if is_empty_vault && form.pin.chars().count() < MIN_NEW_PIN_CHARS {
            errors.pin = Some(format!(
                "Vault PIN must be at least {MIN_NEW_PIN_CHARS} characters."
            ));
        }
        if is_empty_vault && form.confirm_pin != form.pin {
            errors.confirm_pin = Some("PIN confirmation does not match.".to_string());
        }
    }

    errors
}

/// Validate `UpdateEntryForm` fields and return per-field inline error messages.
pub fn validate_update_fields_inline(
    form: &UpdateEntryForm,
    probe_cache: &mut ReceiverProbeCache,
) -> FieldErrors {
    let mut errors = FieldErrors::default();

    if form.replace_secret {
        if form.secret.is_empty() {
            errors.secret = Some("Replacement secret value must not be empty.".to_string());
        } else if form.secret.len() > MAX_SECRET_BYTES {
            errors.secret = Some(format!("Secret value exceeds the {MAX_SECRET_BYTES}-byte limit."));
        }
    }

    if form.replace_receiver {
        errors.receiver =
            validate_receiver_drafts_inline(&form.receivers, &form.receiver, probe_cache);
    }

    if form.replace_note {
        if let Err(err) = validate_note(form.note.as_str()) {
            errors.note = Some(friendly_error_message(&err));
        }
    }

    validate_metadata_inline(
        &form.kind,
        &form.description,
        &form.tags_csv,
        &form.expects,
        &form.receiver_target,
        &mut errors,
    );

    if form.step == DialogStep::Pin && form.pin.is_empty() {
        errors.pin = Some("Enter your vault PIN.".to_string());
    }

    errors
}

/// Resolve the vault directory from `--vault` or `resolve_vault_dir`.
pub fn resolve_gui_vault_dir(
    vault_override: Option<&Path>,
    wsl_distro: Option<&str>,
) -> Result<PathBuf, CoreError> {
    if let Some(path) = vault_override {
        return Ok(path.to_path_buf());
    }
    resolve_vault_dir(wsl_distro)
}

/// Current status of a manual update check in Vault Settings.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum UpdateCheckStatus {
    #[default]
    Idle,
    Checking,
    UpToDate,
    UpdateAvailable(String),
    Failed,
}

/// Headless-testable state machine for Mode 1 (Desktop Vault Manager).
#[derive(Debug, Clone)]
enum DialogWorkerKind {
    Add { name: String },
    Update { name: String },
    Unlock,
    Reveal { name: String },
    Delete { name: String },
    Repin,
}

pub struct VaultUiState {
    pub vault_dir: PathBuf,
    pub view: ManagerView,
    pub theme: ThemePreference,
    pub entries: Vec<VaultEntryInfo>,
    pub search_text: String,
    pub tag_filter: Option<String>,
    pub kind_filter: Option<String>,
    pub selected_entry: Option<String>,
    pub inspector_open: bool,
    pub tag_overflow_open: bool,
    pub status_banner: Option<StatusBanner>,
    status_banner_shown_at: Option<Instant>,
    status_banner_key: Option<(BannerKind, String)>,
    pub unlock_report: Option<UnlockReport>,
    pub viewed_secret: Option<ViewedSecretState>,
    pub clipboard_dirty: bool,
    pub clipboard_clear_at: Option<Instant>,
    pub pending_clipboard_wipe: bool,
    pub clipboard_wipe_count: usize,
    pub receiver_probe_cache: ReceiverProbeCache,
    pub dialog_pin_revealed: bool,
    pub active_dialog: ActiveDialog,
    pub unlock_live: DialogUnlockLive,
    pub available_update: Option<String>,
    pub update_dismissed: bool,
    pub pending_update_launch: Option<bool>,
    pub update_check_status: UpdateCheckStatus,
    update_check_rx: Option<Receiver<Option<String>>>,
    manual_update_check_rx: Option<Receiver<UpdateCheckResult>>,
    async_outer: Option<std::sync::Arc<dyn OuterLayer>>,
    dialog_worker: Option<crate::worker::WorkerHandle>,
    dialog_worker_kind: Option<DialogWorkerKind>,
    dialog_busy_message: Option<String>,
}

struct ResolvedUnlockScope {
    entry_names: Vec<String>,
    targets: Vec<String>,
    tags: Vec<String>,
}

impl VaultUiState {
    /// Create manager state and load non-secret entry metadata without prompting for a PIN.
    pub fn load(vault_dir: PathBuf) -> Result<Self, CoreError> {
        let cached_update = load_update_cache(&vault_dir);
        let initial_update = available_update(current_app_version(), cached_update.as_ref());
        let mut state = Self {
            vault_dir,
            view: ManagerView::Entries,
            theme: ThemePreference::System,
            entries: Vec::new(),
            search_text: String::new(),
            tag_filter: None,
            kind_filter: None,
            selected_entry: None,
            inspector_open: false,
            tag_overflow_open: false,
            status_banner: None,
            status_banner_shown_at: None,
            status_banner_key: None,
            unlock_report: None,
            viewed_secret: None,
            clipboard_dirty: false,
            clipboard_clear_at: None,
            pending_clipboard_wipe: false,
            clipboard_wipe_count: 0,
            receiver_probe_cache: ReceiverProbeCache::new(),
            dialog_pin_revealed: false,
            active_dialog: ActiveDialog::None,
            unlock_live: DialogUnlockLive::default(),
            available_update: initial_update,
            update_dismissed: false,
            pending_update_launch: None,
            update_check_status: UpdateCheckStatus::Idle,
            update_check_rx: None,
            manual_update_check_rx: None,
            async_outer: None,
            dialog_worker: None,
            dialog_worker_kind: None,
            dialog_busy_message: None,
        };
        state.refresh()?;
        Ok(state)
    }

    pub fn set_async_outer(&mut self, outer: std::sync::Arc<dyn OuterLayer>) {
        self.async_outer = Some(outer);
    }

    pub fn has_async_outer(&self) -> bool {
        self.async_outer.is_some()
    }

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
                new_receivers: validated.new_receivers,
                replace_note: validated.replace_note,
                note: validated.note,
                kind: validated.kind,
                description: validated.description,
                tags: validated.tags,
                expects: validated.expects,
                receiver_target: validated.receiver_target,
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
                    DeliveryEvent::Started { entry, target } => {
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
                self.viewed_secret = Some(ViewedSecretState::from_record(name.clone(), rec, now));
                self.close_dialog();
                self.status_banner = Some(StatusBanner::info(format!("Decrypted '{name}' (masked). Auto-clears in 30 seconds.")));
            }
            (Some(DialogWorkerKind::Reveal { .. }), Some(WorkerResult::Reveal(Err(err)))) => {
                let msg = friendly_error_message(&err);
                if let ActiveDialog::ViewSecretPrompt { error, .. } = &mut self.active_dialog {
                    *error = Some(msg);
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

    /// Start a detached background update check when the cache is missing or stale.
    pub fn start_background_update_check(&mut self) {
        if self.update_check_rx.is_none() {
            self.update_check_rx = spawn_background_check_if_stale(
                self.vault_dir.clone(),
                current_app_version(),
            );
        }
    }

    /// Start a detached manual update check that bypasses the 24-hour cache TTL.
    pub fn start_manual_update_check(&mut self) {
        if self.manual_update_check_rx.is_some() {
            return;
        }
        self.update_check_status = UpdateCheckStatus::Checking;
        self.manual_update_check_rx = Some(spawn_manual_update_check(
            self.vault_dir.clone(),
            current_app_version(),
        ));
    }

    /// Return true when a manual update check is in progress.
    pub fn is_checking_for_updates(&self) -> bool {
        self.manual_update_check_rx.is_some()
    }

    /// Apply the outcome of a manual update check to manager state.
    pub fn apply_manual_update_check_result(&mut self, result: UpdateCheckResult) {
        match result {
            UpdateCheckResult::UpdateAvailable(version) => {
                self.available_update = Some(version.clone());
                self.update_dismissed = false;
                self.update_check_status = UpdateCheckStatus::UpdateAvailable(version);
            }
            UpdateCheckResult::UpToDate => {
                self.available_update = None;
                self.update_check_status = UpdateCheckStatus::UpToDate;
            }
            UpdateCheckResult::Failed => {
                self.update_check_status = UpdateCheckStatus::Failed;
            }
        }
    }

    /// Poll background and manual update check channels without blocking the UI thread.
    pub fn poll_update_check(&mut self) {
        if let Some(ref rx) = self.update_check_rx {
            match rx.try_recv() {
                Ok(maybe_ver) => {
                    if maybe_ver.is_some() {
                        self.available_update = maybe_ver;
                    }
                    self.update_check_rx = None;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.update_check_rx = None;
                }
            }
        }

        let manual_event = match self.manual_update_check_rx {
            Some(ref rx) => match rx.try_recv() {
                Ok(result) => Some(Ok(result)),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err(())),
            },
            None => None,
        };
        if let Some(event) = manual_event {
            self.manual_update_check_rx = None;
            match event {
                Ok(result) => self.apply_manual_update_check_result(result),
                Err(()) => self.apply_manual_update_check_result(UpdateCheckResult::Failed),
            }
        }
    }

    /// Reload entry metadata from disk without invoking any outer layer or PIN prompt.
    pub fn refresh(&mut self) -> Result<(), CoreError> {
        self.entries = MetaStore::list_entries(&self.vault_dir)?;
        if let Some(ref selected) = self.selected_entry {
            if !self.entries.iter().any(|e| &e.name == selected) {
                self.selected_entry = None;
            }
        }
        if self.selected_entry.is_none() {
            self.selected_entry = self.entries.first().map(|e| e.name.clone());
        }
        Ok(())
    }

    /// Return distinct ASCII-sorted tags across all loaded entries and receivers.
    pub fn available_tags(&self) -> Vec<String> {
        let mut tags: Vec<String> = self
            .entries
            .iter()
            .flat_map(|e| {
                e.tags
                    .iter()
                    .chain(e.receivers.iter().flat_map(|r| r.tags.iter()))
                    .cloned()
            })
            .collect();
        tags.sort();
        tags.dedup();
        tags
    }

    /// Count how many entries carry `tag` (after trimming whitespace).
    pub fn tag_match_count(&self, tag: &str) -> usize {
        tag_match_count(&self.entries, tag)
    }

    /// Return distinct ASCII-sorted kinds across all loaded entries.
    pub fn available_kinds(&self) -> Vec<String> {
        let mut kinds: Vec<String> = self
            .entries
            .iter()
            .filter_map(|e| e.kind.clone())
            .collect();
        kinds.sort();
        kinds.dedup();
        kinds
    }

    /// Return entries matching the active search text, tag filter, and kind filter.
    pub fn filtered_entries(&self) -> Vec<&VaultEntryInfo> {
        let query = self.search_text.trim().to_ascii_lowercase();
        self.entries
            .iter()
            .filter(|entry| {
                if let Some(ref tag) = self.tag_filter {
                    if !entry.matches_tag(tag) {
                        return false;
                    }
                }
                if let Some(ref kind) = self.kind_filter {
                    if entry.kind.as_deref() != Some(kind.as_str()) {
                        return false;
                    }
                }
                if query.is_empty() {
                    return true;
                }
                let in_name = entry.name.to_ascii_lowercase().contains(&query);
                let in_desc = entry
                    .description
                    .as_deref()
                    .is_some_and(|d| d.to_ascii_lowercase().contains(&query));
                let in_kind = entry
                    .kind
                    .as_deref()
                    .is_some_and(|k| k.to_ascii_lowercase().contains(&query));
                let in_expects = entry
                    .expects
                    .as_deref()
                    .is_some_and(|e| e.to_ascii_lowercase().contains(&query));
                let in_target = entry
                    .receiver_target
                    .as_deref()
                    .is_some_and(|rt| rt.to_ascii_lowercase().contains(&query));
                let in_tags = entry
                    .tags
                    .iter()
                    .any(|t| t.to_ascii_lowercase().contains(&query));
                let in_receivers = entry.receivers.iter().any(|r| {
                    r.target.to_ascii_lowercase().contains(&query)
                        || r.tags
                            .iter()
                            .any(|t| t.to_ascii_lowercase().contains(&query))
                });
                in_name || in_desc || in_kind || in_expects || in_target || in_tags || in_receivers
            })
            .collect()
    }

    /// Return the currently selected entry metadata, if any.
    pub fn selected_entry_info(&self) -> Option<&VaultEntryInfo> {
        let name = self.selected_entry.as_deref()?;
        self.entries.iter().find(|e| e.name == name)
    }

    /// Select an entry by name (or clear selection).
    pub fn select_entry(&mut self, name: Option<String>) {
        self.selected_entry = name;
    }

    /// Close and zeroize the active dialog.
    pub fn close_dialog(&mut self) {
        self.dialog_pin_revealed = false;
        self.active_dialog.zeroize_sensitive();
        self.active_dialog = ActiveDialog::None;
        self.unlock_live.clear();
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

    /// Open the View Secret PIN prompt for the selected entry.
    pub fn open_view_secret_prompt(&mut self) {
        let Some(name) = self.selected_entry.clone() else {
            self.status_banner = Some(StatusBanner::error("Select an entry first."));
            return;
        };
        self.close_dialog();
        self.active_dialog = ActiveDialog::ViewSecretPrompt {
            entry_name: name,
            pin: Zeroizing::new(String::new()),
            error: None,
        };
    }

    /// Open the Add Entry dialog.
    pub fn open_add_dialog(&mut self) {
        self.close_dialog();
        self.active_dialog = ActiveDialog::AddEntry(AddEntryForm::new());
    }

    /// Open the Update Entry dialog for the selected entry.
    pub fn open_update_dialog(&mut self) {
        let Some(info) = self.selected_entry_info().cloned() else {
            self.status_banner = Some(StatusBanner::error("Select an entry first."));
            return;
        };
        self.close_dialog();
        self.active_dialog = ActiveDialog::UpdateEntry(UpdateEntryForm::from_entry(&info));
    }

    /// Open the Remove Entry dialog for the selected entry.
    pub fn open_remove_dialog(&mut self) {
        let Some(name) = self.selected_entry.clone() else {
            self.status_banner = Some(StatusBanner::error("Select an entry first."));
            return;
        };
        self.close_dialog();
        self.active_dialog = ActiveDialog::RemoveEntry {
            entry_name: name,
            step: DialogStep::Form,
            pin: Zeroizing::new(String::new()),
            confirmed: false,
            error: None,
        };
    }

    /// Open the Repin Vault dialog.
    pub fn open_repin_dialog(&mut self) {
        if self.entries.is_empty() {
            self.status_banner = Some(StatusBanner::error("Vault is empty."));
            return;
        }
        self.close_dialog();
        self.active_dialog = ActiveDialog::Repin {
            old_pin: Zeroizing::new(String::new()),
            new_pin: Zeroizing::new(String::new()),
            confirm_pin: Zeroizing::new(String::new()),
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
            match decrypt_entry(&self.vault_dir, name, pin, outer) {
                Ok(rec) => {
                    any_decrypted = true;
                    let entry_tags = self
                        .entries
                        .iter()
                        .find(|e| e.name == *name)
                        .map(|e| e.tags.as_slice())
                        .unwrap_or(&[]);
                    let selected = pin_vault_core::delivery::filter_receivers(
                        &rec.receivers,
                        entry_tags,
                        targets,
                        tags,
                    );
                    if selected.is_empty() {
                        results.push(EntryUnlockStatus {
                            name: name.clone(),
                            outcome: EntryUnlockOutcome::SkippedNoReceiver,
                        });
                    } else if selected.len() == 1 {
                        match deliverer.deliver(name, &selected[0].argv, &rec.secret) {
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
                            match deliverer.deliver(name, &recv.argv, &rec.secret) {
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

    /// Decrypt the selected entry for masked viewing and start the 30-second auto-clear timer.
    pub fn submit_view_secret_prompt(
        &mut self,
        outer: &dyn OuterLayer,
        now: Instant,
    ) -> Result<(), CoreError> {
        let (entry_name, pin_text) = match &mut self.active_dialog {
            ActiveDialog::ViewSecretPrompt {
                entry_name,
                pin,
                error,
            } => {
                *error = None;
                (entry_name.clone(), std::mem::take(&mut *pin))
            }
            _ => return Ok(()),
        };

        if pin_text.is_empty() {
            self.dialog_pin_revealed = false;
            if let ActiveDialog::ViewSecretPrompt { error, .. } = &mut self.active_dialog {
                *error = Some("Enter a PIN.".into());
            }
            return Err(CoreError::AuthFailed("no PIN given".into()));
        }

        let pin = PinBuffer::from_string((*pin_text).clone());
        drop(pin_text);

        let rec_res = decrypt_entry(&self.vault_dir, &entry_name, &pin, outer);
        drop(pin);

        self.dialog_pin_revealed = false;
        match rec_res {
            Ok(rec) => {
                self.clear_viewed_secret();
                self.viewed_secret = Some(ViewedSecretState::from_record(
                    entry_name.clone(),
                    rec,
                    now,
                ));
                self.close_dialog();
                self.status_banner = Some(StatusBanner::info(format!(
                    "Decrypted '{entry_name}' (masked). Auto-clears in 30 seconds."
                )));
                Ok(())
            }
            Err(err) => {
                if let ActiveDialog::ViewSecretPrompt { error, .. } = &mut self.active_dialog {
                    *error = Some(friendly_error_message(&err));
                }
                Err(err)
            }
        }
    }

    /// Toggle masked/revealed state for the active viewed secret and reset its 30s deadline on reveal.
    pub fn toggle_reveal_secret(&mut self, now: Instant) {
        if let Some(ref mut view) = self.viewed_secret {
            view.revealed = !view.revealed;
            if view.revealed {
                view.expires_at = now + SECRET_AUTO_CLEAR_DURATION;
            }
        }
    }

    /// Copy the viewed UTF-8 secret to clipboard and schedule a 30-second clipboard clear.
    pub fn copy_viewed_secret(&mut self, now: Instant) -> Option<String> {
        let view = self.viewed_secret.as_ref()?;
        let Some(ref text) = view.secret_utf8 else {
            self.status_banner = Some(StatusBanner::error(
                "Binary secret cannot be copied as UTF-8 text.",
            ));
            return None;
        };
        self.clipboard_dirty = true;
        self.clipboard_clear_at = Some(now + SECRET_AUTO_CLEAR_DURATION);
        self.status_banner = Some(StatusBanner::info(
            "Secret copied to clipboard. Clipboard clears in 30 seconds.",
        ));
        Some((**text).clone())
    }

    /// Clear and zeroize the viewed secret immediately.
    pub fn clear_viewed_secret(&mut self) {
        if let Some(mut view) = self.viewed_secret.take() {
            view.clear_secrets();
        }
    }

    fn request_clipboard_wipe(&mut self) {
        self.clipboard_dirty = false;
        self.clipboard_clear_at = None;
        self.pending_clipboard_wipe = true;
        self.clipboard_wipe_count += 1;
    }

    /// Consume the pending clipboard-wipe request so the UI can clear the OS clipboard.
    pub fn take_clipboard_wipe_request(&mut self) -> bool {
        let pending = self.pending_clipboard_wipe;
        self.pending_clipboard_wipe = false;
        pending
    }

    /// Immediately clear any viewed secret and request an OS clipboard wipe.
    pub fn wipe_clipboard_now(&mut self) {
        self.clear_viewed_secret();
        self.request_clipboard_wipe();
        self.status_banner = Some(StatusBanner::info(
            "Cleared viewed secret and requested clipboard wipe.",
        ));
    }

    /// Return remaining seconds before the clipboard auto-clears, if dirty.
    pub fn clipboard_remaining_secs(&self, now: Instant) -> Option<u64> {
        if !self.clipboard_dirty {
            return None;
        }
        self.clipboard_clear_at
            .map(|deadline| deadline.saturating_duration_since(now).as_secs())
    }

    /// Advance time-based auto-clear deadlines for viewed secrets and clipboard contents.
    pub fn tick(&mut self, now: Instant) {
        self.poll_update_check();

        let secret_expired = self
            .viewed_secret
            .as_ref()
            .is_some_and(|v| now >= v.expires_at);
        if secret_expired {
            self.clear_viewed_secret();
            self.status_banner = Some(StatusBanner::info(
                "Viewed secret cleared after 30-second timeout.",
            ));
        }

        if self.clipboard_dirty
            && self.clipboard_clear_at.is_some_and(|deadline| now >= deadline)
        {
            self.request_clipboard_wipe();
            self.status_banner = Some(StatusBanner::info(
                "Clipboard cleared after 30-second timeout.",
            ));
        }

        match self.status_banner.as_ref() {
            Some(banner) => {
                let key = (banner.kind, banner.message.clone());
                if self.status_banner_key.as_ref() != Some(&key) {
                    self.status_banner_key = Some(key);
                    self.status_banner_shown_at = Some(now);
                } else if self
                    .status_banner_shown_at
                    .is_some_and(|shown_at| now.saturating_duration_since(shown_at) >= TOAST_AUTO_DISMISS_DURATION)
                {
                    self.status_banner = None;
                    self.status_banner_shown_at = None;
                    self.status_banner_key = None;
                }
            }
            None => {
                self.status_banner_shown_at = None;
                self.status_banner_key = None;
            }
        }
    }

    /// Return true when a countdown timer is active and needs periodic repainting.
    pub fn has_active_timers(&self) -> bool {
        self.viewed_secret.is_some()
            || self.clipboard_dirty
            || self.update_check_rx.is_some()
            || self.manual_update_check_rx.is_some()
            || self.status_banner.is_some()
    }

    /// Zeroize all secrets/PINs and request clipboard wipe if any secret was copied.
    pub fn on_exit(&mut self) {
        self.clear_viewed_secret();
        self.close_dialog();
        if self.clipboard_dirty {
            self.request_clipboard_wipe();
        }
    }

    /// Validate Step 1 fields of the Add Entry dialog and advance to the vault PIN step.
    pub fn advance_add_entry(&mut self) -> Result<(), CoreError> {
        self.dialog_pin_revealed = false;
        let is_empty_vault = self.entries.is_empty();
        let res = match &mut self.active_dialog {
            ActiveDialog::AddEntry(form) => {
                form.error = None;
                form.reset_reveal_flags();
                form.sync_receiver_mode();
                form.field_errors = validate_add_fields_inline(
                    &self.vault_dir,
                    form,
                    is_empty_vault,
                    &mut self.receiver_probe_cache,
                );
                validate_add_entry_form(&self.vault_dir, form).map(|_| ())
            }
            _ => return Ok(()),
        };
        if let ActiveDialog::AddEntry(ref mut form) = self.active_dialog {
            match res {
                Ok(()) => {
                    form.clear_pins();
                    form.reset_reveal_flags();
                    form.field_errors = FieldErrors::default();
                    form.error = None;
                    form.step = DialogStep::Pin;
                }
                Err(ref err) => {
                    form.reset_reveal_flags();
                    if form.field_errors.receiver.is_some() || form.field_errors.expects.is_some() {
                        form.delivery_section_open = true;
                    }
                    if form.field_errors.kind.is_some() || form.field_errors.tags.is_some() || form.field_errors.note.is_some() {
                        form.org_section_open = true;
                    }
                    form.error = Some(friendly_error_message(err));
                }
            }
        }
        res
    }

    /// Return from the PIN step to Step 1 of Add Entry, preserving form fields and zeroizing PINs.
    pub fn back_add_entry(&mut self) {
        self.dialog_pin_revealed = false;
        if let ActiveDialog::AddEntry(ref mut form) = self.active_dialog {
            form.clear_pins();
            form.reset_reveal_flags();
            form.field_errors.pin = None;
            form.field_errors.confirm_pin = None;
            form.error = None;
            form.step = DialogStep::Form;
        }
    }

    /// Validate and store a new entry from Step 2 of the Add Entry dialog.
    pub fn submit_add_entry(&mut self, outer: &dyn OuterLayer) -> Result<(), CoreError> {
        self.dialog_pin_revealed = false;
        let res = self.try_add_entry(outer);
        if let Err(ref err) = res {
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
        res
    }

    fn try_add_entry(&mut self, outer: &dyn OuterLayer) -> Result<(), CoreError> {
        let (validated, pin_text, confirm_text) = match &mut self.active_dialog {
            ActiveDialog::AddEntry(form) => {
                form.error = None;
                if form.step != DialogStep::Pin {
                    return Err(CoreError::InvalidInput(
                        "complete entry fields before submitting PIN".into(),
                    ));
                }
                let pin_text = std::mem::take(&mut form.pin);
                let confirm_text = std::mem::take(&mut form.confirm_pin);
                let validated = validate_add_entry_form(&self.vault_dir, form)?;
                (validated, pin_text, confirm_text)
            }
            _ => return Ok(()),
        };

        let pin = PinBuffer::from_string((*pin_text).clone());
        let confirm = PinBuffer::from_string((*confirm_text).clone());
        drop(pin_text);
        drop(confirm_text);

        if pin.is_empty() {
            return Err(CoreError::AuthFailed("no PIN given".into()));
        }

        let existing_names: Vec<String> = self.entries.iter().map(|e| e.name.clone()).collect();
        if existing_names.is_empty() {
            if pin.char_count()? < MIN_NEW_PIN_CHARS {
                return Err(CoreError::InvalidInput(format!(
                    "PIN must be at least {MIN_NEW_PIN_CHARS} characters"
                )));
            }
            if pin != confirm {
                return Err(CoreError::InvalidInput("PIN confirmation does not match".into()));
            }
        } else {
            let _ = verify_pin_any(&self.vault_dir, &existing_names, &pin, outer)?;
        }

        encrypt_and_store_entry_receivers(
            &self.vault_dir,
            &validated.name,
            &pin,
            &validated.receivers,
            &validated.secret,
            validated.note.as_str(),
            &validated.meta,
            outer,
        )?;

        let name = validated.name;
        self.close_dialog();
        self.refresh()?;
        self.selected_entry = Some(name.clone());
        self.status_banner = Some(StatusBanner::success(format!("Added entry '{name}'.")));
        Ok(())
    }

    /// Validate Step 1 fields of the Update Entry dialog and advance to the vault PIN step.
    pub fn advance_update_entry(&mut self) -> Result<(), CoreError> {
        self.dialog_pin_revealed = false;
        let res = match &mut self.active_dialog {
            ActiveDialog::UpdateEntry(form) => {
                form.error = None;
                form.reset_reveal_flags();
                form.sync_receiver_mode();
                form.field_errors =
                    validate_update_fields_inline(form, &mut self.receiver_probe_cache);
                validate_update_entry_form(form).map(|_| ())
            }
            _ => return Ok(()),
        };
        if let ActiveDialog::UpdateEntry(ref mut form) = self.active_dialog {
            match res {
                Ok(()) => {
                    form.clear_pins();
                    form.reset_reveal_flags();
                    form.field_errors = FieldErrors::default();
                    form.error = None;
                    form.step = DialogStep::Pin;
                }
                Err(ref err) => {
                    form.reset_reveal_flags();
                    if form.field_errors.receiver.is_some() || form.field_errors.expects.is_some() || form.field_errors.secret.is_some() || form.field_errors.note.is_some() {
                        form.delivery_section_open = true;
                    }
                    form.error = Some(friendly_error_message(err));
                }
            }
        }
        res
    }

    /// Return from the PIN step to Step 1 of Update Entry, preserving form fields and zeroizing PIN.
    pub fn back_update_entry(&mut self) {
        self.dialog_pin_revealed = false;
        if let ActiveDialog::UpdateEntry(ref mut form) = self.active_dialog {
            form.clear_pins();
            form.reset_reveal_flags();
            form.field_errors.pin = None;
            form.error = None;
            form.step = DialogStep::Form;
        }
    }

    /// Validate and update an existing entry from Step 2 of the Update Entry dialog.
    pub fn submit_update_entry(&mut self, outer: &dyn OuterLayer) -> Result<(), CoreError> {
        self.dialog_pin_revealed = false;
        let res = self.try_update_entry(outer);
        if let Err(ref err) = res {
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
        res
    }

    fn try_update_entry(&mut self, outer: &dyn OuterLayer) -> Result<(), CoreError> {
        let (validated, pin_text) = match &mut self.active_dialog {
            ActiveDialog::UpdateEntry(form) => {
                form.error = None;
                if form.step != DialogStep::Pin {
                    return Err(CoreError::InvalidInput(
                        "complete entry fields before submitting PIN".into(),
                    ));
                }
                let pin_text = std::mem::take(&mut form.pin);
                let validated = validate_update_entry_form(form)?;
                (validated, pin_text)
            }
            _ => return Ok(()),
        };

        if pin_text.is_empty() {
            return Err(CoreError::AuthFailed("no PIN given".into()));
        }
        let pin = PinBuffer::from_string((*pin_text).clone());
        drop(pin_text);

        let existing = decrypt_entry(&self.vault_dir, &validated.entry_name, &pin, outer)?;
        let final_secret = validated.new_secret.unwrap_or_else(|| existing.secret.clone());
        let final_receivers = validated
            .new_receivers
            .unwrap_or_else(|| existing.receivers.clone());
        let final_note = if validated.replace_note {
            validated.note
        } else {
            let mut z = Zeroizing::new(String::with_capacity(existing.note.len()));
            z.push_str(existing.note.as_str());
            z
        };

        let meta = EntryMetadata::new_v2(
            !final_receivers.is_empty(),
            validated.kind,
            validated.description,
            validated.tags,
            validated.expects,
            validated.receiver_target,
        )?;

        encrypt_and_store_entry_receivers(
            &self.vault_dir,
            &validated.entry_name,
            &pin,
            &final_receivers,
            &final_secret,
            final_note.as_str(),
            &meta,
            outer,
        )?;

        let entry_name = validated.entry_name;
        self.close_dialog();
        self.refresh()?;
        self.selected_entry = Some(entry_name.clone());
        self.status_banner = Some(StatusBanner::success(format!("Updated entry '{entry_name}'.")));
        Ok(())
    }

    /// Require confirmation checkbox in Step 1 of Remove Entry and advance to the vault PIN step.
    pub fn advance_remove_entry(&mut self) -> Result<(), CoreError> {
        self.dialog_pin_revealed = false;
        if let ActiveDialog::RemoveEntry {
            step,
            pin,
            confirmed,
            error,
            ..
        } = &mut self.active_dialog
        {
            *error = None;
            if !*confirmed {
                *error = Some("Check confirmation before removing this entry.".into());
                return Err(CoreError::InvalidInput("removal not confirmed".into()));
            }
            pin.zeroize();
            *step = DialogStep::Pin;
        }
        Ok(())
    }

    /// Return from the PIN step to Step 1 of Remove Entry, preserving confirmation and zeroizing PIN.
    pub fn back_remove_entry(&mut self) {
        self.dialog_pin_revealed = false;
        if let ActiveDialog::RemoveEntry {
            step,
            pin,
            error,
            ..
        } = &mut self.active_dialog
        {
            pin.zeroize();
            *error = None;
            *step = DialogStep::Form;
        }
    }

    /// Validate and remove the selected entry from Step 2 of the Remove Entry dialog.
    pub fn submit_remove_entry(&mut self, outer: &dyn OuterLayer) -> Result<(), CoreError> {
        self.dialog_pin_revealed = false;
        let (entry_name, step, confirmed, pin_text) = match &mut self.active_dialog {
            ActiveDialog::RemoveEntry {
                entry_name,
                step,
                pin,
                confirmed,
                error,
            } => {
                *error = None;
                (
                    entry_name.clone(),
                    *step,
                    *confirmed,
                    std::mem::take(&mut *pin),
                )
            }
            _ => return Ok(()),
        };

        if step != DialogStep::Pin {
            if let ActiveDialog::RemoveEntry { error, .. } = &mut self.active_dialog {
                *error = Some("Confirm removal before entering PIN.".into());
            }
            return Err(CoreError::InvalidInput("removal not confirmed".into()));
        }
        if !confirmed {
            if let ActiveDialog::RemoveEntry { error, .. } = &mut self.active_dialog {
                *error = Some("Check confirmation before removing this entry.".into());
            }
            return Err(CoreError::InvalidInput("removal not confirmed".into()));
        }
        if pin_text.is_empty() {
            if let ActiveDialog::RemoveEntry { error, .. } = &mut self.active_dialog {
                *error = Some("Enter a PIN.".into());
            }
            return Err(CoreError::AuthFailed("no PIN given".into()));
        }

        let pin = PinBuffer::from_string((*pin_text).clone());
        drop(pin_text);

        let res = remove_entry(&self.vault_dir, &entry_name, &pin, outer);
        drop(pin);

        match res {
            Ok(()) => {
                if self
                    .viewed_secret
                    .as_ref()
                    .is_some_and(|v| v.entry_name == entry_name)
                {
                    self.clear_viewed_secret();
                }
                self.close_dialog();
                self.refresh()?;
                self.status_banner =
                    Some(StatusBanner::success(format!("Removed entry '{entry_name}'.")));
                Ok(())
            }
            Err(err) => {
                if let ActiveDialog::RemoveEntry { error, .. } = &mut self.active_dialog {
                    *error = Some(friendly_error_message(&err));
                }
                Err(err)
            }
        }
    }

    /// Validate and atomically re-encrypt all entries under a new PIN.
    pub fn submit_repin(&mut self, outer: &dyn OuterLayer) -> Result<(), CoreError> {
        self.dialog_pin_revealed = false;
        let res = self.try_repin(outer);
        if let Err(ref err) = res {
            let msg = friendly_error_message(err);
            if let ActiveDialog::Repin {
                old_pin,
                new_pin,
                confirm_pin,
                error,
            } = &mut self.active_dialog
            {
                old_pin.zeroize();
                new_pin.zeroize();
                confirm_pin.zeroize();
                *error = Some(msg);
            }
        }
        res
    }

    fn try_repin(&mut self, outer: &dyn OuterLayer) -> Result<(), CoreError> {
        let (old_text, new_text, confirm_text) = match &mut self.active_dialog {
            ActiveDialog::Repin {
                old_pin,
                new_pin,
                confirm_pin,
                error,
            } => {
                *error = None;
                (
                    std::mem::take(&mut *old_pin),
                    std::mem::take(&mut *new_pin),
                    std::mem::take(&mut *confirm_pin),
                )
            }
            _ => return Ok(()),
        };

        let old_pin = PinBuffer::from_string((*old_text).clone());
        let new_pin = PinBuffer::from_string((*new_text).clone());
        let confirm_pin = PinBuffer::from_string((*confirm_text).clone());
        drop(old_text);
        drop(new_text);
        drop(confirm_text);

        if old_pin.is_empty() {
            return Err(CoreError::AuthFailed("no current PIN given".into()));
        }
        if new_pin.char_count()? < MIN_NEW_PIN_CHARS {
            return Err(CoreError::InvalidInput(format!(
                "new PIN must be at least {MIN_NEW_PIN_CHARS} characters"
            )));
        }
        if new_pin != confirm_pin {
            return Err(CoreError::InvalidInput(
                "new PIN confirmation does not match".into(),
            ));
        }

        let count = repin_all(&self.vault_dir, &old_pin, &new_pin, outer)?;
        self.close_dialog();
        self.refresh()?;
        self.status_banner = Some(StatusBanner::success(format!(
            "Re-encrypted {count} entry(s) with the new PIN."
        )));
        Ok(())
    }
}

impl Drop for VaultUiState {
    fn drop(&mut self) {
        self.on_exit();
    }
}

/// Helper extension on `CoreError` summary message inside GUI state (never changes `pin-vault-core`).
trait CoreErrorExt {
    #[allow(non_snake_case)]
    fn ExecutionErrorSummary(failures: usize) -> CoreError;
}

impl CoreErrorExt for CoreError {
    fn ExecutionErrorSummary(failures: usize) -> CoreError {
        CoreError::Io(format!("{failures} receiver(s) failed during unlock"))
    }
}

/// Outcome of the Mode 2 graphical PIN prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinPromptOutcome {
    Submitted,
    Cancelled,
}

/// Headless-testable state machine for Mode 2 (`--prompt-pin`).
pub struct PinPromptState {
    pub title: String,
    pub entries: Option<usize>,
    pub pin_input: Zeroizing<String>,
    pub pin_revealed: bool,
    pub error: Option<String>,
    pub outcome: Option<PinPromptOutcome>,
    pub exit_code: i32,
    pub should_close: bool,
}

impl PinPromptState {
    pub fn new(title: String, entries: Option<usize>) -> Self {
        Self {
            title,
            entries,
            pin_input: Zeroizing::new(String::new()),
            pin_revealed: false,
            error: None,
            outcome: None,
            exit_code: ExitCode::AuthFailed.as_i32(),
            should_close: false,
        }
    }

    /// Submit entered PIN to `writer`, flush, and immediately zeroize the buffer.
    pub fn submit(&mut self, writer: &mut dyn Write) -> bool {
        self.pin_revealed = false;
        if self.pin_input.is_empty() {
            self.error = Some("Enter a PIN.".to_string());
            return false;
        }
        let res = (|| -> std::io::Result<()> {
            writer.write_all(self.pin_input.as_bytes())?;
            writer.write_all(b"\n")?;
            writer.flush()
        })();
        self.pin_input.zeroize();

        match res {
            Ok(()) => {
                self.error = None;
                self.outcome = Some(PinPromptOutcome::Submitted);
                self.exit_code = ExitCode::Success.as_i32();
                self.should_close = true;
                true
            }
            Err(err) => {
                self.error = Some(format!("Failed writing PIN to stdout: {err}"));
                self.exit_code = ExitCode::ExecutionOrIo.as_i32();
                false
            }
        }
    }

    /// Cancel prompt without writing to stdout and immediately zeroize the buffer.
    pub fn cancel(&mut self) {
        self.pin_revealed = false;
        self.pin_input.zeroize();
        if self.outcome.is_none() {
            self.outcome = Some(PinPromptOutcome::Cancelled);
            self.exit_code = ExitCode::AuthFailed.as_i32();
        }
        self.should_close = true;
    }

    /// Ensure buffers are zeroized and unresolved exits use code `77`.
    pub fn on_exit(&mut self) {
        self.pin_revealed = false;
        self.pin_input.zeroize();
        if self.outcome.is_none() {
            self.outcome = Some(PinPromptOutcome::Cancelled);
            self.exit_code = ExitCode::AuthFailed.as_i32();
        }
    }
}

impl Drop for PinPromptState {
    fn drop(&mut self) {
        self.pin_input.zeroize();
    }
}

/// Per-receiver or per-entry delivery state tracked during Mode 3 (`--unlock-on-logon`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogonDeliveryStatus {
    Delivering,
    Delivered,
    Skipped,
    Failed(String),
}

/// Phase of Mode 3 (`--unlock-on-logon`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogonPhase {
    EmptyNotice { started_at: Instant },
    PromptPin { attempts_used: u8, max_attempts: u8, error: Option<String> },
    Error { title: String, message: String, exit_code: i32 },
    Done,
}

/// Headless-testable state machine for Mode 3 (`--unlock-on-logon`).
pub struct LogonState {
    pub vault_dir: Option<PathBuf>,
    pub entries: Vec<VaultEntryInfo>,
    pub pin_input: Zeroizing<String>,
    pub pin_revealed: bool,
    pub phase: LogonPhase,
    pub exit_code: i32,
    pub should_close: bool,
    async_outer: Option<std::sync::Arc<dyn OuterLayer>>,
    active_worker: Option<crate::worker::WorkerHandle>,
    pub progress_message: Option<String>,
    pub delivery_statuses: Vec<(String, LogonDeliveryStatus)>,
    pub output_buffer: crate::worker::CapturedOutputBuffer,
    pub output_filter: crate::kit::primitives::OutputFilter,
    pub output_expanded: bool,
    pub last_batch_summary: Option<String>,
}

impl LogonState {
    fn new_shell(vault_dir: Option<PathBuf>, entries: Vec<VaultEntryInfo>, phase: LogonPhase, exit_code: i32) -> Self {
        Self {
            vault_dir, entries, pin_input: Zeroizing::new(String::new()), pin_revealed: false,
            phase, exit_code, should_close: false, async_outer: None, active_worker: None,
            progress_message: None, delivery_statuses: Vec::new(),
            output_buffer: crate::worker::CapturedOutputBuffer::new(),
            output_filter: crate::kit::primitives::OutputFilter::All, output_expanded: false,
            last_batch_summary: None,
        }
    }

    /// Initialize logon unlock state from a vault directory without prompting for PIN.
    pub fn from_vault_result(vault_res: Result<PathBuf, CoreError>, now: Instant) -> Self {
        match vault_res {
            Err(err) => {
                let code = err.exit_code().as_i32();
                Self::new_shell(None, Vec::new(), LogonPhase::Error { title: "Vault Error".into(), message: friendly_error_message(&err), exit_code: code }, code)
            }
            Ok(dir) => match MetaStore::list_entries(&dir) {
                Err(err) => {
                    let code = err.exit_code().as_i32();
                    Self::new_shell(Some(dir), Vec::new(), LogonPhase::Error { title: "Vault Read Error".into(), message: friendly_error_message(&err), exit_code: code }, code)
                }
                Ok(entries) if entries.is_empty() => Self::new_shell(Some(dir), entries, LogonPhase::EmptyNotice { started_at: now }, ExitCode::Success.as_i32()),
                Ok(entries) => Self::new_shell(Some(dir), entries, LogonPhase::PromptPin { attempts_used: 0, max_attempts: 3, error: None }, ExitCode::AuthFailed.as_i32()),
            },
        }
    }

    pub fn set_async_outer(&mut self, outer: std::sync::Arc<dyn OuterLayer>) { self.async_outer = Some(outer); }
    pub fn has_async_outer(&self) -> bool { self.async_outer.is_some() }
    pub fn is_unlocking(&self) -> bool { self.active_worker.is_some() }

    fn upsert_delivery_status(&mut self, label: String, status: LogonDeliveryStatus) {
        if let Some(existing) = self.delivery_statuses.iter_mut().find(|(l, _)| *l == label) {
            existing.1 = status;
        } else {
            self.delivery_statuses.push((label, status));
        }
    }

    /// Launch a non-blocking unlock worker using `DeliveryOptions::gui()`.
    pub fn start_unlock_async(&mut self, outer: std::sync::Arc<dyn OuterLayer>, ctx: Option<eframe::egui::Context>) -> bool {
        use crate::kit::primitives::OutputFilter;
        use crate::worker::{spawn_unlock_entries, UnlockRequest};
        use pin_vault_core::delivery::DeliveryOptions;
        if self.is_unlocking() { return false; }
        self.pin_revealed = false;
        let LogonPhase::PromptPin { attempts_used, max_attempts, .. } = self.phase else { return false; };
        if self.pin_input.is_empty() {
            self.phase = LogonPhase::PromptPin { attempts_used, max_attempts, error: Some("Enter a PIN.".into()) };
            return false;
        }
        let Some(vault_dir) = self.vault_dir.clone() else { return false; };
        let pin = PinBuffer::from_string(std::mem::take(&mut *self.pin_input));
        let entry_names = self.entries.iter().map(|e| e.name.clone()).collect();
        self.output_buffer.clear();
        self.delivery_statuses.clear();
        self.output_filter = OutputFilter::All;
        self.output_expanded = false;
        self.last_batch_summary = None;
        self.progress_message = Some("Decrypting...".into());
        self.phase = LogonPhase::PromptPin { attempts_used, max_attempts, error: None };
        let req = UnlockRequest { vault_dir, entry_names, pin, targets: Vec::new(), tags: Vec::new(), options: DeliveryOptions::gui() };
        self.active_worker = Some(spawn_unlock_entries(req, outer, ctx));
        true
    }

    /// Submit entered PIN through the configured async worker backend.
    pub fn submit_pin_async(&mut self, ctx: Option<eframe::egui::Context>) -> bool {
        self.async_outer.clone().is_some_and(|outer| self.start_unlock_async(outer, ctx))
    }

    /// Poll streaming progress, `DeliveryEvent`, and completion updates from the active worker.
    pub fn poll_worker(&mut self) -> bool {
        use crate::worker::{UnlockEntryStatus as St, WorkerResult, WorkerUpdate as Upd};
        use pin_vault_core::delivery::{format_delivery_label, DeliveryEvent as Ev};

        let Some(ref mut handle) = self.active_worker else { return false; };
        let updates = handle.poll();
        let still_running = handle.is_running();
        let mut finished = None;
        for upd in updates {
            match upd {
                Upd::Progress { message, .. } => self.progress_message = Some(message),
                Upd::Delivery(Ev::Started { entry, target }) => {
                    let lbl = format_delivery_label(&entry, &target);
                    self.progress_message = Some(format!("Delivering {lbl}..."));
                    self.upsert_delivery_status(lbl, LogonDeliveryStatus::Delivering);
                }
                Upd::Delivery(Ev::Output(chunk)) => self.output_buffer.push_chunk(&chunk),
                Upd::Delivery(Ev::Finished { entry, target, result }) => {
                    let lbl = format_delivery_label(&entry, &target);
                    match result {
                        Ok(()) => self.upsert_delivery_status(lbl, LogonDeliveryStatus::Delivered),
                        Err(e) => {
                            self.output_expanded = true;
                            self.upsert_delivery_status(lbl, LogonDeliveryStatus::Failed(friendly_error_message(&e)));
                        }
                    }
                }
                Upd::Finished(WorkerResult::Unlock(res)) => finished = Some(res),
                _ => {}
            }
        }
        if finished.is_none() && still_running { return false; }

        self.active_worker = None;
        self.progress_message = None;
        let Some(res) = finished else {
            self.exit_code = ExitCode::ExecutionOrIo.as_i32();
            self.phase = LogonPhase::Error { title: "Unlock failed".into(), message: "Worker exited unexpectedly.".into(), exit_code: self.exit_code };
            return true;
        };
        let (attempts_used, max_attempts) = match self.phase {
            LogonPhase::PromptPin { attempts_used, max_attempts, .. } => (attempts_used, max_attempts),
            _ => (0, 3),
        };
        match res {
            Err(err @ CoreError::OuterLayer(_)) => {
                self.exit_code = err.exit_code().as_i32();
                self.phase = LogonPhase::Error { title: "Device protection unavailable".into(), message: friendly_error_message(&err), exit_code: self.exit_code };
            }
            Err(err @ CoreError::AuthFailed(_)) => {
                let next = attempts_used.saturating_add(1);
                if next < max_attempts {
                    let rem = max_attempts.saturating_sub(next);
                    let noun = if rem == 1 { "attempt" } else { "attempts" };
                    self.phase = LogonPhase::PromptPin { attempts_used: next, max_attempts, error: Some(format!("Incorrect PIN. {rem} {noun} left.")) };
                } else {
                    self.exit_code = err.exit_code().as_i32();
                    self.phase = LogonPhase::Error { title: "Unlock failed".into(), message: format!("Incorrect PIN after {max_attempts} attempts. {}", friendly_error_message(&err)), exit_code: self.exit_code };
                }
            }
            Err(err) => {
                self.exit_code = err.exit_code().as_i32();
                self.phase = LogonPhase::Error { title: "Unlock failed".into(), message: friendly_error_message(&err), exit_code: self.exit_code };
            }
            Ok(batch) => {
                let mut failures = Vec::new();
                for o in &batch.outcomes {
                    match &o.status {
                        St::Skipped => self.upsert_delivery_status(o.entry.clone(), LogonDeliveryStatus::Skipped),
                        St::Delivered if o.receivers.is_empty() => self.upsert_delivery_status(o.entry.clone(), LogonDeliveryStatus::Delivered),
                        St::Failed(msg) if o.receivers.is_empty() => {
                            self.upsert_delivery_status(o.entry.clone(), LogonDeliveryStatus::Failed(msg.clone()));
                            failures.push(format!("{}: {msg}", o.entry));
                        }
                        St::Failed(_) => {
                            for r in &o.receivers {
                                if let Err(e) = &r.result {
                                    failures.push(format!("{}: {}", format_delivery_label(&o.entry, &r.target), friendly_error_message(e)));
                                }
                            }
                        }
                        St::Delivered => {}
                    }
                }
                let (del, skp) = (batch.delivered_count(), batch.skipped_count());
                self.last_batch_summary = Some(if skp > 0 { format!("{del} delivered, {skp} skipped") } else { format!("{del} delivered") });
                if !batch.has_failures() {
                    self.output_expanded = false;
                    self.output_buffer.clear();
                    self.exit_code = ExitCode::Success.as_i32();
                    self.phase = LogonPhase::Done;
                    self.should_close = true;
                } else {
                    self.output_expanded = true;
                    self.exit_code = ExitCode::ExecutionOrIo.as_i32();
                    self.phase = LogonPhase::Error { title: "Unlock errors".into(), message: failures.join("\n"), exit_code: self.exit_code };
                }
            }
        }
        true
    }

    /// Advance the empty-vault auto-close timer.
    pub fn tick(&mut self, now: Instant) {
        if let LogonPhase::EmptyNotice { started_at } = self.phase {
            if now.saturating_duration_since(started_at) >= LOGON_EMPTY_NOTICE_DURATION {
                self.phase = LogonPhase::Done;
                self.exit_code = ExitCode::Success.as_i32();
                self.should_close = true;
            }
        }
    }

    /// Submit entered PIN and unlock every entry in ASCII order (synchronous fallback for headless mocks).
    pub fn submit_pin(&mut self, outer: &dyn OuterLayer, deliverer: &dyn SecretDeliverer) {
        self.pin_revealed = false;
        let (attempts_used, max_attempts) = match self.phase {
            LogonPhase::PromptPin {
                attempts_used,
                max_attempts,
                ..
            } => (attempts_used, max_attempts),
            _ => return,
        };

        if self.pin_input.is_empty() {
            self.phase = LogonPhase::PromptPin {
                attempts_used,
                max_attempts,
                error: Some("Enter a PIN.".to_string()),
            };
            return;
        }

        let pin_text = std::mem::take(&mut *self.pin_input);
        let pin = PinBuffer::from_string(pin_text);
        let Some(ref vault_dir) = self.vault_dir else {
            return;
        };

        let mut any_decrypted = false;
        let mut failures: Vec<String> = Vec::new();

        for entry in &self.entries {
            match decrypt_entry(vault_dir, &entry.name, &pin, outer) {
                Ok(rec) => {
                    any_decrypted = true;
                    for recv in &rec.receivers {
                        if let Err(err) = deliverer.deliver(&entry.name, &recv.argv, &rec.secret) {
                            let label = if recv.target.is_empty() {
                                entry.name.clone()
                            } else {
                                format!("{} [{}]", entry.name, recv.target)
                            };
                            failures.push(format!("{label}: {}", friendly_error_message(&err)));
                        }
                    }
                }
                Err(err @ CoreError::OuterLayer(_)) => {
                    let code = err.exit_code().as_i32();
                    self.exit_code = code;
                    self.phase = LogonPhase::Error {
                        title: "Outer Layer Failed".to_string(),
                        message: friendly_error_message(&err),
                        exit_code: code,
                    };
                    return;
                }
                Err(err @ CoreError::AuthFailed(_)) if !any_decrypted => {
                    let next_attempt = attempts_used.saturating_add(1);
                    if next_attempt < max_attempts {
                        self.phase = LogonPhase::PromptPin {
                            attempts_used: next_attempt,
                            max_attempts,
                            error: Some(format!(
                                "Wrong PIN (attempt {next_attempt} of {max_attempts})."
                            )),
                        };
                    } else {
                        let code = err.exit_code().as_i32();
                        self.exit_code = code;
                        self.phase = LogonPhase::Error {
                            title: "Unlock Failed".to_string(),
                            message: format!(
                                "Wrong PIN after {max_attempts} attempts. {}",
                                friendly_error_message(&err)
                            ),
                            exit_code: code,
                        };
                    }
                    return;
                }
                Err(err) => {
                    failures.push(format!("{}: {}", entry.name, friendly_error_message(&err)));
                }
            }
        }

        if failures.is_empty() {
            self.exit_code = ExitCode::Success.as_i32();
            self.phase = LogonPhase::Done;
            self.should_close = true;
        } else {
            let code = ExitCode::ExecutionOrIo.as_i32();
            self.exit_code = code;
            self.phase = LogonPhase::Error {
                title: "Unlock Errors".to_string(),
                message: failures.join("\n"),
                exit_code: code,
            };
        }
    }

    /// Dismiss an error or notice or cancel the PIN prompt (no-op while unlocking is in flight).
    pub fn dismiss_or_cancel(&mut self) {
        if self.is_unlocking() {
            return;
        }
        self.pin_revealed = false;
        self.pin_input.zeroize();
        self.output_buffer.clear();
        self.delivery_statuses.clear();
        match &self.phase {
            LogonPhase::EmptyNotice { .. } | LogonPhase::Done => {
                self.exit_code = ExitCode::Success.as_i32();
                self.phase = LogonPhase::Done;
            }
            LogonPhase::Error { exit_code, .. } => {
                self.exit_code = *exit_code;
            }
            LogonPhase::PromptPin { .. } => {
                self.exit_code = ExitCode::AuthFailed.as_i32();
            }
        }
        self.should_close = true;
    }

    /// Zeroize PIN input and RAM output buffers on exit.
    pub fn on_exit(&mut self) {
        self.pin_revealed = false;
        self.pin_input.zeroize();
        self.output_buffer.clear();
    }
}

impl Drop for LogonState {
    fn drop(&mut self) {
        self.pin_input.zeroize();
        self.output_buffer.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::fs;
    use std::sync::Mutex;

    use pin_vault_core::storage::ensure_vault_dir;

    struct XorMockOuter;

    impl OuterLayer for XorMockOuter {
        fn wrap(&self, data: &[u8]) -> Result<Vec<u8>, CoreError> {
            Ok(data.iter().map(|b| b ^ 0x5A).collect())
        }

        fn unwrap(&self, data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
            Ok(Zeroizing::new(data.iter().map(|b| b ^ 0x5A).collect()))
        }

        fn layer_name(&self) -> &'static str {
            "xor-mock"
        }
    }

    struct FailingOuter;

    impl OuterLayer for FailingOuter {
        fn wrap(&self, _data: &[u8]) -> Result<Vec<u8>, CoreError> {
            Err(CoreError::OuterLayer("outer layer locked".into()))
        }

        fn unwrap(&self, _data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
            Err(CoreError::OuterLayer("outer layer locked".into()))
        }

        fn layer_name(&self) -> &'static str {
            "failing-mock"
        }
    }

    type DeliveredItem = (String, Vec<String>, Vec<u8>);

    #[derive(Default)]
    struct MockDeliverer {
        fail_for: Option<String>,
        delivered: Mutex<Vec<DeliveredItem>>,
    }

    impl SecretDeliverer for MockDeliverer {
        fn deliver(
            &self,
            entry_name: &str,
            argv: &[String],
            secret: &SecretBytes,
        ) -> Result<(), CoreError> {
            if self.fail_for.as_deref() == Some(entry_name) {
                return Err(CoreError::ReceiverFailed {
                    entry: entry_name.to_string(),
                    code: Some(3),
                });
            }
            self.delivered.lock().unwrap().push((
                entry_name.to_string(),
                argv.to_vec(),
                secret.as_bytes().to_vec(),
            ));
            Ok(())
        }
    }

    struct FailingWriter;
    impl Write for FailingWriter {
        fn write(&mut self, _buf: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "closed"))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn temp_vault(label: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("pv-gui-{label}-{}-{nanos}", std::process::id()));
        ensure_vault_dir(&dir).unwrap();
        dir
    }

    fn sample_receiver() -> String {
        #[cfg(windows)]
        {
            r"C:\Windows\System32\cmd.exe".to_string()
        }
        #[cfg(not(windows))]
        {
            "/bin/sh".to_string()
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn seed_entry(
        dir: &Path,
        name: &str,
        pin: &str,
        secret: &[u8],
        argv: &[String],
        note: &str,
        kind: Option<&str>,
        desc: Option<&str>,
        tags: &[&str],
    ) {
        let pin_buf = PinBuffer::from_string(pin.to_string());
        let sec = SecretBytes::new(secret.to_vec()).unwrap();
        let meta = EntryMetadata::new_v2(
            !argv.is_empty(),
            kind.map(str::to_string),
            desc.map(str::to_string),
            tags.iter().map(|s| (*s).to_string()).collect(),
            Some("token on stdin".into()),
            Some("service".into()),
        )
        .unwrap();
        pin_vault_core::encrypt_and_store_entry(dir, name, &pin_buf, argv, &sec, note, &meta, &XorMockOuter).unwrap();
    }

    #[test]
    fn filtering_and_selection_work_without_pin() {
        let dir = temp_vault("filter");
        seed_entry(
            &dir,
            "alpha",
            "pin-1234",
            b"sec-a",
            &[sample_receiver()],
            "note a",
            Some("token"),
            Some("GitHub runner"),
            &["ci", "github"],
        );
        seed_entry(
            &dir,
            "beta",
            "pin-1234",
            b"sec-b",
            &[],
            "",
            Some("password"),
            Some("Database root"),
            &["db"],
        );

        let mut state = VaultUiState::load(dir.clone()).unwrap();
        assert_eq!(state.entries.len(), 2);
        assert_eq!(state.selected_entry.as_deref(), Some("alpha"));
        assert_eq!(state.available_tags(), vec!["ci", "db", "github"]);
        assert_eq!(state.available_kinds(), vec!["password", "token"]);

        state.search_text = "database".to_string();
        let filtered = state.filtered_entries();
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].name, "beta");

        state.search_text.clear();
        state.tag_filter = Some("github".to_string());
        assert_eq!(state.filtered_entries().len(), 1);
        assert_eq!(state.filtered_entries()[0].name, "alpha");

        state.tag_filter = None;
        state.kind_filter = Some("password".to_string());
        assert_eq!(state.filtered_entries().len(), 1);
        assert_eq!(state.filtered_entries()[0].name, "beta");

        state.kind_filter = None;
        state.select_entry(Some("beta".to_string()));
        assert_eq!(state.selected_entry_info().unwrap().name, "beta");

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn view_secret_masked_reveal_timer_and_clipboard_wipe() {
        let dir = temp_vault("view");
        seed_entry(
            &dir,
            "alpha",
            "pin-1234",
            b"top-secret-value",
            &[],
            "my note",
            Some("token"),
            None,
            &["ci"],
        );

        let mut state = VaultUiState::load(dir.clone()).unwrap();
        let t0 = Instant::now();

        state.open_view_secret_prompt();
        if let ActiveDialog::ViewSecretPrompt { ref mut pin, .. } = state.active_dialog {
            *pin = Zeroizing::new("wrong-pin".to_string());
        }
        assert!(state.submit_view_secret_prompt(&XorMockOuter, t0).is_err());
        assert!(state.viewed_secret.is_none());

        if let ActiveDialog::ViewSecretPrompt { ref mut pin, .. } = state.active_dialog {
            *pin = Zeroizing::new("pin-1234".to_string());
        }
        state.submit_view_secret_prompt(&XorMockOuter, t0).unwrap();

        let view = state.viewed_secret.as_ref().unwrap();
        assert!(!view.revealed);
        assert_eq!(view.secret_utf8.as_ref().unwrap().as_str(), "top-secret-value");
        assert_eq!(view.note.as_str(), "my note");
        assert_eq!(view.receiver_count, 0);
        assert!(view.receiver_command.is_empty());

        // Reveal secret at t0 + 5s -> resets 30s deadline to t0 + 35s.
        let t5 = t0 + Duration::from_secs(5);
        state.toggle_reveal_secret(t5);
        assert!(state.viewed_secret.as_ref().unwrap().revealed);

        // Explicit Copy Secret at t0 + 10s -> sets clipboard clear at t0 + 40s.
        let t10 = t0 + Duration::from_secs(10);
        let copied = state.copy_viewed_secret(t10).unwrap();
        assert_eq!(copied, "top-secret-value");
        assert!(state.clipboard_dirty);
        assert!(!state.take_clipboard_wipe_request());

        // At t0 + 35s, viewed secret auto-clears, while clipboard still waits until t0 + 40s.
        let t35 = t0 + Duration::from_secs(35);
        state.tick(t35);
        assert!(state.viewed_secret.is_none());
        assert!(state.clipboard_dirty);

        // At t0 + 40s, clipboard timer fires and requests OS clipboard wipe.
        let t40 = t0 + Duration::from_secs(40);
        state.tick(t40);
        assert!(!state.clipboard_dirty);
        assert!(state.take_clipboard_wipe_request());
        assert!(!state.take_clipboard_wipe_request());
        assert_eq!(state.clipboard_wipe_count, 1);

        // Copy again and verify on_exit wipes clipboard and zeroizes viewed secret.
        state.open_view_secret_prompt();
        if let ActiveDialog::ViewSecretPrompt { ref mut pin, .. } = state.active_dialog {
            *pin = Zeroizing::new("pin-1234".to_string());
        }
        state.submit_view_secret_prompt(&XorMockOuter, t40).unwrap();
        assert_eq!(state.copy_viewed_secret(t40).unwrap(), "top-secret-value");
        assert!(state.clipboard_dirty);

        state.on_exit();
        assert!(state.viewed_secret.is_none());
        assert!(!state.clipboard_dirty);
        assert!(state.take_clipboard_wipe_request());
        assert_eq!(state.clipboard_wipe_count, 2);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn view_secret_exposes_formatted_receiver_command_and_zeroizes_on_clear() {
        let dir = temp_vault("view-receiver");
        let recv_bin = sample_receiver();
        let receiver_argv = vec![
            recv_bin.clone(),
            "--flag".to_string(),
            "arg with spaces".to_string(),
            "quoted \"value\"".to_string(),
        ];
        seed_entry(
            &dir,
            "svc",
            "pin-1234",
            b"secret-payload",
            &receiver_argv,
            "audit note",
            Some("token"),
            None,
            &[],
        );

        let mut state = VaultUiState::load(dir.clone()).unwrap();
        let t0 = Instant::now();

        state.open_view_secret_prompt();
        if let ActiveDialog::ViewSecretPrompt { ref mut pin, .. } = state.active_dialog {
            *pin = Zeroizing::new("pin-1234".to_string());
        }
        state.submit_view_secret_prompt(&XorMockOuter, t0).unwrap();

        let expected = format!(
            "{recv_bin} --flag \"arg with spaces\" \"quoted \\\"value\\\"\""
        );
        {
            let view = state.viewed_secret.as_ref().unwrap();
            assert_eq!(view.receiver_count, 4);
            assert_eq!(view.receiver_command.as_str(), expected);
        }

        // Calling clear_secrets() zeroizes secret, note, and receiver_command.
        let view = state.viewed_secret.as_mut().unwrap();
        view.clear_secrets();
        assert!(view.secret_utf8.is_none());
        assert!(view.note.is_empty());
        assert!(view.receiver_command.is_empty());
        assert_eq!(view.receiver_count, 0);
        assert!(!view.revealed);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn add_update_unlock_remove_and_repin_transitions() {
        let dir = temp_vault("crud");
        let mut state = VaultUiState::load(dir.clone()).unwrap();

        // Add first entry: Step 1 validation then Step 2 PIN length and match validation.
        state.open_add_dialog();
        if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
            form.name = "first".into();
            form.secret = Zeroizing::new("val-one".into());
            form.receiver = sample_receiver();
            form.note = Zeroizing::new("first note".into());
            form.kind = "token".into();
            form.tags_csv = "ci, prod".into();
        }
        state.advance_add_entry().unwrap();
        if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
            assert_eq!(form.step, DialogStep::Pin);
            form.pin = Zeroizing::new("123".into());
            form.confirm_pin = Zeroizing::new("123".into());
        }
        assert!(state.submit_add_entry(&XorMockOuter).is_err());

        if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
            assert!(form.pin.is_empty());
            assert!(form.confirm_pin.is_empty());
            form.pin = Zeroizing::new("pin-1234".into());
            form.confirm_pin = Zeroizing::new("pin-9999".into());
        }
        assert!(state.submit_add_entry(&XorMockOuter).is_err());

        if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
            form.pin = Zeroizing::new("pin-1234".into());
            form.confirm_pin = Zeroizing::new("pin-1234".into());
        }
        state.submit_add_entry(&XorMockOuter).unwrap();
        assert_eq!(state.entries.len(), 1);
        assert_eq!(state.entries[0].tags, vec!["ci", "prod"]);

        // Duplicate name rejected in Step 1 before PIN prompt.
        state.open_add_dialog();
        if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
            form.name = "first".into();
            form.secret = Zeroizing::new("dup".into());
        }
        let dup_err = state.advance_add_entry().unwrap_err();
        assert_eq!(dup_err.exit_code(), ExitCode::Usage);
        if let ActiveDialog::AddEntry(ref form) = state.active_dialog {
            assert_eq!(form.step, DialogStep::Form);
        }
        state.close_dialog();

        // Add second entry without receiver.
        state.open_add_dialog();
        if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
            form.name = "second".into();
            form.secret = Zeroizing::new("val-two".into());
            form.tags_csv = "db".into();
        }
        state.advance_add_entry().unwrap();
        if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
            form.pin = Zeroizing::new("pin-1234".into());
        }
        state.submit_add_entry(&XorMockOuter).unwrap();
        assert_eq!(state.entries.len(), 2);

        // Update 'first' metadata + secret.
        state.select_entry(Some("first".into()));
        state.open_update_dialog();
        if let ActiveDialog::UpdateEntry(ref mut form) = state.active_dialog {
            form.replace_secret = true;
            form.secret = Zeroizing::new("val-one-updated".into());
            form.description = "Updated description".into();
        }
        state.advance_update_entry().unwrap();
        if let ActiveDialog::UpdateEntry(ref mut form) = state.active_dialog {
            assert_eq!(form.step, DialogStep::Pin);
            form.pin = Zeroizing::new("pin-1234".into());
        }
        state.submit_update_entry(&XorMockOuter).unwrap();
        assert_eq!(
            state.selected_entry_info().unwrap().description.as_deref(),
            Some("Updated description")
        );

        // Unlock All delivers 'first' and skips 'second'.
        let deliverer = MockDeliverer::default();
        state.open_unlock_dialog(UnlockScope::All);
        if let ActiveDialog::Unlock { ref mut pin, .. } = state.active_dialog {
            *pin = Zeroizing::new("pin-1234".into());
        }
        state.submit_unlock_dialog(&XorMockOuter, &deliverer).unwrap();
        let report = state.unlock_report.as_ref().unwrap();
        assert_eq!(report.delivered_count(), 1);
        assert_eq!(report.skipped_count(), 1);
        assert_eq!(report.failure_count(), 0);
        assert_eq!(
            deliverer.delivered.lock().unwrap()[0].2,
            b"val-one-updated"
        );

        // Unlock by tag 'ci'.
        state.open_unlock_dialog(UnlockScope::ByTag);
        if let ActiveDialog::Unlock {
            ref mut tag_input,
            ref mut pin,
            ..
        } = state.active_dialog
        {
            *tag_input = "ci".into();
            *pin = Zeroizing::new("pin-1234".into());
        }
        state.submit_unlock_dialog(&XorMockOuter, &deliverer).unwrap();
        assert_eq!(state.unlock_report.as_ref().unwrap().delivered_count(), 1);

        // Remove 'second' requires checkbox confirmation in Step 1 before advancing to Step 2.
        state.select_entry(Some("second".into()));
        state.open_remove_dialog();
        assert!(state.advance_remove_entry().is_err());
        if let ActiveDialog::RemoveEntry {
            ref mut confirmed,
            step,
            ..
        } = state.active_dialog
        {
            assert_eq!(step, DialogStep::Form);
            *confirmed = true;
        }
        state.advance_remove_entry().unwrap();
        if let ActiveDialog::RemoveEntry {
            ref mut pin, step, ..
        } = state.active_dialog
        {
            assert_eq!(step, DialogStep::Pin);
            *pin = Zeroizing::new("pin-1234".into());
        }
        state.submit_remove_entry(&XorMockOuter).unwrap();
        assert_eq!(state.entries.len(), 1);

        // Repin all entries to a new PIN.
        state.open_repin_dialog();
        if let ActiveDialog::Repin {
            ref mut old_pin,
            ref mut new_pin,
            ref mut confirm_pin,
            ..
        } = state.active_dialog
        {
            *old_pin = Zeroizing::new("pin-1234".into());
            *new_pin = Zeroizing::new("new-pin-5678".into());
            *confirm_pin = Zeroizing::new("new-pin-5678".into());
        }
        state.submit_repin(&XorMockOuter).unwrap();

        let verified = decrypt_entry(
            &dir,
            "first",
            &PinBuffer::from_string("new-pin-5678".into()),
            &XorMockOuter,
        )
        .unwrap();
        assert_eq!(verified.secret.as_bytes(), b"val-one-updated");
        assert_eq!(verified.note.as_str(), "first note");

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn pin_prompt_submit_cancel_and_io_error() {
        // Empty PIN does not submit.
        let mut p = PinPromptState::new("Unlock".into(), Some(2));
        let mut out = Vec::new();
        assert!(!p.submit(&mut out));
        assert!(out.is_empty());
        assert!(p.error.is_some());
        assert!(!p.should_close);

        // Valid submit writes PIN + newline, zeroizes buffer, exits 0.
        p.pin_input = Zeroizing::new("secret-pin".into());
        assert!(p.submit(&mut out));
        assert_eq!(out, b"secret-pin\n");
        assert!(p.pin_input.is_empty());
        assert_eq!(p.outcome, Some(PinPromptOutcome::Submitted));
        assert_eq!(p.exit_code, 0);
        assert!(p.should_close);

        // Cancel writes nothing, zeroizes buffer, exits 77.
        let mut p2 = PinPromptState::new("Unlock".into(), None);
        p2.pin_input = Zeroizing::new("typed-partial".into());
        p2.cancel();
        assert!(p2.pin_input.is_empty());
        assert_eq!(p2.outcome, Some(PinPromptOutcome::Cancelled));
        assert_eq!(p2.exit_code, 77);
        assert!(p2.should_close);

        // Failing writer surfaces error and keeps non-zero exit code.
        let mut p3 = PinPromptState::new("Unlock".into(), None);
        p3.pin_input = Zeroizing::new("secret".into());
        let mut bad_w = FailingWriter;
        assert!(!p3.submit(&mut bad_w));
        assert!(p3.pin_input.is_empty());
        assert!(p3.error.is_some());
        assert_eq!(p3.exit_code, 1);
    }

    #[test]
    fn logon_empty_success_wrong_pin_outer_and_receiver_failures() {
        let empty_dir = temp_vault("logon-empty");
        let t0 = Instant::now();
        let mut logon_empty = LogonState::from_vault_result(Ok(empty_dir.clone()), t0);
        assert!(matches!(logon_empty.phase, LogonPhase::EmptyNotice { .. }));
        assert!(!logon_empty.should_close);
        logon_empty.tick(t0 + Duration::from_millis(500));
        assert!(!logon_empty.should_close);
        logon_empty.tick(t0 + LOGON_EMPTY_NOTICE_DURATION);
        assert_eq!(logon_empty.phase, LogonPhase::Done);
        assert!(logon_empty.should_close);
        assert_eq!(logon_empty.exit_code, 0);
        let _ = fs::remove_dir_all(empty_dir);

        // Populated vault: wrong PIN retries up to 3, then shows persistent error dialog.
        let dir = temp_vault("logon-pop");
        seed_entry(
            &dir,
            "alpha",
            "pin-1234",
            b"sec-a",
            &[sample_receiver()],
            "",
            None,
            None,
            &[],
        );
        seed_entry(
            &dir,
            "beta",
            "pin-1234",
            b"sec-b",
            &[sample_receiver()],
            "",
            None,
            None,
            &[],
        );

        let deliverer = RefCell::new(MockDeliverer::default());
        let mut logon = LogonState::from_vault_result(Ok(dir.clone()), t0);
        assert!(matches!(logon.phase, LogonPhase::PromptPin { attempts_used: 0, .. }));

        for attempt in 1..=2 {
            logon.pin_input = Zeroizing::new("wrong".into());
            logon.submit_pin(&XorMockOuter, &*deliverer.borrow());
            assert!(!logon.should_close);
            assert!(logon.pin_input.is_empty());
            assert!(matches!(
                logon.phase,
                LogonPhase::PromptPin { attempts_used, error: Some(_) , .. } if attempts_used == attempt
            ));
        }

        // Third wrong attempt transitions to persistent Error dialog until dismissed.
        logon.pin_input = Zeroizing::new("wrong".into());
        logon.submit_pin(&XorMockOuter, &*deliverer.borrow());
        assert!(!logon.should_close);
        assert!(matches!(logon.phase, LogonPhase::Error { exit_code: 77, .. }));
        logon.dismiss_or_cancel();
        assert!(logon.should_close);
        assert_eq!(logon.exit_code, 77);

        // Outer layer failure shows persistent Error dialog with exit code 69.
        let mut logon_outer = LogonState::from_vault_result(Ok(dir.clone()), t0);
        logon_outer.pin_input = Zeroizing::new("pin-1234".into());
        logon_outer.submit_pin(&FailingOuter, &*deliverer.borrow());
        assert!(!logon_outer.should_close);
        assert!(matches!(logon_outer.phase, LogonPhase::Error { exit_code: 69, .. }));

        // Receiver failure on one entry still delivers remaining entries and keeps error dialog open.
        let fail_deliverer = MockDeliverer {
            fail_for: Some("alpha".into()),
            delivered: Mutex::new(Vec::new()),
        };
        let mut logon_recv_fail = LogonState::from_vault_result(Ok(dir.clone()), t0);
        logon_recv_fail.pin_input = Zeroizing::new("pin-1234".into());
        logon_recv_fail.submit_pin(&XorMockOuter, &fail_deliverer);
        assert!(!logon_recv_fail.should_close);
        assert!(matches!(logon_recv_fail.phase, LogonPhase::Error { exit_code: 1, .. }));
        assert_eq!(fail_deliverer.delivered.lock().unwrap().len(), 1);
        assert_eq!(fail_deliverer.delivered.lock().unwrap()[0].0, "beta");

        // Full success closes automatically with exit code 0.
        let ok_deliverer = MockDeliverer::default();
        let mut logon_ok = LogonState::from_vault_result(Ok(dir.clone()), t0);
        logon_ok.pin_input = Zeroizing::new("pin-1234".into());
        logon_ok.submit_pin(&XorMockOuter, &ok_deliverer);
        assert_eq!(logon_ok.phase, LogonPhase::Done);
        assert!(logon_ok.should_close);
        assert_eq!(logon_ok.exit_code, 0);
        assert_eq!(ok_deliverer.delivered.lock().unwrap().len(), 2);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn two_step_add_entry_validation_back_and_cancel() {
        let dir = temp_vault("two-step-add");
        let mut state = VaultUiState::load(dir.clone()).unwrap();

        // Step 1 rejects invalid fields and stays on DialogStep::Form.
        state.open_add_dialog();
        assert!(state.advance_add_entry().is_err());
        if let ActiveDialog::AddEntry(ref form) = state.active_dialog {
            assert_eq!(form.step, DialogStep::Form);
            assert!(form.error.is_some());
        }

        // Cannot submit directly while still on Step 1.
        if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
            form.name = "svc".into();
            form.secret = Zeroizing::new("s3cr3t".into());
            form.pin = Zeroizing::new("pin-1234".into());
            form.confirm_pin = Zeroizing::new("pin-1234".into());
        }
        assert!(state.submit_add_entry(&XorMockOuter).is_err());
        if let ActiveDialog::AddEntry(ref form) = state.active_dialog {
            assert_eq!(form.step, DialogStep::Form);
            assert!(form.pin.is_empty());
            assert!(form.confirm_pin.is_empty());
        }

        // Valid Step 1 advances to Step 2.
        if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
            form.receiver = sample_receiver();
            form.note = Zeroizing::new("my note".into());
            form.kind = "token".into();
            form.description = "API token".into();
            form.tags_csv = "ci, prod".into();
            form.expects = "token on stdin".into();
            form.receiver_target = "worker".into();
        }
        state.advance_add_entry().unwrap();
        if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
            assert_eq!(form.step, DialogStep::Pin);
            assert!(form.error.is_none());
            form.pin = Zeroizing::new("partial-pin".into());
            form.confirm_pin = Zeroizing::new("partial-pin".into());
        }

        // Back returns to Step 1, preserves form fields, and zeroizes PIN buffers.
        state.back_add_entry();
        if let ActiveDialog::AddEntry(ref form) = state.active_dialog {
            assert_eq!(form.step, DialogStep::Form);
            assert_eq!(form.name, "svc");
            assert_eq!(form.secret.as_str(), "s3cr3t");
            assert_eq!(form.receiver, sample_receiver());
            assert_eq!(form.note.as_str(), "my note");
            assert_eq!(form.kind, "token");
            assert_eq!(form.description, "API token");
            assert_eq!(form.tags_csv, "ci, prod");
            assert_eq!(form.expects, "token on stdin");
            assert_eq!(form.receiver_target, "worker");
            assert!(form.pin.is_empty());
            assert!(form.confirm_pin.is_empty());
            assert!(form.error.is_none());
        }

        // Advance again and cancel: zeroizes all sensitive state and closes dialog.
        state.advance_add_entry().unwrap();
        if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
            form.pin = Zeroizing::new("pin-1234".into());
            form.confirm_pin = Zeroizing::new("pin-1234".into());
            form.zeroize_sensitive();
            assert!(form.secret.is_empty());
            assert!(form.note.is_empty());
            assert!(form.pin.is_empty());
            assert!(form.confirm_pin.is_empty());
        }
        state.close_dialog();
        assert!(matches!(state.active_dialog, ActiveDialog::None));
        assert!(state.entries.is_empty());

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn two_step_update_and_remove_validation_back_and_cancel() {
        let dir = temp_vault("two-step-upd-rm");
        seed_entry(
            &dir,
            "alpha",
            "pin-1234",
            b"orig-secret",
            &[],
            "orig note",
            Some("token"),
            Some("orig desc"),
            &["ci"],
        );
        let mut state = VaultUiState::load(dir.clone()).unwrap();

        // Update Entry: Step 1 validation rejects empty replacement secret.
        state.open_update_dialog();
        if let ActiveDialog::UpdateEntry(ref mut form) = state.active_dialog {
            form.replace_secret = true;
            form.secret = Zeroizing::new(String::new());
            form.description = "New desc".into();
        }
        assert!(state.advance_update_entry().is_err());
        if let ActiveDialog::UpdateEntry(ref form) = state.active_dialog {
            assert_eq!(form.step, DialogStep::Form);
            assert!(form.error.is_some());
        }

        // Fix secret, advance to Step 2, enter PIN, then go Back.
        if let ActiveDialog::UpdateEntry(ref mut form) = state.active_dialog {
            form.secret = Zeroizing::new("new-secret".into());
        }
        state.advance_update_entry().unwrap();
        if let ActiveDialog::UpdateEntry(ref mut form) = state.active_dialog {
            assert_eq!(form.step, DialogStep::Pin);
            form.pin = Zeroizing::new("typed-pin".into());
        }
        state.back_update_entry();
        if let ActiveDialog::UpdateEntry(ref form) = state.active_dialog {
            assert_eq!(form.step, DialogStep::Form);
            assert!(form.replace_secret);
            assert_eq!(form.secret.as_str(), "new-secret");
            assert_eq!(form.description, "New desc");
            assert!(form.pin.is_empty());
            assert!(form.error.is_none());
        }

        // Advance and submit with wrong PIN keeps dialog on Step 2 and clears PIN.
        state.advance_update_entry().unwrap();
        if let ActiveDialog::UpdateEntry(ref mut form) = state.active_dialog {
            form.pin = Zeroizing::new("wrong-pin".into());
        }
        assert!(state.submit_update_entry(&XorMockOuter).is_err());
        if let ActiveDialog::UpdateEntry(ref mut form) = state.active_dialog {
            assert_eq!(form.step, DialogStep::Pin);
            assert!(form.pin.is_empty());
            assert!(form.error.is_some());
            form.pin = Zeroizing::new("pin-1234".into());
        }
        state.submit_update_entry(&XorMockOuter).unwrap();
        assert_eq!(
            state.selected_entry_info().unwrap().description.as_deref(),
            Some("New desc")
        );

        // Remove Entry: Step 1 requires checkbox, Step 2 Back preserves checkbox and clears PIN.
        state.open_remove_dialog();
        assert!(state.advance_remove_entry().is_err());
        assert!(state.submit_remove_entry(&XorMockOuter).is_err());
        if let ActiveDialog::RemoveEntry {
            ref mut confirmed, ..
        } = state.active_dialog
        {
            *confirmed = true;
        }
        state.advance_remove_entry().unwrap();
        if let ActiveDialog::RemoveEntry {
            ref mut pin, step, ..
        } = state.active_dialog
        {
            assert_eq!(step, DialogStep::Pin);
            *pin = Zeroizing::new("partial".into());
        }
        state.back_remove_entry();
        if let ActiveDialog::RemoveEntry {
            ref pin,
            confirmed,
            step,
            ref error,
            ..
        } = state.active_dialog
        {
            assert_eq!(step, DialogStep::Form);
            assert!(confirmed);
            assert!(pin.is_empty());
            assert!(error.is_none());
        }

        // Cancel from Remove Step 2 closes dialog and does not delete entry.
        state.advance_remove_entry().unwrap();
        if let ActiveDialog::RemoveEntry { ref mut pin, .. } = state.active_dialog {
            *pin = Zeroizing::new("pin-1234".into());
        }
        state.close_dialog();
        assert!(matches!(state.active_dialog, ActiveDialog::None));
        assert_eq!(state.entries.len(), 1);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn receiver_mode_sync_presets_preview_and_probe_cache() {
        let mut add = AddEntryForm::new();
        assert_eq!(add.effective_receiver_mode(), ReceiverMode::None);

        // Direct field write preserves ReceiverMode::Command without calling a setter.
        add.receiver = sample_receiver();
        assert_eq!(add.effective_receiver_mode(), ReceiverMode::Command);
        add.sync_receiver_mode();
        assert_eq!(add.receiver_mode, ReceiverMode::Command);

        // Toggling back to None clears form.receiver.
        add.set_receiver_mode(ReceiverMode::None);
        assert_eq!(add.effective_receiver_mode(), ReceiverMode::None);
        assert!(add.receiver.is_empty());

        // Presets configure Command mode cleanly.
        add.apply_receiver_preset(ReceiverPreset::SystemToolStdin);
        assert_eq!(add.effective_receiver_mode(), ReceiverMode::Command);
        assert!(!add.receiver.is_empty());
        assert_eq!(ReceiverPreset::all().len(), 2);
        assert_eq!(ReceiverPreset::CustomPath.label(), "Custom path");

        // UpdateEntryForm keeps the same synchronization and opt-in preset behavior.
        let mut upd = UpdateEntryForm::from_entry(&VaultEntryInfo {
            name: "alpha".into(),
            format: Some("pin-vault4".into()),
            receiver_present: Some(false),
            receiver_command: None,
            kind: None,
            description: None,
            tags: Vec::new(),
            expects: None,
            receiver_target: None,
            receivers: Vec::new(),
        });
        assert!(!upd.replace_receiver);
        upd.receiver = sample_receiver();
        assert_eq!(upd.effective_receiver_mode(), ReceiverMode::Command);
        upd.set_receiver_mode(ReceiverMode::None);
        assert!(upd.receiver.is_empty());
        upd.apply_receiver_preset(ReceiverPreset::CustomPath);
        assert!(upd.replace_receiver);
        assert_eq!(upd.effective_receiver_mode(), ReceiverMode::Command);

        // Preview tokenizer.
        assert!(tokenize_receiver_preview("   ").unwrap().is_empty());
        let tokens = tokenize_receiver_preview("tool --flag \"arg two\"").unwrap();
        assert_eq!(tokens, vec!["tool", "--flag", "arg two"]);
        assert!(tokenize_receiver_preview("tool \"unclosed").is_err());

        // Probe cache runs resolve_executable only once per distinct argv[0].
        let mut cache = ReceiverProbeCache::new();
        let recv = sample_receiver();
        assert!(matches!(cache.probe(&recv), ReceiverProbeResult::Found(_)));
        assert_eq!(cache.probe_count(), 1);
        assert!(matches!(cache.probe(&recv), ReceiverProbeResult::Found(_)));
        assert_eq!(cache.probe_count(), 1);
        assert!(matches!(
            cache.probe("definitely-missing-pin-vault-bin-12345"),
            ReceiverProbeResult::Error(_)
        ));
        assert_eq!(cache.probe_count(), 2);
        assert_eq!(cache.cached_len(), 2);
        cache.clear();
        assert_eq!(cache.cached_len(), 0);
    }

    #[test]
    fn inline_validation_errors_cover_add_and_update_forms() {
        let dir = temp_vault("inline-val");
        seed_entry(
            &dir,
            "existing",
            "pin-1234",
            b"sec",
            &[],
            "",
            None,
            None,
            &["ci"],
        );
        let mut cache = ReceiverProbeCache::new();

        let mut add = AddEntryForm::new();
        add.name = "bad name!".into();
        add.secret = Zeroizing::new(String::new());
        add.receiver = "missing-pin-vault-tool-xyz".into();
        add.note = Zeroizing::new("line1\nline2".into());
        add.kind = "BAD_KIND".into();
        add.description = "a".repeat(300);
        add.tags_csv = "good, bad tag".into();

        let errs = validate_add_fields_inline(&dir, &add, true, &mut cache);
        assert!(!errs.is_empty());
        assert!(errs.name.is_some());
        assert!(errs.secret.is_some());
        assert!(errs.receiver.is_some());
        assert!(errs.note.is_some());
        assert!(errs.kind.is_some());
        assert!(errs.description.is_some());
        assert!(errs.tags.is_some());
        assert!(errs.pin.is_none());

        // Duplicate entry name caught inline.
        add.name = "existing".into();
        let dup_errs = validate_add_fields_inline(&dir, &add, false, &mut cache);
        assert!(dup_errs.name.as_deref().is_some_and(|m| m.contains("already exists")));

        // Step 2 PIN validation on empty vault.
        add.name = "brand_new".into();
        add.secret = Zeroizing::new("s3cr3t".into());
        add.receiver.clear();
        add.note = Zeroizing::new("single line".into());
        add.kind = "token".into();
        add.description = "short".into();
        add.tags_csv = "ci".into();
        add.step = DialogStep::Pin;
        add.pin = Zeroizing::new("123".into());
        add.confirm_pin = Zeroizing::new("456".into());
        let pin_errs = validate_add_fields_inline(&dir, &add, true, &mut cache);
        assert!(pin_errs.name.is_none());
        assert!(pin_errs.pin.is_some());
        assert!(pin_errs.confirm_pin.is_some());

        // UpdateEntryForm opt-in semantics: inactive secret/receiver/note flags yield no errors.
        let mut upd = UpdateEntryForm::from_entry(&VaultEntryInfo {
            name: "existing".into(),
            format: Some("pin-vault4".into()),
            receiver_present: Some(false),
            receiver_command: None,
            kind: Some("token".into()),
            description: Some("desc".into()),
            tags: vec!["ci".into()],
            expects: None,
            receiver_target: None,
            receivers: Vec::new(),
        });
        assert!(validate_update_fields_inline(&upd, &mut cache).is_empty());

        upd.replace_secret = true;
        upd.replace_note = true;
        upd.note = Zeroizing::new("bad\nnote".into());
        let upd_errs = validate_update_fields_inline(&upd, &mut cache);
        assert!(upd_errs.secret.is_some());
        assert!(upd_errs.note.is_some());

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn reveal_flags_reset_and_view_theme_tag_count_and_wipe_clipboard() {
        let dir = temp_vault("hygiene");
        seed_entry(
            &dir,
            "alpha",
            "pin-1234",
            b"sec-a",
            &[],
            "",
            None,
            None,
            &["ci", "prod"],
        );
        seed_entry(
            &dir,
            "beta",
            "pin-1234",
            b"sec-b",
            &[],
            "",
            None,
            None,
            &["ci"],
        );

        let mut state = VaultUiState::load(dir.clone()).unwrap();
        assert_eq!(state.view, ManagerView::Entries);
        assert_eq!(state.theme, ThemePreference::System);
        state.view = ManagerView::VaultSettings;
        state.theme = ThemePreference::Dark;
        assert_eq!(state.view, ManagerView::VaultSettings);
        assert_eq!(state.theme, ThemePreference::Dark);

        assert_eq!(state.tag_match_count("ci"), 2);
        assert_eq!(state.tag_match_count(" prod "), 1);
        assert_eq!(state.tag_match_count("missing"), 0);

        // Reveal flags reset on validation error, step change, back, submit, and close.
        state.open_add_dialog();
        if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
            form.secret_revealed = true;
            form.pin_revealed = true;
        }
        assert!(state.advance_add_entry().is_err());
        if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
            assert!(!form.secret_revealed);
            assert!(!form.pin_revealed);
            form.name = "gamma".into();
            form.secret = Zeroizing::new("val".into());
            form.secret_revealed = true;
        }
        state.advance_add_entry().unwrap();
        if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
            assert!(!form.secret_revealed);
            assert!(!form.pin_revealed);
            form.pin_revealed = true;
        }
        state.back_add_entry();
        if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
            assert!(!form.secret_revealed);
            assert!(!form.pin_revealed);
        }
        state.advance_add_entry().unwrap();
        if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
            form.pin = Zeroizing::new("wrong-pin".into());
            form.pin_revealed = true;
        }
        assert!(state.submit_add_entry(&XorMockOuter).is_err());
        if let ActiveDialog::AddEntry(ref form) = state.active_dialog {
            assert!(!form.pin_revealed);
            assert!(!form.secret_revealed);
        }
        state.close_dialog();

        // UpdateEntry reveal flags reset as well.
        state.select_entry(Some("alpha".into()));
        state.open_update_dialog();
        if let ActiveDialog::UpdateEntry(ref mut form) = state.active_dialog {
            form.replace_secret = true;
            form.secret = Zeroizing::new("updated-sec".into());
            form.secret_revealed = true;
        }
        state.advance_update_entry().unwrap();
        if let ActiveDialog::UpdateEntry(ref mut form) = state.active_dialog {
            assert!(!form.secret_revealed);
            assert!(!form.pin_revealed);
            form.pin_revealed = true;
        }
        state.back_update_entry();
        if let ActiveDialog::UpdateEntry(ref form) = state.active_dialog {
            assert!(!form.secret_revealed);
            assert!(!form.pin_revealed);
        }
        state.close_dialog();

        // View secret -> copy -> wipe_clipboard_now clears viewed_secret and clipboard immediately.
        let t0 = Instant::now();
        state.open_view_secret_prompt();
        state.dialog_pin_revealed = true;
        if let ActiveDialog::ViewSecretPrompt { ref mut pin, .. } = state.active_dialog {
            *pin = Zeroizing::new("pin-1234".into());
        }
        state.submit_view_secret_prompt(&XorMockOuter, t0).unwrap();
        assert!(!state.dialog_pin_revealed);
        assert!(state.viewed_secret.is_some());
        let _ = state.copy_viewed_secret(t0).unwrap();
        assert_eq!(state.clipboard_remaining_secs(t0 + Duration::from_secs(5)), Some(25));
        state.wipe_clipboard_now();
        assert!(state.viewed_secret.is_none());
        assert!(!state.clipboard_dirty);
        assert!(state.clipboard_remaining_secs(t0).is_none());
        assert!(state.take_clipboard_wipe_request());
        assert_eq!(state.clipboard_wipe_count, 1);

        // PinPromptState and LogonState pin_revealed reset.
        let mut prompt = PinPromptState::new("Prompt".into(), None);
        prompt.pin_revealed = true;
        let mut buf = Vec::new();
        assert!(!prompt.submit(&mut buf));
        assert!(!prompt.pin_revealed);
        prompt.pin_revealed = true;
        prompt.cancel();
        assert!(!prompt.pin_revealed);

        let mut logon = LogonState::from_vault_result(Ok(dir.clone()), t0);
        logon.pin_revealed = true;
        let deliverer = MockDeliverer::default();
        logon.submit_pin(&XorMockOuter, &deliverer);
        assert!(!logon.pin_revealed);
        logon.pin_revealed = true;
        logon.dismiss_or_cancel();
        assert!(!logon.pin_revealed);

        let _ = fs::remove_dir_all(dir);
    }
}
