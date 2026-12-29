use std::path::Path;

use pin_vault_core::crypto::validate_note;
use pin_vault_core::delivery::tokenize_receiver;
use pin_vault_core::memory::MAX_SECRET_BYTES;
use pin_vault_core::meta::{
    normalize_tags, validate_attribute_value, validate_description, validate_kind,
    validate_non_empty_label, validate_secret_key, VaultEntryInfo,
};
use pin_vault_core::{validate_entry_name, validate_receivers, CoreError, ReceiverSpec};
use zeroize::{Zeroize, Zeroizing};

use crate::errors::friendly_error_message;

use super::{
    HomeTab, NoteEditState, ReceiverMode, ReceiverPreset, ReceiverProbeCache, ReceiverProbeResult,
    MIN_NEW_PIN_CHARS,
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
    pub fn is_empty(&self) -> bool { self.first_message().is_none() }

    pub fn first_message(&self) -> Option<&str> {
        [
            &self.name, &self.secret, &self.receiver, &self.note, &self.kind,
            &self.description, &self.tags, &self.expects, &self.receiver_target,
            &self.pin, &self.confirm_pin,
        ].into_iter().find_map(Option::as_deref)
    }
}

/// Editable receiver row in Add and Update entry forms.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReceiverDraft {
    pub target: String,
    pub command: String,
    pub tags_csv: String,
}

/// Entry mode selected in the Add modal `[ Secret | Login | Note ]` switch.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AddEntryMode { #[default] Secret, Login, Note }

/// Explicit tri-state patch for optional encrypted fields in Edit forms.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum FieldPatch<T> { #[default] Keep, Set(T), Clear }

/// Additional named secret draft row for composite entries.
pub struct SecretDraft {
    pub key: String,
    pub service: String,
    pub login: String,
    pub value: Zeroizing<String>,
    pub revealed: bool,
}
impl Default for SecretDraft {
    fn default() -> Self {
        Self {
            key: String::new(),
            service: String::new(),
            login: String::new(),
            value: Zeroizing::new(String::new()),
            revealed: false,
        }
    }
}

/// Editable credential draft row inside `UpdateEntryForm` for login entries.
pub struct LoginCredDraft {
    pub original_key: Option<String>,
    pub key: String,
    pub service: String,
    pub login: String,
    pub new_password: Zeroizing<String>,
    pub revealed: bool,
}
impl Default for LoginCredDraft {
    fn default() -> Self {
        Self {
            original_key: None,
            key: String::new(),
            service: String::new(),
            login: String::new(),
            new_password: Zeroizing::new(String::new()),
            revealed: false,
        }
    }
}
impl Drop for LoginCredDraft {
    fn drop(&mut self) {
        self.new_password.zeroize();
    }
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
    pub mode: AddEntryMode,
    pub name: String,
    pub service: String,
    pub login: String,
    pub secret_key: String,
    pub secret: Zeroizing<String>,
    pub extra_secrets: Vec<SecretDraft>,
    pub receiver_bindings: Vec<Vec<usize>>,
    pub customize_bindings: bool,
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
    pub fn new() -> Self { Self::for_tab(HomeTab::Secrets) }

