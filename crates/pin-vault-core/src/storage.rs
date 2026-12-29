use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use rand::rngs::OsRng;
use rand::RngCore;

use zeroize::Zeroizing;

use crate::crypto::{
    decrypt_v4, decrypt_v4_record, encrypt_v4, encrypt_v4_receivers, encrypt_v4_record,
};
use crate::error::CoreError;
use crate::memory::{validate_receivers, DecryptedRecord, PinBuffer, ReceiverSpec, SecretBytes};
use crate::meta::{
    validate_attributes, validate_entry_name, validate_secret_key, DeliveryPayloadMode,
    EntryFormat, EntryMetadata, MetaStore, ReceiverMetadata, SecretBinding, SecretMetadata,
    DEFAULT_SECRET_KEY,
};
use crate::model::{
    DecryptedRecord as ModelDecryptedRecord, DeleteSecretPolicy,
    ReceiverSpec as ModelReceiverSpec,
};
use crate::outer::{OuterLayer, MAX_OUTER_BLOB_BYTES};
use crate::process::format_receiver_argv;

#[cfg(feature = "test-seams")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaultPoint {
    StoreAfterBinWrite,
    StoreAfterMetaWrite,
    StoreBeforeRename,
    RepinDuringStage,
    RepinMidRename,
}

#[cfg(feature = "test-seams")]
pub trait FaultHook: Send + Sync {
    fn on_point(&self, point: FaultPoint, entry: &str, index: usize) -> Result<(), CoreError>;
}

#[cfg(feature = "test-seams")]
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopFaultHook;

#[cfg(feature = "test-seams")]
impl FaultHook for NoopFaultHook {
    fn on_point(&self, _point: FaultPoint, _entry: &str, _index: usize) -> Result<(), CoreError> {
        Ok(())
    }
}

#[cfg(feature = "test-seams")]
#[derive(Debug, Default, Clone, Copy)]
pub struct EnvFaultHook;

#[cfg(feature = "test-seams")]
impl FaultHook for EnvFaultHook {
    fn on_point(&self, point: FaultPoint, entry: &str, index: usize) -> Result<(), CoreError> {
        let Ok(spec) = std::env::var("PIN_VAULT_TEST_FAULT") else {
            return Ok(());
        };
        if spec.is_empty() {
            return Ok(());
        }
        let target_name = match point {
            FaultPoint::StoreAfterBinWrite => "store_after_bin_write",
            FaultPoint::StoreAfterMetaWrite => "store_after_meta_write",
            FaultPoint::StoreBeforeRename => "store_before_rename",
            FaultPoint::RepinDuringStage => "repin_during_stage",
            FaultPoint::RepinMidRename => "repin_mid_rename",
        };
        let (fault_key, selector) = match spec.split_once(':') {
            Some((k, s)) => (k, Some(s)),
            None => (spec.as_str(), None),
        };
        if fault_key == target_name {
            if let Some(sel) = selector {
                let idx_match = sel.parse::<usize>().is_ok_and(|i| i == index);
                if !idx_match && sel != entry {
                    return Ok(());
                }
            }
            return Err(CoreError::Io(format!(
                "injected fault at {target_name} ({entry})"
            )));
        }
        Ok(())
    }
}

fn random_suffix() -> u64 {
    OsRng.next_u64()
}

