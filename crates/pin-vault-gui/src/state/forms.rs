use std::path::Path;

use pin_vault_core::crypto::validate_note;
use pin_vault_core::delivery::tokenize_receiver;
use pin_vault_core::memory::MAX_SECRET_BYTES;
use pin_vault_core::meta::{
    normalize_tags, validate_description, validate_kind, validate_non_empty_label,
    VaultEntryInfo,
};
use pin_vault_core::{validate_entry_name, validate_receivers, CoreError, ReceiverSpec};
use zeroize::{Zeroize, Zeroizing};

use crate::errors::friendly_error_message;

use super::{
    ReceiverMode, ReceiverPreset, ReceiverProbeCache, ReceiverProbeResult, MIN_NEW_PIN_CHARS,
};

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

pub(super) fn optional_trimmed(s: &str) -> Option<String> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

pub(super) fn parse_tags_csv(csv: &str) -> Result<Vec<String>, CoreError> {
    let raw: Vec<String> = csv
        .split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect();
    normalize_tags(raw)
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