    pub fn for_tab(tab: HomeTab) -> Self {
        let mode = match tab { HomeTab::Logins => AddEntryMode::Login, HomeTab::Notes => AddEntryMode::Note, HomeTab::Secrets => AddEntryMode::Secret };
        Self {
            step: DialogStep::Form,
            mode,
            name: String::new(),
            service: String::new(),
            login: String::new(),
            secret_key: String::new(),
            secret: Zeroizing::new(String::new()),
            extra_secrets: Vec::new(),
            receiver_bindings: Vec::new(),
            customize_bindings: false,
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

    pub fn total_secrets(&self) -> usize { 1 + self.extra_secrets.len() }
    pub fn is_secret_bound(&self, rx: usize, s: usize) -> bool {
        self.receiver_bindings.get(rx).filter(|l| !l.is_empty()).map_or(true, |l| l.contains(&s))
    }

    pub fn toggle_secret_binding(&mut self, rx: usize, s: usize) {
        let total = self.total_secrets();
        while self.receiver_bindings.len() <= rx { self.receiver_bindings.push((0..total).collect()); }
        let list = &mut self.receiver_bindings[rx];
        if list.is_empty() { *list = (0..total).collect(); }
        match list.iter().position(|&idx| idx == s) {
            Some(pos) if list.len() > 1 => { list.remove(pos); }
            Some(_) => {}
            None => { list.push(s); list.sort_unstable(); }
        }
    }

    pub fn remove_extra_secret(&mut self, rm: usize) {
        self.extra_secrets.remove(rm);
        let removed_idx = rm + 1;
        let total = self.total_secrets();
        for list in &mut self.receiver_bindings {
            list.retain(|&i| i != removed_idx);
            for i in list.iter_mut() { if *i > removed_idx { *i -= 1; } }
            if list.is_empty() { *list = (0..total).collect(); }
        }
    }

    pub fn zeroize_sensitive(&mut self) {
        self.secret.zeroize();
        for d in &mut self.extra_secrets { d.value.zeroize(); d.revealed = false; }
        self.note.zeroize();
        self.secret_revealed = false;
        self.clear_pins();
    }
}

impl Default for AddEntryForm { fn default() -> Self { Self::new() } }
impl Drop for AddEntryForm { fn drop(&mut self) { self.zeroize_sensitive(); } }

/// Form state for updating an existing vault entry.
pub struct UpdateEntryForm {
    pub step: DialogStep,
    pub entry_name: String,
    pub is_note_entry: bool,
    pub is_login_entry: bool,
    pub login_creds: Vec<LoginCredDraft>,
    pub replace_secret: bool,
    pub secret: Zeroizing<String>,
    pub secret_revealed: bool,
    pub replace_receiver: bool,
    pub receiver_mode: ReceiverMode,
    pub receiver: String,
    pub receivers: Vec<ReceiverDraft>,
    original_receivers: Vec<ReceiverDraft>,
    pub replace_note: bool,
    pub note_patch: FieldPatch<Zeroizing<String>>,
    pub note_state: NoteEditState,
    pub(super) note_original: Option<Zeroizing<String>>,
    pub note_unlock_pin: Zeroizing<String>,
    pub note_unlock_pin_revealed: bool,
    pub note_unlock_error: Option<String>,
    pub note: Zeroizing<String>,
    pub kind: String,
    pub description: String,
    pub tags_csv: String,
    pub expects: String,
    pub receiver_target: String,
    pub pin: Zeroizing<String>,
    pub pin_revealed: bool,
    pub receivers_section_open: bool,
    pub replace_secret_section_open: bool,
    pub field_errors: FieldErrors,
    pub error: Option<String>,
}

impl UpdateEntryForm {
    pub fn from_entry(info: &VaultEntryInfo) -> Self {
        let receivers: Vec<ReceiverDraft> = info.receivers.iter().map(|r| ReceiverDraft {
            target: r.target.clone(), command: r.command.clone(), tags_csv: r.tags.join(", "),
        }).collect();
        let original_receivers = receivers.clone();
        Self {
            step: DialogStep::Form, entry_name: info.name.clone(), is_note_entry: false, is_login_entry: false, login_creds: Vec::new(), replace_secret: false,
            secret: Zeroizing::new(String::new()), secret_revealed: false, replace_receiver: false,
            receiver_mode: ReceiverMode::None, receiver: String::new(), receivers, original_receivers,
            replace_note: false, note_patch: FieldPatch::Keep, note_state: NoteEditState::Locked,
            note_original: None, note_unlock_pin: Zeroizing::new(String::new()),
            note_unlock_pin_revealed: false, note_unlock_error: None, note: Zeroizing::new(String::new()),
            kind: info.kind.clone().unwrap_or_default(), description: info.description.clone().unwrap_or_default(),
            tags_csv: info.tags.join(", "), expects: info.expects.clone().unwrap_or_default(),
            receiver_target: info.receiver_target.clone().unwrap_or_default(), pin: Zeroizing::new(String::new()),
            pin_revealed: false, receivers_section_open: false, replace_secret_section_open: false,
            field_errors: FieldErrors::default(), error: None,
        }
    }

    pub fn receivers_modified(&self) -> bool { self.receivers != self.original_receivers }
    pub fn add_receiver_draft(&mut self) { self.receivers.push(ReceiverDraft::default()); self.replace_receiver = self.receivers_modified(); self.sync_receiver_mode(); }
    pub fn remove_receiver_draft(&mut self, idx: usize) { if idx < self.receivers.len() { self.receivers.remove(idx); self.replace_receiver = self.receivers_modified(); self.sync_receiver_mode(); } }
    pub fn set_replace_secret(&mut self, enabled: bool) { self.replace_secret = enabled; if !enabled { self.secret.zeroize(); self.secret_revealed = false; self.field_errors.secret = None; } }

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
        self.note_unlock_pin_revealed = false;
    }

    pub fn clear_pins(&mut self) {
        self.pin.zeroize();
        self.pin_revealed = false;
        self.note_unlock_pin.zeroize();
        self.note_unlock_pin_revealed = false;
    }

    pub fn zeroize_sensitive(&mut self) {
        self.secret.zeroize();
        for c in &mut self.login_creds {
            c.new_password.zeroize();
            c.revealed = false;
        }
        self.note.zeroize();
        if let Some(ref mut orig) = self.note_original {
            orig.zeroize();
        }
        self.note_original = None;
        self.note_unlock_error = None;
        self.note_state = NoteEditState::Locked;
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
    let t = s.trim(); if t.is_empty() { None } else { Some(t.to_string()) }
}

pub(super) fn parse_tags_csv(csv: &str) -> Result<Vec<String>, CoreError> {
    normalize_tags(csv.split(',').map(str::trim).filter(|t| !t.is_empty()).map(str::to_string).collect())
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

    if form.mode == AddEntryMode::Note {
        if form.note.trim().is_empty() { errors.note = Some("Secret note must not be empty.".to_string()); }
        else if form.note.len() > MAX_SECRET_BYTES { errors.note = Some(format!("Secret note exceeds the {MAX_SECRET_BYTES}-byte limit.")); }
    } else {
        if form.secret.is_empty() { errors.secret = Some("Secret value must not be empty.".to_string()); }
        else if form.secret.len() > MAX_SECRET_BYTES { errors.secret = Some(format!("Secret value exceeds the {MAX_SECRET_BYTES}-byte limit.")); }
        else if form.extra_secrets.iter().any(|d| d.value.is_empty() || d.value.len() > MAX_SECRET_BYTES) {
            errors.secret = Some("Each secret value must be non-empty and within size limits.".to_string());
        }
        if form.mode == AddEntryMode::Login && !form.extra_secrets.is_empty() {
            let mut seen = Vec::with_capacity(form.total_secrets());
            let first_key = optional_trimmed(&form.secret_key).unwrap_or_else(|| "login-1".to_owned());
            if let Err(err) = validate_secret_key(&first_key) { errors.secret = Some(friendly_error_message(&err)); }
            seen.push(first_key);
            for (i, d) in form.extra_secrets.iter().enumerate() {
                let k = optional_trimmed(&d.key).unwrap_or_else(|| format!("login-{}", i + 2));
                if let Err(err) = validate_secret_key(&k) { errors.secret = Some(friendly_error_message(&err)); break; }
                if seen.contains(&k) { errors.secret = Some(format!("Duplicate login key '{k}'.")); break; }
                seen.push(k);
                for attr in [optional_trimmed(&d.service), optional_trimmed(&d.login)].into_iter().flatten() {
                    if let Err(err) = validate_attribute_value(&attr) { errors.secret = Some(friendly_error_message(&err)); break; }
                }
            }
            for attr in [optional_trimmed(&form.service), optional_trimmed(&form.login)].into_iter().flatten() {
                if let Err(err) = validate_attribute_value(&attr) { errors.secret = Some(friendly_error_message(&err)); }
            }
        }
        errors.receiver = validate_receiver_drafts_inline(&form.receivers, &form.receiver, probe_cache);
        if let Err(err) = validate_note(form.note.as_str()) { errors.note = Some(friendly_error_message(&err)); }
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

    if form.is_login_entry {
        if form.login_creds.is_empty() {
            errors.secret = Some("At least one login credential is required.".to_string());
        } else {
            let mut seen = Vec::with_capacity(form.login_creds.len());
            for (i, c) in form.login_creds.iter().enumerate() {
                let k = optional_trimmed(&c.key).unwrap_or_else(|| format!("login-{}", i + 1));
                if let Err(err) = validate_secret_key(&k) { errors.secret = Some(friendly_error_message(&err)); break; }
                if seen.contains(&k) { errors.secret = Some(format!("Duplicate login key '{k}'.")); break; }
                seen.push(k);
                if c.original_key.is_none() && c.new_password.is_empty() {
                    errors.secret = Some("New login credential requires a password.".to_string());
                    break;
                }
                if !c.new_password.is_empty() && c.new_password.len() > MAX_SECRET_BYTES {
                    errors.secret = Some(format!("Password exceeds the {MAX_SECRET_BYTES}-byte limit."));
                    break;
                }
                for attr in [optional_trimmed(&c.service), optional_trimmed(&c.login)].into_iter().flatten() {
                    if let Err(err) = validate_attribute_value(&attr) { errors.secret = Some(friendly_error_message(&err)); break; }
                }
            }
        }
    } else if form.replace_secret {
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

    if let FieldPatch::Set(ref note) = form.resolved_note_patch() {
        if form.is_note_entry {
            if note.trim().is_empty() { errors.note = Some("Secret note must not be empty.".to_string()); }
            else if note.len() > MAX_SECRET_BYTES { errors.note = Some(format!("Secret note exceeds the {MAX_SECRET_BYTES}-byte limit.")); }
        } else if let Err(err) = validate_note(note.as_str()) { errors.note = Some(friendly_error_message(&err)); }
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