/// Ensure the vault directory exists with `0700` permissions on Unix.
pub fn ensure_vault_dir(vault_dir: &Path) -> Result<(), CoreError> {
    if !vault_dir.exists() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            let mut builder = fs::DirBuilder::new();
            builder.recursive(true).mode(0o700);
            builder.create(vault_dir)?;
        }
        #[cfg(not(unix))]
        {
            fs::create_dir_all(vault_dir)?;
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(vault_dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn write_private_file_synced(path: &Path, bytes: &[u8]) -> Result<(), CoreError> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(path)?;
    file.write_all(bytes)?;
    file.flush()?;
    file.sync_all()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

fn sync_dir(vault_dir: &Path) -> Result<(), CoreError> {
    #[cfg(unix)]
    {
        let dir = fs::File::open(vault_dir)?;
        dir.sync_all()?;
    }
    #[cfg(not(unix))]
    {
        let _ = vault_dir;
    }
    Ok(())
}

fn has_stale_backups(vault_dir: &Path) -> Result<bool, CoreError> {
    if !vault_dir.exists() {
        return Ok(false);
    }
    for item in fs::read_dir(vault_dir)? {
        let entry = item?;
        if let Some(name) = entry.file_name().to_str() {
            if name.starts_with('.') && name.ends_with(".bak") {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

#[cfg(feature = "test-seams")]
fn trigger_fault(
    hook: &dyn FaultHook,
    point: FaultPoint,
    entry: &str,
    index: usize,
) -> Result<(), CoreError> {
    hook.on_point(point, entry, index)
}

fn store_entry_inner(
    vault_dir: &Path,
    name: &str,
    wrapped_bin: &[u8],
    meta: &EntryMetadata,
    #[cfg(feature = "test-seams")] hook: &dyn FaultHook,
) -> Result<(), CoreError> {
    validate_entry_name(name)?;
    ensure_vault_dir(vault_dir)?;

    let pid = std::process::id();
    let rnd = random_suffix();
    let bin_tmp = vault_dir.join(format!(".{name}.{pid}.{rnd:016x}.bin.tmp"));
    let meta_tmp = vault_dir.join(format!(".{name}.{pid}.{rnd:016x}.meta.tmp"));
    let bin_dst = vault_dir.join(format!("{name}.bin"));
    let meta_dst = vault_dir.join(format!("{name}.meta"));

    let meta_bytes = meta.to_json_bytes()?;

    let res = (|| -> Result<(), CoreError> {
        write_private_file_synced(&bin_tmp, wrapped_bin)?;
        #[cfg(feature = "test-seams")]
        trigger_fault(hook, FaultPoint::StoreAfterBinWrite, name, 0)?;

        let bin_meta = fs::metadata(&bin_tmp)?;
        if bin_meta.len() == 0 {
            return Err(CoreError::Io("staged encrypted file is empty".into()));
        }

        write_private_file_synced(&meta_tmp, &meta_bytes)?;
        #[cfg(feature = "test-seams")]
        trigger_fault(hook, FaultPoint::StoreAfterMetaWrite, name, 0)?;

        #[cfg(feature = "test-seams")]
        trigger_fault(hook, FaultPoint::StoreBeforeRename, name, 0)?;

        fs::rename(&bin_tmp, &bin_dst)?;
        fs::rename(&meta_tmp, &meta_dst)?;
        sync_dir(vault_dir)?;
        Ok(())
    })();

    if res.is_err() {
        let _ = fs::remove_file(&bin_tmp);
        let _ = fs::remove_file(&meta_tmp);
    }
    res
}

/// Atomically write `<name>.bin` and `<name>.meta` inside `vault_dir`.
pub fn store_entry(
    vault_dir: &Path,
    name: &str,
    wrapped_bin: &[u8],
    meta: &EntryMetadata,
) -> Result<(), CoreError> {
    #[cfg(feature = "test-seams")]
    {
        store_entry_inner(vault_dir, name, wrapped_bin, meta, &EnvFaultHook)
    }
    #[cfg(not(feature = "test-seams"))]
    {
        store_entry_inner(vault_dir, name, wrapped_bin, meta)
    }
}

#[cfg(feature = "test-seams")]
pub fn store_entry_with_fault(
    vault_dir: &Path,
    name: &str,
    wrapped_bin: &[u8],
    meta: &EntryMetadata,
    hook: &dyn FaultHook,
) -> Result<(), CoreError> {
    store_entry_inner(vault_dir, name, wrapped_bin, meta, hook)
}

/// Encrypt an entry as `pin-vault4`, wrap with `outer`, and store atomically.
#[allow(clippy::too_many_arguments)]
pub fn encrypt_and_store_entry(
    vault_dir: &Path,
    name: &str,
    pin: &PinBuffer,
    receiver_argv: &[String],
    secret: &SecretBytes,
    note: &str,
    meta: &EntryMetadata,
    outer: &dyn OuterLayer,
) -> Result<(), CoreError> {
    let envelope = encrypt_v4(name, pin, receiver_argv, secret, note)?;
    let wrapped = outer.wrap(&envelope)?;
    let mut stored_meta = meta.clone();
    let has_receiver = !receiver_argv.is_empty();
    stored_meta.receiver_present = Some(has_receiver);
    stored_meta.receiver_command = has_receiver.then(|| format_receiver_argv(receiver_argv));
    stored_meta.receivers.clear();
    store_entry(vault_dir, name, &wrapped, &stored_meta)
}

fn receivers_to_metadata(receivers: &[ReceiverSpec]) -> Vec<ReceiverMetadata> {
    receivers
        .iter()
        .map(|r| ReceiverMetadata {
            target: r.target.clone(),
            command: format_receiver_argv(&r.argv),
            tags: r.tags.clone(),
            binding: Default::default(),
            payload_mode: Default::default(),
        })
        .collect()
}

/// Encrypt a multi-receiver entry as `pin-vault4` v2, wrap with `outer`, and store atomically.
#[allow(clippy::too_many_arguments)]
pub fn encrypt_and_store_entry_receivers(
    vault_dir: &Path,
    name: &str,
    pin: &PinBuffer,
    receivers: &[ReceiverSpec],
    secret: &SecretBytes,
    note: &str,
    meta: &EntryMetadata,
    outer: &dyn OuterLayer,
) -> Result<(), CoreError> {
    validate_receivers(receivers)?;
    let envelope = encrypt_v4_receivers(name, pin, receivers, secret, note)?;
    let wrapped = outer.wrap(&envelope)?;
    let mut stored_meta = meta.clone();
    let has_receiver = !receivers.is_empty();
    stored_meta.receiver_present = Some(has_receiver);
    stored_meta.receiver_command = receivers.first().map(|r| format_receiver_argv(&r.argv));
    if let Some(first) = receivers.first() {
        if !first.target.is_empty() {
            stored_meta.receiver_target = Some(first.target.clone());
        }
    }
    stored_meta.receivers = receivers_to_metadata(receivers);
    store_entry(vault_dir, name, &wrapped, &stored_meta)
}

fn model_receivers_to_metadata(receivers: &[ModelReceiverSpec]) -> Vec<ReceiverMetadata> {
    receivers
        .iter()
        .map(|r| ReceiverMetadata {
            target: r.target.clone(),
            command: format_receiver_argv(&r.argv),
            tags: r.tags.clone(),
            binding: r.binding.clone(),
            payload_mode: r.payload_mode,
        })
        .collect()
}

fn build_schema3_meta(record: &ModelDecryptedRecord, source: Option<&EntryMetadata>) -> EntryMetadata {
    let secrets = record.secrets.iter().map(|item| {
        source.and_then(|m| m.secrets.iter().find(|s| s.key == item.key)).cloned().unwrap_or_else(|| {
            SecretMetadata {
                key: item.key.clone(),
                kind: None,
                description: None,
                tags: Vec::new(),
                expects: None,
                attributes: BTreeMap::new(),
            }
        })
    }).collect();
    let first = record.receivers.first();
    EntryMetadata {
        schema: 3,
        format: Some(EntryFormat::PinVault4.as_str().to_string()),
        receiver_present: Some(!record.receivers.is_empty()),
        receiver_command: first.map(|r| format_receiver_argv(&r.argv)),
        kind: source.and_then(|m| m.kind.clone()),
        description: source.and_then(|m| m.description.clone()),
        tags: source.map(|m| m.tags.clone()).unwrap_or_default(),
        expects: source.and_then(|m| m.expects.clone()),
        receiver_target: first.filter(|r| !r.target.is_empty()).map(|r| r.target.clone()).or_else(|| source.and_then(|m| m.receiver_target.clone())),
        secrets,
        attributes: source.map(|m| m.attributes.clone()).unwrap_or_default(),
        receivers: model_receivers_to_metadata(&record.receivers),
    }
}

/// Encrypt a composite v3 record, wrap with `outer`, and write Schema 3 `.meta` atomically.
pub fn encrypt_and_store_record(
    vault_dir: &Path,
    name: &str,
    pin: &PinBuffer,
    record: &ModelDecryptedRecord,
    meta: &EntryMetadata,
    outer: &dyn OuterLayer,
) -> Result<(), CoreError> {
    let stored_meta = build_schema3_meta(record, Some(meta));
    validate_attributes(&stored_meta.attributes)?;
    for secret in &stored_meta.secrets {
        validate_attributes(&secret.attributes)?;
    }
    let envelope = encrypt_v4_record(name, pin, record)?;
    let wrapped = outer.wrap(&envelope)?;
    store_entry(vault_dir, name, &wrapped, &stored_meta)
}

fn replace_key_in_bindings(receivers: &mut [ReceiverMetadata], old_key: &str, new_key: &str) {
    for recv in receivers {
        if let SecretBinding::Keys(keys) = &mut recv.binding {
            for key in keys {
                if key == old_key {
                    *key = new_key.to_string();
                }
            }
        }
    }
}

/// Rename a secret key inside a record and update matching metadata and bindings atomically.
pub fn rename_secret(
    record: &mut ModelDecryptedRecord,
    meta: &mut EntryMetadata,
    old_key: &str,
    new_key: &str,
) -> Result<(), CoreError> {
    validate_secret_key(old_key)?;
    validate_secret_key(new_key)?;
    let Some(idx) = record.secrets.iter().position(|s| s.key == old_key) else {
        return Err(CoreError::InvalidInput(format!("secret key not found: {old_key}")));
    };
    if old_key == new_key {
        return Ok(());
    }
    if record.secrets.iter().any(|s| s.key == new_key) {
        return Err(CoreError::InvalidInput(format!("secret key already exists: {new_key}")));
    }
    record.secrets[idx].key = new_key.to_string();
    for recv in &mut record.receivers {
        if let SecretBinding::Keys(keys) = &mut recv.binding {
            for key in keys {
                if key == old_key {
                    *key = new_key.to_string();
                }
            }
        }
    }
    for sec in &mut meta.secrets {
        if sec.key == old_key {
            sec.key = new_key.to_string();
        }
    }
    replace_key_in_bindings(&mut meta.receivers, old_key, new_key);
    Ok(())
}

/// Delete a secret from a record and metadata under the requested referential policy.
pub fn delete_secret(
    record: &mut ModelDecryptedRecord,
    meta: &mut EntryMetadata,
    key: &str,
    policy: DeleteSecretPolicy,
) -> Result<(), CoreError> {
    let Some(idx) = record.secrets.iter().position(|s| s.key == key) else {
        return Err(CoreError::InvalidInput(format!("secret key not found: {key}")));
    };
    if record.secrets.len() <= 1 {
        return Err(CoreError::InvalidInput(
            "cannot delete the last secret in an entry".into(),
        ));
    }
    let refs_key = |b: &SecretBinding| matches!(b, SecretBinding::Keys(keys) if keys.iter().any(|k| k == key));
    let affected: Vec<String> = record
        .receivers
        .iter()
        .filter(|r| refs_key(&r.binding))
        .map(|r| r.target.clone())
        .collect();
    match policy {
        DeleteSecretPolicy::Reject if !affected.is_empty() => {
            return Err(CoreError::ReferentialIntegrity {
                secret_key: key.to_string(),
                affected_receivers: affected,
            });
        }
        DeleteSecretPolicy::UnlinkOnly => {
            let orphaned: Vec<String> = record.receivers.iter()
                .filter(|r| matches!(&r.binding, SecretBinding::Keys(keys) if keys.len() == 1 && keys[0] == key))
                .map(|r| r.target.clone()).collect();
            if !orphaned.is_empty() {
                return Err(CoreError::ReferentialIntegrity { secret_key: key.to_string(), affected_receivers: orphaned });
            }
            for recv in &mut record.receivers {
                if let SecretBinding::Keys(keys) = &mut recv.binding { keys.retain(|k| k != key); }
            }
            for recv in &mut meta.receivers {
                if let SecretBinding::Keys(keys) = &mut recv.binding { keys.retain(|k| k != key); }
            }
        }
        DeleteSecretPolicy::CascadeRemoveReceivers => {
            record.receivers.retain(|r| !refs_key(&r.binding));
            meta.receivers.retain(|r| !refs_key(&r.binding));
        }
        DeleteSecretPolicy::Reject => {}
    }
    record.secrets.remove(idx);
    meta.secrets.retain(|s| s.key != key);
    Ok(())
}

fn read_and_unwrap_entry(
    vault_dir: &Path,
    name: &str,
    outer: &dyn OuterLayer,
) -> Result<Zeroizing<Vec<u8>>, CoreError> {
    validate_entry_name(name)?;
    let bin_path = vault_dir.join(format!("{name}.bin"));
    if !bin_path.is_file() {
        return Err(CoreError::NotFound(format!(
            "nothing stored as {name}: pin-vault list shows the names"
        )));
    }
    if fs::metadata(&bin_path)?.len() > MAX_OUTER_BLOB_BYTES as u64 {
        return Err(CoreError::AuthFailed(
            "encrypted entry exceeds maximum outer blob size".into(),
        ));
    }
    let wrapped = fs::read(&bin_path)?;
    let unwrapped = outer.unwrap(&wrapped)?;
    if !unwrapped.starts_with(b"PVLT") {
        return Err(CoreError::AuthFailed(
            "unrecognized encrypted entry format".into(),
        ));
    }
    Ok(unwrapped)
}

/// Decrypt and verify `<name>.bin` (`pin-vault4` only).
pub fn decrypt_entry(
    vault_dir: &Path,
    name: &str,
    pin: &PinBuffer,
    outer: &dyn OuterLayer,
) -> Result<DecryptedRecord, CoreError> {
    let unwrapped = read_and_unwrap_entry(vault_dir, name, outer)?;
    decrypt_v4(&unwrapped, name, pin)
}

/// Decrypt and verify `<name>.bin` into a composite `model::DecryptedRecord`.
pub fn decrypt_entry_record(
    vault_dir: &Path,
    name: &str,
    pin: &PinBuffer,
    outer: &dyn OuterLayer,
) -> Result<ModelDecryptedRecord, CoreError> {
    let unwrapped = read_and_unwrap_entry(vault_dir, name, outer)?;
    decrypt_v4_record(&unwrapped, name, pin)
}

/// Verify `pin` against at least one entry in `names`, returning the first match.
pub fn verify_pin_any(
    vault_dir: &Path,
    names: &[String],
    pin: &PinBuffer,
    outer: &dyn OuterLayer,
) -> Result<(String, DecryptedRecord), CoreError> {
    if names.is_empty() {
        return Err(CoreError::NotFound(
            "nothing stored yet: pin-vault add <name>".into(),
        ));
    }
    let mut last_outer_err: Option<CoreError> = None;
    for name in names {
        match decrypt_entry_record(vault_dir, name, pin, outer) {
            Ok(rec) => {
                let Some(secret) = rec.secrets.into_iter().next().map(|item| item.value) else {
                    last_outer_err = None;
                    continue;
                };
                let receivers: Vec<ReceiverSpec> = rec
                    .receivers
                    .into_iter()
                    .map(|r| ReceiverSpec {
                        target: r.target.clone(),
                        argv: r.argv.clone(),
                        tags: r.tags.clone(),
                    })
                    .collect();
                let receiver_argv = receivers
                    .first()
                    .map(|r| r.argv.clone())
                    .unwrap_or_default();
                let legacy = DecryptedRecord {
                    format: rec.format,
                    receiver_argv,
                    receivers,
                    secret,
                    note: rec.note,
                };
                return Ok((name.clone(), legacy));
            }
            Err(err @ CoreError::OuterLayer(_)) => last_outer_err = Some(err),
            Err(_) => continue,
        }
    }
    if let Some(err) = last_outer_err {
        return Err(err);
    }
    Err(CoreError::AuthFailed(
        "wrong PIN, or entry is corrupted".into(),
    ))
}

/// Verify `pin` on `<name>.bin`, then remove `<name>.bin` and `<name>.meta`.
pub fn remove_entry(
    vault_dir: &Path,
    name: &str,
    pin: &PinBuffer,
    outer: &dyn OuterLayer,
) -> Result<(), CoreError> {
    let _ = decrypt_entry_record(vault_dir, name, pin, outer)?;
    let bin_path = vault_dir.join(format!("{name}.bin"));
    let meta_path = vault_dir.join(format!("{name}.meta"));
    fs::remove_file(&bin_path)?;
    if meta_path.exists() {
        fs::remove_file(&meta_path)?;
    }
    sync_dir(vault_dir)?;
    Ok(())
}

struct StagedEntry {
    name: String,
    bin_tmp: PathBuf,
    meta_tmp: PathBuf,
    bin_dst: PathBuf,
    meta_dst: PathBuf,
    bin_bak: PathBuf,
    meta_bak: PathBuf,
    had_meta: bool,
    bin_backed_up: bool,
    meta_backed_up: bool,
    renamed: bool,
}

fn record_needs_payload_v3(rec: &ModelDecryptedRecord) -> bool {
    if rec.secrets.len() != 1
        || rec.secrets[0].key != DEFAULT_SECRET_KEY
        || !rec.secrets[0].note.is_empty()
    {
        return true;
    }
    rec.receivers.iter().any(|r| {
        r.payload_mode != DeliveryPayloadMode::Auto
            || r.binding != SecretBinding::Keys(vec![DEFAULT_SECRET_KEY.to_string()])
    })
}

fn model_record_to_envelope(
    name: &str,
    pin: &PinBuffer,
    rec: &ModelDecryptedRecord,
) -> Result<Vec<u8>, CoreError> {
    if record_needs_payload_v3(rec) {
        return encrypt_v4_record(name, pin, rec);
    }
    let secret = &rec.secrets[0].value;
    let use_v2 = rec.receivers.len() > 1
        || rec
            .receivers
            .iter()
            .any(|r| !r.target.is_empty() || !r.tags.is_empty());
    if use_v2 {
        let specs: Vec<ReceiverSpec> = rec
            .receivers
            .iter()
            .map(|r| ReceiverSpec::new(r.target.clone(), r.argv.clone(), r.tags.clone()))
            .collect::<Result<_, _>>()?;
        encrypt_v4_receivers(name, pin, &specs, secret, rec.note.as_str())
    } else {
        let argv = rec.receivers.first().map(|r| r.argv.as_slice()).unwrap_or(&[]);
        encrypt_v4(name, pin, argv, secret, rec.note.as_str())
    }
}

fn cleanup_staged_tmps(staged: &[StagedEntry]) {
    for item in staged {
        let _ = fs::remove_file(&item.bin_tmp);
        let _ = fs::remove_file(&item.meta_tmp);
    }
}

fn rollback_backups(staged: &mut [StagedEntry]) {
    for item in staged.iter_mut().rev() {
        if item.renamed {
            let _ = fs::remove_file(&item.bin_dst);
            let _ = fs::remove_file(&item.meta_dst);
        }
        if item.bin_backed_up && item.bin_bak.exists() {
            let _ = fs::rename(&item.bin_bak, &item.bin_dst);
        }
        if item.meta_backed_up && item.meta_bak.exists() {
            let _ = fs::rename(&item.meta_bak, &item.meta_dst);
        }
    }
    cleanup_staged_tmps(staged);
}

#[allow(clippy::too_many_arguments)]
fn atomic_batch_rewrite(
    vault_dir: &Path,
    targets: &[(String, ModelDecryptedRecord)],
    verify_pin: &PinBuffer,
    outer: &dyn OuterLayer,
    #[cfg(feature = "test-seams")] hook: &dyn FaultHook,
) -> Result<(), CoreError> {
    if targets.is_empty() {
        return Ok(());
    }
    if has_stale_backups(vault_dir)? {
        return Err(CoreError::Io(
            "stale backup files (.*.bak) exist in vault directory; inspect and recover before retrying"
                .into(),
        ));
    }

    let pid = std::process::id();
    let mut staged = Vec::with_capacity(targets.len());

    // Step 3: Stage all new .bin.tmp and .meta.tmp files with sync_all.
    for (idx, (name, rec)) in targets.iter().enumerate() {
        let envelope = model_record_to_envelope(name, verify_pin, rec)?;
        let wrapped = outer.wrap(&envelope)?;
        let existing_meta = MetaStore::read_entry_meta(vault_dir, name);
        let mut meta = build_schema3_meta(rec, existing_meta.as_ref());
        let needs_v3 = record_needs_payload_v3(rec);
        let is_legacy_v1 = !needs_v3 && rec.receivers.len() <= 1 && rec.receivers.iter().all(|r| r.target.is_empty() && r.tags.is_empty());
        if !needs_v3 && existing_meta.as_ref().map_or(true, |m| m.schema < 3) {
            meta.schema = 2;
            meta.secrets.clear();
            if is_legacy_v1 {
                meta.receivers.clear();
            }
        }
        let meta_bytes = meta.to_json_bytes()?;

        let rnd = random_suffix();
        let bin_tmp = vault_dir.join(format!(".{name}.{pid}.{rnd:016x}.bin.tmp"));
        let meta_tmp = vault_dir.join(format!(".{name}.{pid}.{rnd:016x}.meta.tmp"));
        let bin_dst = vault_dir.join(format!("{name}.bin"));
        let meta_dst = vault_dir.join(format!("{name}.meta"));
        let bin_bak = vault_dir.join(format!(".{name}.{pid}.bin.bak"));
        let meta_bak = vault_dir.join(format!(".{name}.{pid}.meta.bak"));
        let had_meta = meta_dst.exists();

        if let Err(err) = write_private_file_synced(&bin_tmp, &wrapped)
            .and_then(|()| write_private_file_synced(&meta_tmp, &meta_bytes))
        {
            let _ = fs::remove_file(&bin_tmp);
            let _ = fs::remove_file(&meta_tmp);
            cleanup_staged_tmps(&staged);
            return Err(err);
        }

        staged.push(StagedEntry {
            name: name.clone(),
            bin_tmp,
            meta_tmp,
            bin_dst,
            meta_dst,
            bin_bak,
            meta_bak,
            had_meta,
            bin_backed_up: false,
            meta_backed_up: false,
            renamed: false,
        });

        #[cfg(feature = "test-seams")]
        {
            if let Err(err) = trigger_fault(hook, FaultPoint::RepinDuringStage, name, idx) {
                cleanup_staged_tmps(&staged);
                return Err(err);
            }
        }
        #[cfg(not(feature = "test-seams"))]
        {
            let _ = idx;
        }
    }

    // Step 4: Re-read and verify decryption of EVERY staged .bin.tmp under verify_pin.
    for item in &staged {
        let verify_res = (|| -> Result<(), CoreError> {
            let wrapped = fs::read(&item.bin_tmp)?;
            if wrapped.is_empty() {
                return Err(CoreError::Io("staged file is empty".into()));
            }
            let unwrapped = outer.unwrap(&wrapped)?;
            let _ = decrypt_v4_record(&unwrapped, &item.name, verify_pin)?;
            Ok(())
        })();
        if let Err(err) = verify_res {
            cleanup_staged_tmps(&staged);
            return Err(err);
        }
    }

    // Step 5a: Move existing targets to .bak before placing new targets.
    for item in &mut staged {
        let bak_res = (|| -> Result<(), CoreError> {
            fs::rename(&item.bin_dst, &item.bin_bak)?;
            item.bin_backed_up = true;
            if item.had_meta {
                fs::rename(&item.meta_dst, &item.meta_bak)?;
                item.meta_backed_up = true;
            }
            Ok(())
        })();
        if let Err(err) = bak_res {
            rollback_backups(&mut staged);
            let _ = sync_dir(vault_dir);
            return Err(err);
        }
    }

    // Step 5b: Commit renames from .tmp to final destinations, rolling back all on error.
    for idx in 0..staged.len() {
        let name = staged[idx].name.clone();
        let rename_res = (|| -> Result<(), CoreError> {
            fs::rename(&staged[idx].bin_tmp, &staged[idx].bin_dst)?;
            staged[idx].renamed = true;
            fs::rename(&staged[idx].meta_tmp, &staged[idx].meta_dst)?;
            #[cfg(feature = "test-seams")]
            {
                trigger_fault(hook, FaultPoint::RepinMidRename, &name, idx)?;
            }
            #[cfg(not(feature = "test-seams"))]
            {
                let _ = &name;
            }
            Ok(())
        })();
        if let Err(err) = rename_res {
            rollback_backups(&mut staged);
            let _ = sync_dir(vault_dir);
            return Err(err);
        }
    }

    // Step 6: Remove backup files and fsync vault directory.
    for item in &staged {
        let _ = fs::remove_file(&item.bin_bak);
        if item.had_meta {
            let _ = fs::remove_file(&item.meta_bak);
        }
    }
    sync_dir(vault_dir)?;
    Ok(())
}

fn repin_all_inner(
    vault_dir: &Path,
    old_pin: &PinBuffer,
    new_pin: &PinBuffer,
    outer: &dyn OuterLayer,
    #[cfg(feature = "test-seams")] hook: &dyn FaultHook,
) -> Result<usize, CoreError> {
    if has_stale_backups(vault_dir)? {
        return Err(CoreError::Io(
            "stale backup files (.*.bak) exist in vault directory; inspect and recover before retrying"
                .into(),
        ));
    }
    let entries = MetaStore::list_entries(vault_dir)?;
    if entries.is_empty() {
        return Err(CoreError::NotFound(
            "nothing stored yet: pin-vault add <name>".into(),
        ));
    }

    let mut decrypted = Vec::with_capacity(entries.len());
    for entry in &entries {
        let rec = decrypt_entry_record(vault_dir, &entry.name, old_pin, outer)?;
        decrypted.push((entry.name.clone(), rec));
    }

    atomic_batch_rewrite(
        vault_dir,
        &decrypted,
        new_pin,
        outer,
        #[cfg(feature = "test-seams")]
        hook,
    )?;
    Ok(decrypted.len())
}

/// Atomically re-encrypt every entry in `vault_dir` from `old_pin` to `new_pin` as `pin-vault4`.
pub fn repin_all(
    vault_dir: &Path,
    old_pin: &PinBuffer,
    new_pin: &PinBuffer,
    outer: &dyn OuterLayer,
) -> Result<usize, CoreError> {
    #[cfg(feature = "test-seams")]
    {
        repin_all_inner(vault_dir, old_pin, new_pin, outer, &EnvFaultHook)
    }
    #[cfg(not(feature = "test-seams"))]
    {
        repin_all_inner(vault_dir, old_pin, new_pin, outer)
    }
}

#[cfg(feature = "test-seams")]
pub fn repin_all_with_fault(
    vault_dir: &Path,
    old_pin: &PinBuffer,
    new_pin: &PinBuffer,
    outer: &dyn OuterLayer,
    hook: &dyn FaultHook,
) -> Result<usize, CoreError> {
    repin_all_inner(vault_dir, old_pin, new_pin, outer, hook)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "test-seams")]
    use crate::error::ExitCode;
    #[cfg(feature = "test-seams")]
    use zeroize::Zeroizing;

    #[cfg(feature = "test-seams")]
    struct PassThroughOuter;

    #[cfg(feature = "test-seams")]
    impl OuterLayer for PassThroughOuter {
        fn wrap(&self, data: &[u8]) -> Result<Vec<u8>, CoreError> {
            Ok(data.to_vec())
        }

        fn unwrap(&self, data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
            Ok(Zeroizing::new(data.to_vec()))
        }

        fn layer_name(&self) -> &'static str {
            "pass-through-test"
        }
    }

    fn temp_vault(label: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "pv-stor-{label}-{}-{nanos}",
            std::process::id()
        ));
        ensure_vault_dir(&dir).unwrap();
        dir
    }

    #[cfg(feature = "test-seams")]
    fn has_temp_files(dir: &Path) -> bool {
        fs::read_dir(dir).unwrap().any(|entry| {
            entry
                .ok()
                .and_then(|e| e.file_name().into_string().ok())
                .is_some_and(|n| n.ends_with(".tmp") || n.ends_with(".bak"))
        })
    }

    #[cfg(feature = "test-seams")]
    struct FailAt(FaultPoint, usize);

    #[cfg(feature = "test-seams")]
    impl FaultHook for FailAt {
        fn on_point(&self, point: FaultPoint, _entry: &str, index: usize) -> Result<(), CoreError> {
            if point == self.0 && index == self.1 {
                Err(CoreError::Io("simulated disk failure".into()))
            } else {
                Ok(())
            }
        }
    }

    #[cfg(feature = "test-seams")]
    #[test]
    fn atomic_store_remove_repin_and_migrate_with_fault_injection() {
        let dir = temp_vault("atomic");
        let outer = PassThroughOuter;
        let pin1 = PinBuffer::from_string("pin-alpha-1".to_string());
        let pin2 = PinBuffer::from_string("pin-beta-2".to_string());

        let s1 = SecretBytes::new(b"token-one".to_vec()).unwrap();
        let m1 = EntryMetadata::new_v2(
            true,
            Some("token".into()),
            Some("First entry".into()),
            vec!["ci".into()],
            None,
            None,
        )
        .unwrap();
        encrypt_and_store_entry(
            &dir,
            "first",
            &pin1,
            &["/bin/cat".into()],
            &s1,
            "note one",
            &m1,
            &outer,
        )
        .unwrap();

        assert_eq!(
            MetaStore::read_entry_meta(&dir, "first")
                .unwrap()
                .receiver_command
                .as_deref(),
            Some("/bin/cat")
        );

        // Permissions check on Unix.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
                0o700
            );
            assert_eq!(
                fs::metadata(dir.join("first.bin")).unwrap().permissions().mode() & 0o777,
                0o600
            );
            assert_eq!(
                fs::metadata(dir.join("first.meta")).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }

        // Remaining store fault points leave existing entry intact and clean up temps.
        let new_meta = EntryMetadata::new_v2(false, None, None, vec![], None, None).unwrap();
        for pt in [
            FaultPoint::StoreAfterBinWrite,
            FaultPoint::StoreAfterMetaWrite,
            FaultPoint::StoreBeforeRename,
        ] {
            let hook = FailAt(pt, 0);
            assert!(store_entry_with_fault(&dir, "first", b"corrupt", &new_meta, &hook).is_err());
            let rec = decrypt_entry(&dir, "first", &pin1, &outer).unwrap();
            assert_eq!(rec.secret.as_bytes(), b"token-one");
            let meta_read = MetaStore::read_entry_meta(&dir, "first").unwrap();
            assert_eq!(meta_read.kind.as_deref(), Some("token"));
            assert!(!has_temp_files(&dir));
        }

        // Add a second pin-vault4 entry to test multi-entry repin and rollback.
        let second_meta = EntryMetadata::new_v2(true, None, None, vec![], None, None).unwrap();
        let second_secret = SecretBytes::new(b"second-secret".to_vec()).unwrap();
        encrypt_and_store_entry(
            &dir,
            "second",
            &pin1,
            &["/usr/bin/env".into(), "cat".into()],
            &second_secret,
            "second note",
            &second_meta,
            &outer,
        )
        .unwrap();

        // Fault during repin staging leaves entries on pin1 and removes temps.
        let repin_stage_hook = FailAt(FaultPoint::RepinDuringStage, 0);
        assert!(repin_all_with_fault(&dir, &pin1, &pin2, &outer, &repin_stage_hook).is_err());
        assert_eq!(
            decrypt_entry(&dir, "first", &pin1, &outer)
                .unwrap()
                .secret
                .as_bytes(),
            b"token-one"
        );
        assert!(!has_temp_files(&dir));

        // Fault mid-rename during repin rolls back all entries to pin1.
        let repin_hook = FailAt(FaultPoint::RepinMidRename, 0);
        assert!(repin_all_with_fault(&dir, &pin1, &pin2, &outer, &repin_hook).is_err());
        assert_eq!(
            decrypt_entry(&dir, "first", &pin1, &outer)
                .unwrap()
                .secret
                .as_bytes(),
            b"token-one"
        );
        assert_eq!(
            decrypt_entry(&dir, "second", &pin1, &outer)
                .unwrap()
                .secret
                .as_bytes(),
            b"second-secret"
        );
        assert!(decrypt_entry(&dir, "first", &pin2, &outer).is_err());

        // Successful repin transitions all entries to pin2.
        let repinned = repin_all(&dir, &pin1, &pin2, &outer).unwrap();
        assert_eq!(repinned, 2);
        assert_eq!(
            decrypt_entry(&dir, "first", &pin2, &outer)
                .unwrap()
                .secret
                .as_bytes(),
            b"token-one"
        );
        assert_eq!(
            decrypt_entry(&dir, "second", &pin2, &outer)
                .unwrap()
                .secret
                .as_bytes(),
            b"second-secret"
        );
        assert!(decrypt_entry(&dir, "first", &pin1, &outer).is_err());
        assert_eq!(
            MetaStore::read_entry_meta(&dir, "first")
                .unwrap()
                .receiver_command
                .as_deref(),
            Some("/bin/cat")
        );
        assert_eq!(
            MetaStore::read_entry_meta(&dir, "second")
                .unwrap()
                .receiver_command
                .as_deref(),
            Some("/usr/bin/env cat")
        );

        // Remove fails with wrong PIN without deleting files.
        assert_eq!(
            remove_entry(&dir, "first", &pin1, &outer)
                .unwrap_err()
                .exit_code(),
            ExitCode::AuthFailed
        );
        assert!(dir.join("first.bin").exists());

        // Remove succeeds with valid PIN.
        remove_entry(&dir, "first", &pin2, &outer).unwrap();
        assert!(!dir.join("first.bin").exists());
        assert!(!dir.join("first.meta").exists());

        // Stale .bak file aborts batch operations.
        fs::write(dir.join(".second.1.bin.bak"), b"stale").unwrap();
        assert_eq!(
            repin_all(&dir, &pin2, &pin1, &outer)
                .unwrap_err()
                .exit_code(),
            ExitCode::ExecutionOrIo
        );

        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(not(feature = "test-seams"))]
    #[test]
    fn non_test_seams_storage_smoke() {
        let dir = temp_vault("prod-smoke");
        let meta = EntryMetadata::new_v2(false, None, None, vec![], None, None).unwrap();
        store_entry(&dir, "item", b"opaque", &meta).unwrap();
        assert!(dir.join("item.bin").is_file());
        assert!(dir.join("item.meta").is_file());
        let _ = fs::remove_dir_all(dir);
    }
}
