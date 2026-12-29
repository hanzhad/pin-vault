use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use pin_vault_core::crypto::validate_note;
use pin_vault_core::delivery::{
    deliver_secret, resolve_executable, tokenize_receiver,
    validate_receiver_argv,
};
use pin_vault_core::meta::{
    validate_description, validate_kind, validate_non_empty_label, validate_tag,
    EntryMetadata, MetaStore, SecretMetadata, VaultEntryInfo, ATTR_LOGIN, ATTR_SERVICE,
};
use pin_vault_core::storage::{decrypt_entry_record, encrypt_and_store_record};
use pin_vault_core::{
    encrypt_and_store_entry_receivers, remove_entry, repin_all, resolve_vault_dir,
    validate_entry_name, validate_receivers, verify_pin_any, CoreError, ExitCode,
    OuterLayer, PinBuffer, ReceiverSpec, SecretBytes,
};
use zeroize::{Zeroize, Zeroizing};

use crate::errors::friendly_error_message;
use crate::update_check::{
    available_update, current_app_version, load_update_cache, spawn_background_check_if_stale,
    spawn_manual_update_check, UpdateCheckResult,
};
use crate::vault_watch::{
    capture_vault_snapshot, VaultSnapshot, VaultWatcher, DEFAULT_WATCH_INTERVAL,
};

#[path = "state/actions.rs"]
mod actions;
#[path = "state/forms.rs"]
mod forms;
#[path = "state/note_edit.rs"]
mod note_edit;
#[path = "state/unlock.rs"]
mod unlock;
#[path = "state/viewed.rs"]
mod viewed;

use self::forms::{optional_trimmed, parse_tags_csv};
pub use self::forms::{
    validate_add_fields_inline, validate_update_fields_inline, AddEntryForm, AddEntryMode,
    DialogStep, FieldErrors, FieldPatch, LoginCredDraft, ReceiverDraft, SecretDraft,
    UpdateEntryForm,
};
pub use self::note_edit::NoteEditState;
pub use self::unlock::{
    DialogUnlockLive, EntryUnlockOutcome, EntryUnlockStatus, UnlockReport, UnlockScope,
};
pub use self::viewed::{VerifiedReceiverDisplay, ViewedSecretState};

/// Metadata `kind` value for standalone encrypted secret notes.
pub const KIND_NOTE: &str = "note";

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

    /// Deliver an already-encoded receiver payload directly without `SecretBytes` size limits.
    fn deliver_payload(
        &self,
        entry_name: &str,
        target: &str,
        argv: &[String],
        payload: Zeroizing<Vec<u8>>,
        secret_count: usize,
        payload_mode: pin_vault_core::meta::DeliveryPayloadMode,
    ) -> Result<(), CoreError> {
        let _ = (target, secret_count, payload_mode);
        let secret = SecretBytes::from_zeroizing(payload)?;
        self.deliver(entry_name, argv, &secret)
    }
}

pub(super) fn secret_tags_for_entry(
    vault_dir: &Path,
    name: &str,
) -> BTreeMap<String, Vec<String>> {
    MetaStore::read_entry_meta(vault_dir, name)
        .map(|m| m.secrets.into_iter().map(|s| (s.key, s.tags)).collect())
        .unwrap_or_default()
}

pub(super) fn deliver_planned_target(
    entry_name: &str,
    target: &pin_vault_core::delivery::PlannedTarget,
    deliverer: &dyn SecretDeliverer,
) -> Result<(), CoreError> {
    let payload = target.encode_payload(entry_name);
    deliverer.deliver_payload(
        entry_name,
        &target.target,
        &target.argv,
        payload,
        target.secret_keys.len(),
        target.payload_mode,
    )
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

    fn deliver_payload(
        &self,
        entry_name: &str,
        target: &str,
        argv: &[String],
        payload: Zeroizing<Vec<u8>>,
        secret_count: usize,
        payload_mode: pin_vault_core::meta::DeliveryPayloadMode,
    ) -> Result<(), CoreError> {
        pin_vault_core::delivery::deliver_payload_with_options(
            entry_name,
            target,
            argv,
            payload,
            secret_count,
            payload_mode,
            pin_vault_core::delivery::DeliveryOptions::cli(),
            &mut |_| {},
        )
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
    v3_record: Option<pin_vault_core::model::DecryptedRecord>,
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

    if form.mode == AddEntryMode::Note {
        if form.note.trim().is_empty() {
            return Err(CoreError::InvalidInput("secret note must not be empty".into()));
        }
        let secret = SecretBytes::from_zeroizing(Zeroizing::new(form.note.as_bytes().to_vec()))?;
        let kind = Some(KIND_NOTE.to_owned());
        let description = optional_trimmed(&form.description);
        let tags = parse_tags_csv(&form.tags_csv)?;
        validate_metadata_inputs(&kind, &description, &tags, &None, &None)?;
        let meta = EntryMetadata::new_v2(false, kind, description, tags, None, None)?;
        return Ok(ValidatedAddEntry {
            name,
            secret,
            receivers: Vec::new(),
            note: Zeroizing::new(String::new()),
            meta,
            v3_record: None,
        });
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
    let mut meta = EntryMetadata::new_v2(
        !receivers.is_empty(),
        kind,
        description,
        tags,
        expects,
        receiver_target,
    )?;
    if form.mode == AddEntryMode::Login && form.extra_secrets.is_empty() {
        if let Some(svc) = optional_trimmed(&form.service) {
            meta.attributes.insert(ATTR_SERVICE.to_owned(), svc);
        }
        if let Some(lgn) = optional_trimmed(&form.login) {
            meta.attributes.insert(ATTR_LOGIN.to_owned(), lgn);
        }
    }

    let v3_record = if form.mode == AddEntryMode::Login && !form.extra_secrets.is_empty() {
        use pin_vault_core::meta::{validate_attribute_value, validate_secret_key, DeliveryPayloadMode, EntryFormat, SecretBinding};
        use pin_vault_core::model::{DecryptedRecord, ReceiverSpec as ModelRx, SecretItem};
        let mut keys = Vec::with_capacity(form.total_secrets());
        let first_key = optional_trimmed(&form.secret_key).unwrap_or_else(|| "login-1".to_owned());
        validate_secret_key(&first_key)?;
        let mut first_attrs = BTreeMap::new();
        if let Some(svc) = optional_trimmed(&form.service) { validate_attribute_value(&svc)?; first_attrs.insert(ATTR_SERVICE.to_owned(), svc); }
        if let Some(lgn) = optional_trimmed(&form.login) { validate_attribute_value(&lgn)?; first_attrs.insert(ATTR_LOGIN.to_owned(), lgn); }
        let mut secrets = vec![SecretItem { key: first_key.clone(), value: secret.clone(), note: Zeroizing::new(String::new()) }];
        let mut secret_metas = vec![SecretMetadata { key: first_key.clone(), kind: None, description: None, tags: Vec::new(), expects: None, attributes: first_attrs }];
        keys.push(first_key);
        for (i, d) in form.extra_secrets.iter().enumerate() {
            let k = optional_trimmed(&d.key).unwrap_or_else(|| format!("login-{}", i + 2));
            validate_secret_key(&k)?;
            if keys.contains(&k) { return Err(CoreError::InvalidInput(format!("duplicate login key '{k}'"))); }
            let val = SecretBytes::from_zeroizing(Zeroizing::new(d.value.as_bytes().to_vec()))?;
            let mut item_attrs = BTreeMap::new();
            if let Some(svc) = optional_trimmed(&d.service) { validate_attribute_value(&svc)?; item_attrs.insert(ATTR_SERVICE.to_owned(), svc); }
            if let Some(lgn) = optional_trimmed(&d.login) { validate_attribute_value(&lgn)?; item_attrs.insert(ATTR_LOGIN.to_owned(), lgn); }
            keys.push(k.clone());
            secrets.push(SecretItem { key: k.clone(), value: val, note: Zeroizing::new(String::new()) });
            secret_metas.push(SecretMetadata { key: k, kind: None, description: None, tags: Vec::new(), expects: None, attributes: item_attrs });
        }
        meta.schema = 3;
        meta.secrets = secret_metas;
        let model_rxs = receivers.iter().map(|r| ModelRx {
            target: r.target.clone(), argv: r.argv.clone(), tags: r.tags.clone(),
            binding: SecretBinding::All, payload_mode: DeliveryPayloadMode::Auto,
        }).collect();
        Some(DecryptedRecord { format: EntryFormat::PinVault4, secrets, receivers: model_rxs, note: form.note.clone() })
    } else if form.mode == AddEntryMode::Secret
        && (form.total_secrets() > 1 || !form.secret_key.trim().is_empty() || !form.receiver_bindings.is_empty())
    {
        use pin_vault_core::meta::{validate_secret_key, DeliveryPayloadMode, EntryFormat, SecretBinding, DEFAULT_SECRET_KEY};
        use pin_vault_core::model::{DecryptedRecord, ReceiverSpec as ModelRx, SecretItem};
        let mut keys = Vec::with_capacity(form.total_secrets());
        let first_key = optional_trimmed(&form.secret_key).unwrap_or_else(|| DEFAULT_SECRET_KEY.to_owned());
        validate_secret_key(&first_key)?;
        let mut secrets = vec![SecretItem { key: first_key.clone(), value: secret.clone(), note: Zeroizing::new(String::new()) }];
        keys.push(first_key);
        for (i, d) in form.extra_secrets.iter().enumerate() {
            let k = optional_trimmed(&d.key).unwrap_or_else(|| format!("item-{}", i + 2));
            validate_secret_key(&k)?;
            if keys.contains(&k) { return Err(CoreError::InvalidInput(format!("duplicate secret key '{k}'"))); }
            let val = SecretBytes::from_zeroizing(Zeroizing::new(d.value.as_bytes().to_vec()))?;
            keys.push(k.clone());
            secrets.push(SecretItem { key: k, value: val, note: Zeroizing::new(String::new()) });
        }
        let model_rxs = receivers.iter().enumerate().map(|(rx_idx, r)| {
            let bound: Vec<String> = keys.iter().enumerate()
                .filter(|(si, _)| form.is_secret_bound(rx_idx, *si))
                .map(|(_, k)| k.clone()).collect();
            let binding = if bound.len() == keys.len() { SecretBinding::All } else { SecretBinding::Keys(bound) };
            ModelRx { target: r.target.clone(), argv: r.argv.clone(), tags: r.tags.clone(), binding, payload_mode: DeliveryPayloadMode::Auto }
        }).collect();
        meta.schema = 3;
        Some(DecryptedRecord { format: EntryFormat::PinVault4, secrets, receivers: model_rxs, note: form.note.clone() })
    } else if !meta.attributes.is_empty() {
        use pin_vault_core::meta::{DeliveryPayloadMode, EntryFormat, SecretBinding, DEFAULT_SECRET_KEY};
        use pin_vault_core::model::{DecryptedRecord, ReceiverSpec as ModelRx, SecretItem};
        meta.schema = 3;
        Some(DecryptedRecord {
            format: EntryFormat::PinVault4,
            secrets: vec![SecretItem { key: DEFAULT_SECRET_KEY.to_owned(), value: secret.clone(), note: Zeroizing::new(String::new()) }],
            receivers: receivers.iter().map(|r| ModelRx {
                target: r.target.clone(), argv: r.argv.clone(), tags: r.tags.clone(),
                binding: SecretBinding::Keys(vec![DEFAULT_SECRET_KEY.to_owned()]), payload_mode: DeliveryPayloadMode::Auto,
            }).collect(),
            note: form.note.clone(),
        })
    } else {
        None
    };

    Ok(ValidatedAddEntry {
        name,
        secret,
        receivers,
        note: form.note.clone(),
        meta,
        v3_record,
    })
}

struct ValidatedUpdateEntry {
    entry_name: String,
    new_secret: Option<SecretBytes>,
    login_creds: Option<Vec<crate::worker::LoginCredPatch>>,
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
    let (new_secret, replace_note, note_val) = if form.is_note_entry {
        match form.resolved_note_patch() {
            FieldPatch::Keep => (None, false, Zeroizing::new(String::new())),
            FieldPatch::Clear => {
                return Err(CoreError::InvalidInput("secret note must not be empty".into()));
            }
            FieldPatch::Set(val) => {
                if val.trim().is_empty() {
                    return Err(CoreError::InvalidInput("secret note must not be empty".into()));
                }
                let secret = SecretBytes::from_zeroizing(Zeroizing::new(val.as_bytes().to_vec()))?;
                (Some(secret), false, Zeroizing::new(String::new()))
            }
        }
    } else {
        let new_secret = if form.replace_secret {
            let secret_bytes = Zeroizing::new(form.secret.as_bytes().to_vec());
            Some(SecretBytes::from_zeroizing(secret_bytes)?)
        } else {
            None
        };
        let (replace_note, note_val) = match form.resolved_note_patch() {
            FieldPatch::Keep => (false, Zeroizing::new(String::new())),
            FieldPatch::Clear => (true, Zeroizing::new(String::new())),
            FieldPatch::Set(val) => {
                validate_note(val.as_str())?;
                (true, val)
            }
        };
        (new_secret, replace_note, note_val)
    };

    let new_receivers = if !form.is_note_entry && form.replace_receiver {
        Some(parse_receiver_drafts(
            &form.receivers,
            &form.receiver,
            &form.receiver_target,
        )?)
    } else {
        None
    };

    let kind = if form.is_note_entry {
        Some(KIND_NOTE.to_owned())
    } else {
        optional_trimmed(&form.kind)
    };
    let description = optional_trimmed(&form.description);
    let tags = parse_tags_csv(&form.tags_csv)?;
    let expects = optional_trimmed(&form.expects);
    let receiver_target = optional_trimmed(&form.receiver_target);
    validate_metadata_inputs(&kind, &description, &tags, &expects, &receiver_target)?;

    let login_creds = if form.is_login_entry {
        use pin_vault_core::meta::{validate_attribute_value, validate_secret_key};
        if form.login_creds.is_empty() {
            return Err(CoreError::InvalidInput("at least one login credential is required".into()));
        }
        let mut seen = Vec::with_capacity(form.login_creds.len());
        let mut patches = Vec::with_capacity(form.login_creds.len());
        for (i, c) in form.login_creds.iter().enumerate() {
            let k = optional_trimmed(&c.key).unwrap_or_else(|| format!("login-{}", i + 1));
            validate_secret_key(&k)?;
            if seen.contains(&k) { return Err(CoreError::InvalidInput(format!("duplicate login key '{k}'"))); }
            seen.push(k.clone());
            let service = optional_trimmed(&c.service);
            if let Some(ref s) = service { validate_attribute_value(s)?; }
            let login = optional_trimmed(&c.login);
            if let Some(ref l) = login { validate_attribute_value(l)?; }
            let new_password = if !c.new_password.is_empty() {
                Some(SecretBytes::from_zeroizing(Zeroizing::new(c.new_password.as_bytes().to_vec()))?)
            } else if c.original_key.is_none() {
                return Err(CoreError::InvalidInput(format!("password required for new login '{k}'")));
            } else {
                None
            };
            patches.push(crate::worker::LoginCredPatch { original_key: c.original_key.clone(), key: k, service, login, new_password });
        }
        Some(patches)
    } else {
        None
    };

    Ok(ValidatedUpdateEntry {
        entry_name: form.entry_name.clone(),
        new_secret,
        login_creds,
        new_receivers,
        replace_note,
        note: note_val,
        kind,
        description,
        tags,
        expects,
        receiver_target,
    })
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
    UnlockEditNote { name: String },
    Delete { name: String },
    Repin,
}

pub(super) fn extract_edit_note_from_record(
    rec: pin_vault_core::model::DecryptedRecord,
    is_note_entry: bool,
) -> Result<Zeroizing<String>, CoreError> {
    if is_note_entry {
        let bytes = rec
            .secrets
            .first()
            .ok_or_else(|| CoreError::InvalidInput("note entry has no secret value".into()))?
            .value
            .as_bytes();
        let text = std::str::from_utf8(bytes)
            .map_err(|_| CoreError::InvalidInput("note value is not valid UTF-8".into()))?;
        Ok(Zeroizing::new(text.to_owned()))
    } else {
        Ok(rec.note)
    }
}

/// Active top-level context tab on the Home screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HomeTab {
    #[default]
    Secrets,
    Logins,
    Notes,
}

pub struct VaultUiState {
    pub vault_dir: PathBuf,
    pub view: ManagerView,
    pub theme: ThemePreference,
    pub entries: Vec<VaultEntryInfo>,
    pub entry_meta: BTreeMap<String, EntryMetadata>,
    pub active_tab: HomeTab,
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
    vault_snapshot: VaultSnapshot,
    vault_watcher: Option<VaultWatcher>,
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
            entry_meta: BTreeMap::new(),
            active_tab: HomeTab::default(),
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
            vault_snapshot: VaultSnapshot::default(),
            vault_watcher: None,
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
        self.entry_meta = self
            .entries
            .iter()
            .filter_map(|e| {
                MetaStore::read_entry_meta(&self.vault_dir, &e.name)
                    .map(|m| (e.name.clone(), m))
            })
            .collect();
        if let Some(ref selected) = self.selected_entry {
            if !self.entries.iter().any(|e| &e.name == selected) {
                self.selected_entry = None;
            }
        }
        if self.selected_entry.is_none() {
            self.selected_entry = self.entries.first().map(|e| e.name.clone());
        }
        self.vault_snapshot = capture_vault_snapshot(&self.vault_dir);
        Ok(())
    }

    /// Start the background filesystem watcher using the default polling interval.
    pub fn start_vault_watcher(&mut self, ctx: Option<egui::Context>) {
        self.start_vault_watcher_with_interval(DEFAULT_WATCH_INTERVAL, ctx);
    }

    /// Start or replace the background filesystem watcher with a custom polling interval.
    pub fn start_vault_watcher_with_interval(
        &mut self,
        interval: Duration,
        ctx: Option<egui::Context>,
    ) {
        self.stop_vault_watcher();
        let initial = self.vault_snapshot.clone();
        self.vault_watcher = Some(VaultWatcher::spawn(
            self.vault_dir.clone(),
            initial,
            interval,
            ctx,
        ));
    }

    /// Stop the background filesystem watcher if it is running.
    pub fn stop_vault_watcher(&mut self) {
        self.vault_watcher = None;
    }

    /// Reload vault metadata when an external snapshot differs from the cached snapshot.
    pub fn apply_external_vault_snapshot(&mut self, snapshot: VaultSnapshot) -> bool {
        if snapshot == self.vault_snapshot {
            return false;
        }
        let clear_viewed = self.viewed_secret.as_ref().is_some_and(|v| {
            let bin_name = format!("{}.bin", v.entry_name);
            self.vault_snapshot.files.get(&bin_name) != snapshot.files.get(&bin_name)
        });
        if clear_viewed {
            self.clear_viewed_secret();
        }
        match self.refresh() {
            Ok(()) => true,
            Err(err) => {
                self.status_banner = Some(StatusBanner::error(friendly_error_message(&err)));
                false
            }
        }
    }

    /// Poll the background watcher channel and reload metadata when a change is queued.
    pub fn poll_vault_watcher(&mut self) -> bool {
        let latest = self
            .vault_watcher
            .as_ref()
            .and_then(VaultWatcher::poll_latest);
        match latest {
            Some(snapshot) => self.apply_external_vault_snapshot(snapshot),
            None => false,
        }
    }

    /// Immediately capture a snapshot and reload metadata if the vault changed on disk.
    pub fn sync_vault_if_changed(&mut self) -> bool {
        let snapshot = capture_vault_snapshot(&self.vault_dir);
        self.apply_external_vault_snapshot(snapshot)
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
                let in_meta = self.entry_meta.get(&entry.name).is_some_and(|m| {
                    m.attributes
                        .values()
                        .any(|v| v.to_ascii_lowercase().contains(&query))
                        || m.secrets.iter().any(|s| {
                            s.key.to_ascii_lowercase().contains(&query)
                                || s.attributes
                                    .values()
                                    .any(|v| v.to_ascii_lowercase().contains(&query))
                        })
                });
                in_name
                    || in_desc
                    || in_kind
                    || in_expects
                    || in_target
                    || in_tags
                    || in_receivers
                    || in_meta
            })
            .collect()
    }

    /// Return true when an entry routes to the Logins tab.
    pub fn is_login_entry(&self, name: &str) -> bool {
        self.entry_meta.get(name).is_some_and(|meta| {
            meta.attributes.contains_key(ATTR_SERVICE)
                || meta.attributes.contains_key(ATTR_LOGIN)
                || meta.secrets.iter().any(|s| {
                    s.attributes.contains_key(ATTR_SERVICE)
                        || s.attributes.contains_key(ATTR_LOGIN)
                })
        })
    }

    /// Return true when an entry is a standalone encrypted note.
    pub fn is_note_entry(&self, name: &str) -> bool {
        self.entry_meta.get(name).is_some_and(|meta| {
            meta.kind.as_deref() == Some(KIND_NOTE)
                && !self.is_login_entry(name)
                && meta.receivers.is_empty()
                && meta.receiver_command.is_none()
                && meta.receiver_present != Some(true)
        })
    }

    /// Return a public metadata attribute value for an entry.
    pub fn entry_attribute(&self, name: &str, key: &str) -> Option<&str> {
        self.entry_meta
            .get(name)
            .and_then(|meta| {
                meta.attributes
                    .get(key)
                    .or_else(|| meta.secrets.first().and_then(|s| s.attributes.get(key)))
            })
            .map(String::as_str)
    }

    /// Return non-secret key metadata entries for an entry.
    pub fn entry_secret_items(&self, name: &str) -> &[SecretMetadata] {
        self.entry_meta
            .get(name)
            .map(|meta| meta.secrets.as_slice())
            .unwrap_or(&[])
    }

    /// Return `(secrets_count, logins_count)` across all loaded entries.
    pub fn tab_counts(&self) -> (usize, usize) {
        let logins = self
            .entries
            .iter()
            .filter(|e| self.is_login_entry(&e.name))
            .count();
        (self.entries.len().saturating_sub(logins), logins)
    }

    /// Return entries matching filters and active tab (search spans both tabs).
    pub fn visible_entries(&self) -> Vec<&VaultEntryInfo> {
        let query_active = !self.search_text.trim().is_empty();
        self.filtered_entries()
            .into_iter()
            .filter(|entry| {
                if query_active {
                    return true;
                }
                let is_login = self.is_login_entry(&entry.name);
                match self.active_tab {
                    HomeTab::Secrets => !is_login,
                    HomeTab::Logins => is_login,
                    HomeTab::Notes => self.is_note_entry(&entry.name),
                }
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
        let tab = self.active_tab;
        self.close_dialog();
        self.active_dialog = ActiveDialog::AddEntry(AddEntryForm::for_tab(tab));
    }

    /// Open the Update Entry dialog for the selected entry.
    pub fn open_update_dialog(&mut self) {
        let Some(info) = self.selected_entry_info().cloned() else {
            self.status_banner = Some(StatusBanner::error("Select an entry first."));
            return;
        };
        let is_note = self.is_note_entry(&info.name);
        let is_login = self.is_login_entry(&info.name);
        let prefilled = self.viewed_secret.as_ref().filter(|v| v.entry_name == info.name).and_then(|v| {
            if is_note { v.secret_utf8.clone() } else { Some(v.note.clone()) }
        });
        self.close_dialog();
        let mut form = UpdateEntryForm::from_entry(&info);
        form.is_note_entry = is_note;
        form.is_login_entry = is_login;
        if is_login {
            if let Some(meta) = self.entry_meta.get(&info.name) {
                let per_secret = meta.secrets.len() > 1
                    || meta.secrets.iter().any(|s| s.attributes.contains_key(ATTR_SERVICE) || s.attributes.contains_key(ATTR_LOGIN));
                if per_secret {
                    form.login_creds = meta.secrets.iter().map(|s| LoginCredDraft {
                        original_key: Some(s.key.clone()),
                        key: s.key.clone(),
                        service: s.attributes.get(ATTR_SERVICE).cloned().unwrap_or_default(),
                        login: s.attributes.get(ATTR_LOGIN).cloned().unwrap_or_default(),
                        new_password: Zeroizing::new(String::new()),
                        revealed: false,
                    }).collect();
                } else {
                    let key = meta.secrets.first().map(|s| s.key.clone())
                        .unwrap_or_else(|| pin_vault_core::meta::DEFAULT_SECRET_KEY.to_owned());
                    form.login_creds = vec![LoginCredDraft {
                        original_key: Some(key.clone()),
                        key,
                        service: meta.attributes.get(ATTR_SERVICE).cloned().unwrap_or_default(),
                        login: meta.attributes.get(ATTR_LOGIN).cloned().unwrap_or_default(),
                        new_password: Zeroizing::new(String::new()),
                        revealed: false,
                    }];
                }
            }
        }
        if let Some(note) = prefilled { form.complete_note_unlock(note); }
        self.active_dialog = ActiveDialog::UpdateEntry(form);
    }

    /// Decrypt only the encrypted note for the active `UpdateEntry` dialog without mutating `viewed_secret`.
    pub fn submit_unlock_edit_note(&mut self, outer: &dyn OuterLayer) -> Result<(), CoreError> {
        let (entry_name, pin_text) = match &mut self.active_dialog {
            ActiveDialog::UpdateEntry(form) => {
                form.note_unlock_error = None;
                form.note_unlock_pin_revealed = false;
                (form.entry_name.clone(), std::mem::take(&mut form.note_unlock_pin))
            }
            _ => return Ok(()),
        };
        if pin_text.is_empty() {
            if let ActiveDialog::UpdateEntry(ref mut form) = self.active_dialog {
                form.fail_note_unlock("Enter a PIN.".into());
            }
            return Err(CoreError::AuthFailed("no PIN given".into()));
        }
        let pin = PinBuffer::from_string((*pin_text).clone());
        drop(pin_text);
        let rec_res = decrypt_entry_record(&self.vault_dir, &entry_name, &pin, outer);
        drop(pin);
        match rec_res {
            Ok(rec) => {
                if let ActiveDialog::UpdateEntry(ref mut f) = self.active_dialog {
                    if f.entry_name == entry_name {
                        match extract_edit_note_from_record(rec, f.is_note_entry) {
                            Ok(note) => f.complete_note_unlock(note),
                            Err(err) => {
                                f.fail_note_unlock(friendly_error_message(&err));
                                return Err(err);
                            }
                        }
                    }
                }
                Ok(())
            }
            Err(err) => {
                let msg = friendly_error_message(&err);
                if let ActiveDialog::UpdateEntry(ref mut f) = self.active_dialog {
                    if f.entry_name == entry_name { f.fail_note_unlock(msg); }
                }
                Err(err)
            }
        }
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

        let rec_res = decrypt_entry_record(&self.vault_dir, &entry_name, &pin, outer);
        drop(pin);

        self.dialog_pin_revealed = false;
        match rec_res {
            Ok(rec) => {
                self.clear_viewed_secret();
                self.viewed_secret = Some(ViewedSecretState::from_v3_record(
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

    /// Advance time-based auto-clear deadlines for viewed secrets and clipboard contents.
    pub fn tick(&mut self, now: Instant) {
        self.poll_vault_watcher();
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
        self.stop_vault_watcher();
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

        match validated.v3_record {
            Some(ref rec) => encrypt_and_store_record(&self.vault_dir, &validated.name, &pin, rec, &validated.meta, outer)?,
            None => encrypt_and_store_entry_receivers(
                &self.vault_dir, &validated.name, &pin, &validated.receivers,
                &validated.secret, validated.note.as_str(), &validated.meta, outer,
            )?,
        }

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
                    if form.field_errors.receiver.is_some() || form.field_errors.expects.is_some() {
                        form.receivers_section_open = true;
                    }
                    if form.field_errors.secret.is_some() {
                        form.replace_secret_section_open = true;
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

        let req = crate::worker::UpdateEntryRequest {
            vault_dir: self.vault_dir.clone(), entry_name: validated.entry_name.clone(), pin,
            new_secret: validated.new_secret, login_creds: validated.login_creds,
            new_receivers: validated.new_receivers,
            replace_note: validated.replace_note, note: validated.note, kind: validated.kind,
            description: validated.description, tags: validated.tags, expects: validated.expects,
            receiver_target: validated.receiver_target,
            existing_meta: self.entry_meta.get(&validated.entry_name).cloned(),
        };
        crate::worker::update_entry_single_decrypt(&req, outer)?;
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
                Upd::Delivery(Ev::Started { entry, target, .. }) => {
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
            match decrypt_entry_record(vault_dir, &entry.name, &pin, outer) {
                Ok(rec) => {
                    any_decrypted = true;
                    let secret_tags = secret_tags_for_entry(vault_dir, &entry.name);
                    let filter = pin_vault_core::delivery::DeliveryFilter::default();
                    match pin_vault_core::delivery::plan_entry_delivery(
                        &entry.name,
                        &entry.tags,
                        &secret_tags,
                        &rec,
                        &filter,
                    ) {
                        Ok(plan) => {
                            for target in &plan.targets {
                                if let Err(err) =
                                    deliver_planned_target(&entry.name, target, deliverer)
                                {
                                    let label = if target.target.is_empty() {
                                        entry.name.clone()
                                    } else {
                                        format!("{} [{}]", entry.name, target.target)
                                    };
                                    failures
                                        .push(format!("{label}: {}", friendly_error_message(&err)));
                                }
                            }
                        }
                        Err(err) => {
                            failures.push(format!(
                                "{}: {}",
                                entry.name,
                                friendly_error_message(&err)
                            ));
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

        let verified = pin_vault_core::decrypt_entry(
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
