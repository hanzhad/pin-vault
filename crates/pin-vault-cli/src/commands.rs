use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{self, IsTerminal, Write};
use std::path::Path;

use pin_vault_core::crypto::validate_note;
use pin_vault_core::delivery::{
    deliver_plan, plan_entry_delivery, tokenize_receiver, validate_receiver_argv, DeliveryEvent,
    DeliveryFilter, DeliveryOptions, SkipReason,
};
use pin_vault_core::meta::{
    DeliveryPayloadMode, EntryFormat, SecretBinding, SecretMetadata, VaultEntryInfo,
    DEFAULT_SECRET_KEY,
};
use pin_vault_core::model::{
    DecryptedRecord as ModelDecryptedRecord, DeleteSecretPolicy,
    ReceiverSpec as ModelReceiverSpec, SecretItem,
};
use pin_vault_core::paths::resolve_vault_dir;
use pin_vault_core::storage::{
    decrypt_entry_record, delete_secret, encrypt_and_store_record, repin_all,
};
use pin_vault_core::{
    validate_receivers, CoreError, DefaultOuterLayer, EntryMetadata, ExitCode, MetaStore,
    OuterLayer, PinBuffer, ReceiverSpec,
};
use serde_json::json;
use zeroize::Zeroizing;

use crate::cli::{
    usage_text, AddArgs, CliError, CommandKind, FieldPatch, GetArgs, GuiArgs, ListArgs, RemoveArgs,
    RepinArgs, UnlockArgs, UpdateArgs, UpdatePart,
};
use crate::gui_lookup::{launch_gui, prompt_pin_via_gui, resolve_gui_binary};
use crate::io_seams::{AltScreenGuard, IoContext};

pub fn dispatch(cmd: CommandKind) -> Result<(), CliError> {
    match cmd {
        CommandKind::Help => {
            let mut out = io::stdout().lock();
            out.write_all(usage_text().as_bytes())
                .map_err(|e| CliError::from_core(CoreError::Io(e.to_string())))?;
            out.flush()
                .map_err(|e| CliError::from_core(CoreError::Io(e.to_string())))?;
            Ok(())
        }
        CommandKind::List(args) => cmd_list(args),
        CommandKind::Add(args) => cmd_add(args),
        CommandKind::Get(args) => cmd_get(args),
        CommandKind::Update(args) => cmd_update(args),
        CommandKind::Remove(args) => cmd_remove(args),
        CommandKind::Unlock(args) => cmd_unlock(args),
        CommandKind::Repin(args) => cmd_repin(args),
        CommandKind::Gui(args) => cmd_gui(args),
    }
}

fn write_json_line(value: &serde_json::Value) -> Result<(), CliError> {
    let mut out = io::stdout().lock();
    serde_json::to_writer(&mut out, value)
        .map_err(|e| CliError::from_core(CoreError::Io(e.to_string())))?;
    out.write_all(b"\n")
        .map_err(|e| CliError::from_core(CoreError::Io(e.to_string())))?;
    out.flush()
        .map_err(|e| CliError::from_core(CoreError::Io(e.to_string())))?;
    Ok(())
}

fn build_sorted_links(meta: &EntryMetadata) -> Vec<serde_json::Value> {
    let mut pairs: Vec<(&str, &str)> = Vec::new();
    for recv in &meta.receivers {
        match &recv.binding {
            SecretBinding::All => {
                for secret in &meta.secrets {
                    pairs.push((secret.key.as_str(), recv.target.as_str()));
                }
            }
            SecretBinding::Keys(keys) => {
                for key in keys {
                    pairs.push((key.as_str(), recv.target.as_str()));
                }
            }
        }
    }
    pairs.sort_unstable();
    pairs.dedup();
    pairs
        .into_iter()
        .map(|(secret_key, receiver_target)| {
            json!({
                "secret_key": secret_key,
                "receiver_target": receiver_target,
            })
        })
        .collect()
}

fn cmd_list(args: ListArgs) -> Result<(), CliError> {
    let vault_dir = resolve_vault_dir(args.wsl_distro.as_deref())?;
    let vault_exists = vault_dir.is_dir();
    let all_entries = MetaStore::list_entries(&vault_dir)?;

    let filtered: Vec<VaultEntryInfo> = all_entries
        .iter()
        .filter(|entry| {
            let name_ok = args.names.is_empty() || args.names.iter().any(|n| n == &entry.name);
            let tag_ok = args.tags.is_empty() || args.tags.iter().any(|t| entry.matches_tag(t));
            let kind_ok = match args.kind {
                Some(ref k) => entry.kind.as_deref() == Some(k.as_str()),
                None => true,
            };
            name_ok && tag_ok && kind_ok
        })
        .cloned()
        .collect();

    let is_detailed = args.detailed
        || !args.names.is_empty()
        || !args.tags.is_empty()
        || args.kind.is_some();

    if args.json {
        if is_detailed {
            let detailed: Vec<serde_json::Value> = filtered
                .iter()
                .map(|entry| {
                    let meta = MetaStore::read_entry_meta(&vault_dir, &entry.name);
                    let mut obj = serde_json::to_value(entry).unwrap_or_else(|_| json!({}));
                    if let Some(map) = obj.as_object_mut() {
                        match meta {
                            Some(m) => {
                                let links = build_sorted_links(&m);
                                map.insert("secrets".to_string(), json!(m.secrets));
                                map.insert("attributes".to_string(), json!(m.attributes));
                                map.insert("links".to_string(), json!(links));
                            }
                            None => {
                                map.insert("secrets".to_string(), json!([]));
                                map.insert("attributes".to_string(), json!({}));
                                map.insert("links".to_string(), json!([]));
                            }
                        }
                    }
                    obj
                })
                .collect();
            return write_json_line(&json!({
                "version": 3,
                "vault_exists": vault_exists,
                "entry_count": detailed.len(),
                "entries": detailed,
            }));
        }
        let compact: Vec<serde_json::Value> = filtered
            .iter()
            .map(|entry| {
                let meta = MetaStore::read_entry_meta(&vault_dir, &entry.name);
                json!({
                    "name": entry.name,
                    "description": entry.description,
                    "secret_count": meta.as_ref().map(|m| m.secrets.len()),
                    "receiver_count": meta.as_ref().map(|m| m.receivers.len()),
                    "deliverable": meta.as_ref().map(|m| !m.receivers.is_empty()),
                })
            })
            .collect();
        return write_json_line(&json!({
            "version": 3,
            "vault_exists": vault_exists,
            "entry_count": compact.len(),
            "entries": compact,
        }));
    }

    if filtered.is_empty() {
        if all_entries.is_empty() {
            println!("nothing stored yet: pin-vault add <name>");
        } else {
            println!("no matching entries");
        }
        return Ok(());
    }

    if !is_detailed {
        println!("{:<24} DESCRIPTION", "NAME");
        for entry in filtered {
            let desc = entry.description.as_deref().unwrap_or("-");
            println!("{:<24} {}", entry.name, desc);
        }
        return Ok(());
    }

    println!(
        "{:<24} {:<12} {:<18} {:<8} {:<16} DESCRIPTION",
        "NAME", "KIND", "TAGS", "RECV", "TARGET"
    );
    for entry in filtered {
        let kind = entry.kind.as_deref().unwrap_or("-");
        let tags = if entry.tags.is_empty() {
            "-".to_string()
        } else {
            entry.tags.join(",")
        };
        let recv = match entry.receiver_present {
            Some(true) => "yes",
            Some(false) => "no",
            None => "unknown",
        };
        let target = entry.receiver_target.as_deref().unwrap_or("-");
        let desc = entry.description.as_deref().unwrap_or("-");
        println!(
            "{:<24} {:<12} {:<18} {:<8} {:<16} {}",
            entry.name, kind, tags, recv, target, desc
        );
        if let Some(meta) = MetaStore::read_entry_meta(&vault_dir, &entry.name) {
            for secret in &meta.secrets {
                if !secret.attributes.is_empty() {
                    let pairs: Vec<String> = secret
                        .attributes
                        .iter()
                        .map(|(k, v)| format!("{k}={v}"))
                        .collect();
                    println!("  secret [{}]: {}", secret.key, pairs.join(" "));
                }
            }
        }
        if entry.receivers.len() > 1 {
            for r in &entry.receivers {
                if r.tags.is_empty() {
                    println!("  receiver [{}]: {}", r.target, r.command);
                } else {
                    println!(
                        "  receiver [{}] ({}): {}",
                        r.target,
                        r.tags.join(","),
                        r.command
                    );
                }
            }
        } else if let Some(ref cmd) = entry.receiver_command {
            if !cmd.is_empty() {
                println!("  receiver: {cmd}");
            }
        }
    }
    Ok(())
}

fn verify_pin_any_record(
    vault_dir: &Path,
    names: &[String],
    pin: &PinBuffer,
    outer: &dyn OuterLayer,
) -> Result<(String, ModelDecryptedRecord), CoreError> {
    if names.is_empty() {
        return Err(CoreError::NotFound(
            "nothing stored yet: pin-vault add <name>".into(),
        ));
    }
    let mut last_outer_err: Option<CoreError> = None;
    for name in names {
        match decrypt_entry_record(vault_dir, name, pin, outer) {
            Ok(rec) => return Ok((name.clone(), rec)),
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

fn need_pin(
    io: &mut IoContext,
    vault_dir: &Path,
    names: &[String],
    outer: &dyn OuterLayer,
) -> Result<(PinBuffer, String, ModelDecryptedRecord), CliError> {
    for attempt in 1..=3 {
        let pin = io.ask_pin("PIN: ")?;
        match verify_pin_any_record(vault_dir, names, &pin, outer) {
            Ok((matched_name, record)) => return Ok((pin, matched_name, record)),
            Err(err @ CoreError::OuterLayer(_)) => return Err(err.into()),
            Err(err @ CoreError::Io(_)) => return Err(err.into()),
            Err(_) => {
                if attempt < 3 {
                    eprintln!(
                        "  wrong PIN, or the file was changed. {} left.",
                        3 - attempt
                    );
                }
            }
        }
    }

    Err(CliError::from_core(CoreError::AuthFailed(format!(
        "three wrong PINs, closing. Nothing was touched. If the PIN is right the file is damaged or came from another machine: remove {}/<name>.bin and add it again",
        vault_dir.display()
    ))))
}

fn map_new_pin_err(err: CoreError) -> CliError {
    match err {
        CoreError::AuthFailed(_) => CliError::usage("no PIN given"),
        other => CliError::from_core(other),
    }
}

fn ask_new_pin(io: &mut IoContext, first_prompt: &str) -> Result<PinBuffer, CliError> {
    let pin = io.ask_pin(first_prompt).map_err(map_new_pin_err)?;
    let again = io.ask_pin("PIN again: ").map_err(map_new_pin_err)?;

    if pin != again {
        return Err(CliError::usage(
            "the two PINs differ: nothing stored, run it again",
        ));
    }
    if pin.char_count()? < 6 {
        return Err(CliError::usage(
            "a PIN is at least 6 characters: nothing stored, run it again",
        ));
    }
    Ok(pin)
}

fn ensure_entry_exists(vault_dir: &Path, name: &str) -> Result<(), CliError> {
    if !vault_dir.join(format!("{name}.bin")).is_file() {
        return Err(CliError::from_core(CoreError::NotFound(format!(
            "nothing stored as {name}: pin-vault list shows the names"
        ))));
    }
    Ok(())
}

fn to_model_receiver(
    spec: &ReceiverSpec,
    binding: SecretBinding,
    payload_mode: DeliveryPayloadMode,
) -> ModelReceiverSpec {
    ModelReceiverSpec {
        target: spec.target.clone(),
        argv: spec.argv.clone(),
        tags: spec.tags.clone(),
        binding,
        payload_mode,
    }
}

fn find_receiver_mut<'a>(
    receivers: &'a mut [ModelReceiverSpec],
    target: &str,
    entry_name: &str,
) -> Result<&'a mut ModelReceiverSpec, CliError> {
    if receivers.iter().any(|r| r.target.is_empty())
        && !receivers.iter().any(|r| r.target == target)
    {
        return Err(CliError::usage(
            "unnamed legacy receiver: assign a name with --receiver-target <name> first",
        ));
    }
    receivers
        .iter_mut()
        .find(|r| r.target == target)
        .ok_or_else(|| CliError::usage(format!("no receiver target {target} in {entry_name}")))
}

fn default_binding_key(secrets: &[SecretItem], explicit: Option<&str>) -> String {
    if let Some(k) = explicit {
        return k.to_string();
    }
    if secrets.iter().any(|s| s.key == DEFAULT_SECRET_KEY) {
        return DEFAULT_SECRET_KEY.to_string();
    }
    secrets
        .first()
        .map(|s| s.key.clone())
        .unwrap_or_else(|| DEFAULT_SECRET_KEY.to_string())
}

fn cmd_add(args: AddArgs) -> Result<(), CliError> {
    let vault_dir = resolve_vault_dir(args.wsl_distro.as_deref())?;
    if vault_dir.join(format!("{}.bin", args.name)).exists() {
        return Err(CliError::usage(format!(
            "{} is already stored: pin-vault update {} changes one part of it, pin-vault remove {} deletes it",
            args.name, args.name, args.name
        )));
    }

    let mut io = IoContext::from_env()?;
    let outer = DefaultOuterLayer;
    let existing = MetaStore::list_entries(&vault_dir)?;

    let pin = if existing.is_empty() {
        ask_new_pin(
            &mut io,
            "new PIN (6 characters at least; a few words beat digits): ",
        )?
    } else {
        let names: Vec<String> = existing.into_iter().map(|e| e.name).collect();
        need_pin(&mut io, &vault_dir, &names, &outer)?.0
    };

    let receivers = match args.receivers {
        Some(list) => list,
        None => {
            let line = io.ask_visible_line("receiver command, full path (empty for none): ")?;
            let argv = tokenize_receiver(&line)?;
            validate_receiver_argv(&argv)?;
            if argv.is_empty() {
                Vec::new()
            } else {
                vec![ReceiverSpec::new(
                    args.receiver_target.clone().unwrap_or_default(),
                    argv,
                    args.receiver_tags,
                )?]
            }
        }
    };
    validate_receivers(&receivers)?;

    let note = match args.note {
        Some(n) => n,
        None => {
            let line = io.ask_visible_line("note, one line (empty for none): ")?;
            validate_note(&line)?;
            line
        }
    };

    let secret = if args.from_stdin {
        io.read_stdin_secret()?
    } else {
        io.ask_hidden_token("token (hidden): ")?
    };

    let has_explicit_key = args.secret_key.is_some();
    let secret_key = args
        .secret_key
        .unwrap_or_else(|| DEFAULT_SECRET_KEY.to_string());
    let payload_mode = args.delivery_format.unwrap_or(DeliveryPayloadMode::Auto);
    let model_receivers: Vec<ModelReceiverSpec> = receivers
        .iter()
        .map(|r| {
            to_model_receiver(
                r,
                SecretBinding::Keys(vec![secret_key.clone()]),
                payload_mode,
            )
        })
        .collect();
    let record = ModelDecryptedRecord {
        format: EntryFormat::PinVault4,
        secrets: vec![SecretItem {
            key: secret_key,
            value: secret,
            note: Zeroizing::new(String::new()),
        }],
        receivers: model_receivers,
        note: Zeroizing::new(note),
    };
    let mut meta = EntryMetadata::new_v2(
        !record.receivers.is_empty(),
        args.kind,
        args.description,
        args.tags,
        args.expects,
        args.receiver_target,
    )?;
    if has_explicit_key {
        meta.secrets.push(SecretMetadata {
            key: record.secrets[0].key.clone(),
            kind: None,
            description: None,
            tags: Vec::new(),
            expects: None,
            attributes: args.attributes,
        });
    } else {
        meta.attributes = args.attributes;
    }

    encrypt_and_store_record(&vault_dir, &args.name, &pin, &record, &meta, &outer)?;
    println!("✓ stored {}", args.name);
    Ok(())
}

fn cmd_get(args: GetArgs) -> Result<(), CliError> {
    let vault_dir = resolve_vault_dir(args.wsl_distro.as_deref())?;
    let mut io = IoContext::from_env()?;
    let outer = DefaultOuterLayer;

    let name = match args.name {
        Some(n) => n,
        None => {
            let names: Vec<String> = MetaStore::list_entries(&vault_dir)?
                .into_iter()
                .map(|e| e.name)
                .collect();
            io.pick_entry(&names)?
        }
    };
    ensure_entry_exists(&vault_dir, &name)?;

    let (_pin, _matched, rec) = need_pin(&mut io, &vault_dir, std::slice::from_ref(&name), &outer)?;
    let secret_item = match args.secret_key.as_deref() {
        Some(key) => rec.secret_by_key(key).ok_or_else(|| {
            CliError::from_core(CoreError::NotFound(format!("no secret key {key} in {name}")))
        })?,
        None => rec
            .secret_by_key(DEFAULT_SECRET_KEY)
            .or_else(|| rec.secrets.first())
            .ok_or_else(|| {
                CliError::from_core(CoreError::NotFound(format!("no secrets stored in {name}")))
            })?,
    };

    if io::stdout().is_terminal() {
        let _alt = AltScreenGuard::enter();
        {
            let mut out = io::stdout().lock();
            out.write_all(secret_item.value.as_bytes())
                .map_err(|e| CliError::from_core(CoreError::Io(e.to_string())))?;
            out.write_all(b"\n")
                .map_err(|e| CliError::from_core(CoreError::Io(e.to_string())))?;
            if !rec.note.is_empty() {
                out.write_all(rec.note.as_bytes())
                    .map_err(|e| CliError::from_core(CoreError::Io(e.to_string())))?;
                out.write_all(b"\n")
                    .map_err(|e| CliError::from_core(CoreError::Io(e.to_string())))?;
            }
            out.write_all(b"(enter to clear) ")
                .map_err(|e| CliError::from_core(CoreError::Io(e.to_string())))?;
            out.flush()
                .map_err(|e| CliError::from_core(CoreError::Io(e.to_string())))?;
        }
        io.wait_for_enter();
    } else {
        if !rec.note.is_empty() {
            let mut err = io::stderr().lock();
            err.write_all(rec.note.as_bytes())
                .map_err(|e| CliError::from_core(CoreError::Io(e.to_string())))?;
            err.write_all(b"\n")
                .map_err(|e| CliError::from_core(CoreError::Io(e.to_string())))?;
            err.flush()
                .map_err(|e| CliError::from_core(CoreError::Io(e.to_string())))?;
        }
        let mut out = io::stdout().lock();
        out.write_all(secret_item.value.as_bytes())
            .map_err(|e| CliError::from_core(CoreError::Io(e.to_string())))?;
        out.flush()
            .map_err(|e| CliError::from_core(CoreError::Io(e.to_string())))?;
    }
    Ok(())
}

fn apply_field_patch(current: Option<String>, patch: FieldPatch) -> Option<String> {
    match patch {
        FieldPatch::Keep => current,
        FieldPatch::Clear => None,
        FieldPatch::Set(v) => Some(v),
    }
}

fn cmd_update(args: UpdateArgs) -> Result<(), CliError> {
    let vault_dir = resolve_vault_dir(args.wsl_distro.as_deref())?;
    let mut io = IoContext::from_env()?;
    let outer = DefaultOuterLayer;

    let name = match args.name {
        Some(n) => n,
        None => {
            let names: Vec<String> = MetaStore::list_entries(&vault_dir)?
                .into_iter()
                .map(|e| e.name)
                .collect();
            io.pick_entry(&names)?
        }
    };
    ensure_entry_exists(&vault_dir, &name)?;

    let has_meta_patch = args.kind != FieldPatch::Keep
        || args.description != FieldPatch::Keep
        || args.tags.is_some()
        || args.expects != FieldPatch::Keep
        || args.receiver_target != FieldPatch::Keep
        || !args.attributes.is_empty()
        || args.delivery_format.is_some()
        || !args.links.is_empty()
        || !args.unlinks.is_empty()
        || !args.link_all.is_empty()
        || args.remove_secret.is_some();

    let part = match args.part {
        Some(p) => Some(p),
        None if has_meta_patch => None,
        None => Some(io.pick_update_part()?),
    };

    let (pin, _matched, rec) =
        need_pin(&mut io, &vault_dir, std::slice::from_ref(&name), &outer)?;

    let existing_meta = MetaStore::read_entry_meta(&vault_dir, &name);
    let (cur_kind, cur_desc, cur_tags, cur_expects, cur_target, mut cur_attrs, mut cur_secrets) =
        match existing_meta {
            Some(m) => (
                m.kind,
                m.description,
                m.tags,
                m.expects,
                m.receiver_target,
                m.attributes,
                m.secrets,
            ),
            None => (
                None,
                None,
                Vec::new(),
                None,
                None,
                BTreeMap::new(),
                Vec::new(),
            ),
        };

    let mut final_receivers = rec.receivers;
    if final_receivers.len() == 1 && final_receivers[0].target.is_empty() {
        if let Some(ref rt) = cur_target {
            if matches!(
                part,
                Some(UpdatePart::AddReceiver | UpdatePart::RemoveReceiver)
            ) {
                final_receivers[0].target = rt.clone();
            }
        }
    }
    let mut final_secrets = rec.secrets;
    let mut final_note = rec.note.as_str().to_string();

    if let Some(selected_part) = part {
        match selected_part {
            UpdatePart::Token => {
                let new_secret = if args.from_stdin {
                    io.read_stdin_secret()?
                } else {
                    io.ask_hidden_token("token (hidden): ")?
                };
                let target_key = args
                    .secret_key
                    .clone()
                    .unwrap_or_else(|| default_binding_key(&final_secrets, None));
                if let Some(existing) = final_secrets.iter_mut().find(|s| s.key == target_key) {
                    existing.value = new_secret;
                } else {
                    final_secrets.push(SecretItem {
                        key: target_key,
                        value: new_secret,
                        note: Zeroizing::new(String::new()),
                    });
                }
            }
            UpdatePart::Receiver => {
                let argv = if let Some(argv) = args.receiver_argv {
                    argv
                } else {
                    let current = final_receivers
                        .first()
                        .map(|r| r.argv.join(" "))
                        .unwrap_or_else(|| "none".to_string());
                    eprintln!("current receiver: {current}");
                    let line = io.ask_visible_line(
                        "new receiver command, full path (empty for none): ",
                    )?;
                    let argv = tokenize_receiver(&line)?;
                    validate_receiver_argv(&argv)?;
                    argv
                };
                if argv.is_empty() {
                    final_receivers.clear();
                } else {
                    let target = match &args.receiver_target {
                        FieldPatch::Set(t) => t.clone(),
                        FieldPatch::Clear => String::new(),
                        FieldPatch::Keep => cur_target.clone().unwrap_or_default(),
                    };
                    let spec = ReceiverSpec::new(target, argv, args.receiver_tags)?;
                    let key = default_binding_key(&final_secrets, args.secret_key.as_deref());
                    let mode = args.delivery_format.unwrap_or(DeliveryPayloadMode::Auto);
                    final_receivers =
                        vec![to_model_receiver(&spec, SecretBinding::Keys(vec![key]), mode)];
                }
            }
            UpdatePart::AddReceiver => {
                let spec = args
                    .add_receiver
                    .ok_or_else(|| CliError::usage("--add-receiver requires a receiver command"))?;
                let key = default_binding_key(&final_secrets, args.secret_key.as_deref());
                let mode = args.delivery_format.unwrap_or(DeliveryPayloadMode::Auto);
                final_receivers.push(to_model_receiver(
                    &spec,
                    SecretBinding::Keys(vec![key]),
                    mode,
                ));
            }
            UpdatePart::RemoveReceiver => {
                let target = args
                    .remove_receiver_target
                    .ok_or_else(|| CliError::usage("--remove-receiver requires a target"))?;
                let before = final_receivers.len();
                final_receivers.retain(|r| r.target != target);
                if final_receivers.len() == before {
                    return Err(CliError::from_core(CoreError::NotFound(format!(
                        "no receiver target {target} in {name}"
                    ))));
                }
            }
            UpdatePart::Note => {
                if let Some(n) = args.note {
                    final_note = n;
                } else {
                    let line = io.ask_visible_line("new note, one line (empty for none): ")?;
                    validate_note(&line)?;
                    final_note = line;
                }
            }
        }
    } else if final_receivers.len() == 1 {
        match &args.receiver_target {
            FieldPatch::Clear => final_receivers[0].target.clear(),
            FieldPatch::Set(t) => final_receivers[0].target = t.clone(),
            FieldPatch::Keep => {}
        }
    }

    if !args.attributes.is_empty() {
        if let Some(ref target_key) = args.secret_key {
            if !final_secrets.iter().any(|s| s.key == *target_key) {
                return Err(CliError::from_core(CoreError::NotFound(format!(
                    "no secret key {target_key} in {name}"
                ))));
            }
            if let Some(sec) = cur_secrets.iter_mut().find(|s| s.key == *target_key) {
                for (k, v) in args.attributes {
                    sec.attributes.insert(k, v);
                }
            } else {
                cur_secrets.push(SecretMetadata {
                    key: target_key.clone(),
                    kind: None,
                    description: None,
                    tags: Vec::new(),
                    expects: None,
                    attributes: args.attributes,
                });
            }
        } else {
            for (k, v) in args.attributes {
                cur_attrs.insert(k, v);
            }
        }
    }

    if let Some(fmt) = args.delivery_format {
        if let FieldPatch::Set(ref target) = args.receiver_target {
            let recv = final_receivers
                .iter_mut()
                .find(|r| r.target == *target)
                .ok_or_else(|| {
                    CliError::usage(format!("no receiver target {target} in {name}"))
                })?;
            recv.payload_mode = fmt;
        } else {
            for recv in &mut final_receivers {
                recv.payload_mode = fmt;
            }
        }
    }

    for (key, target) in &args.links {
        if !final_secrets.iter().any(|s| s.key == *key) {
            return Err(CliError::usage(format!("secret key not found: {key}")));
        }
        let recv = find_receiver_mut(&mut final_receivers, target, &name)?;
        if let SecretBinding::Keys(ref mut keys) = recv.binding {
            if !keys.iter().any(|k| k == key) {
                keys.push(key.clone());
            }
        }
    }

    for (key, target) in &args.unlinks {
        let recv = find_receiver_mut(&mut final_receivers, target, &name)?;
        match &mut recv.binding {
            SecretBinding::All => {
                let remaining: Vec<String> = final_secrets
                    .iter()
                    .map(|s| s.key.clone())
                    .filter(|k| k != key)
                    .collect();
                if remaining.is_empty() {
                    return Err(CliError::usage("cannot unlink the last secret from receiver"));
                }
                recv.binding = SecretBinding::Keys(remaining);
            }
            SecretBinding::Keys(keys) => {
                keys.retain(|k| k != key);
                if keys.is_empty() {
                    return Err(CliError::usage("cannot unlink the last secret from receiver"));
                }
            }
        }
    }

    for target in &args.link_all {
        let recv = find_receiver_mut(&mut final_receivers, target, &name)?;
        recv.binding = SecretBinding::All;
    }

    let meta_target = match part {
        Some(UpdatePart::AddReceiver) => cur_target,
        Some(UpdatePart::RemoveReceiver) => final_receivers
            .first()
            .filter(|r| !r.target.is_empty())
            .map(|r| r.target.clone()),
        _ => apply_field_patch(cur_target, args.receiver_target),
    };

    let mut new_meta = EntryMetadata::new_v2(
        !final_receivers.is_empty(),
        apply_field_patch(cur_kind, args.kind),
        apply_field_patch(cur_desc, args.description),
        args.tags.unwrap_or(cur_tags),
        apply_field_patch(cur_expects, args.expects),
        meta_target,
    )?;
    new_meta.attributes = cur_attrs;
    new_meta.secrets = cur_secrets;

    let mut record = ModelDecryptedRecord {
        format: EntryFormat::PinVault4,
        secrets: final_secrets,
        receivers: final_receivers,
        note: Zeroizing::new(final_note),
    };

    if let Some(ref key) = args.remove_secret {
        let policy = if args.force {
            DeleteSecretPolicy::CascadeRemoveReceivers
        } else {
            DeleteSecretPolicy::Reject
        };
        delete_secret(&mut record, &mut new_meta, key, policy)?;
    }

    encrypt_and_store_record(&vault_dir, &name, &pin, &record, &new_meta, &outer)?;

    if let Some(selected_part) = part {
        println!("✓ updated the {} of {name}", selected_part.as_str());
    } else {
        println!("✓ updated metadata of {name}");
    }
    Ok(())
}

#[cfg(unix)]
fn sync_dir(dir: &Path) -> Result<(), CliError> {
    std::fs::File::open(dir)
        .and_then(|d| d.sync_all())
        .map_err(|e| CliError::from_core(CoreError::Io(e.to_string())))
}

#[cfg(not(unix))]
fn sync_dir(_dir: &Path) -> Result<(), CliError> {
    Ok(())
}

fn cmd_remove(args: RemoveArgs) -> Result<(), CliError> {
    let vault_dir = resolve_vault_dir(args.wsl_distro.as_deref())?;
    ensure_entry_exists(&vault_dir, &args.name)?;

    let mut io = IoContext::from_env()?;
    let outer = DefaultOuterLayer;
    let (_pin, _matched, _rec) =
        need_pin(&mut io, &vault_dir, std::slice::from_ref(&args.name), &outer)?;
    let bin_path = vault_dir.join(format!("{}.bin", args.name));
    let meta_path = vault_dir.join(format!("{}.meta", args.name));
    std::fs::remove_file(&bin_path).map_err(|e| CliError::from_core(CoreError::Io(e.to_string())))?;
    if meta_path.exists() {
        std::fs::remove_file(&meta_path)
            .map_err(|e| CliError::from_core(CoreError::Io(e.to_string())))?;
    }
    sync_dir(&vault_dir)?;
    println!("✓ removed {}", args.name);
    Ok(())
}

fn resolve_unlock_targets(
    all_entries: &[VaultEntryInfo],
    names: &[String],
    tags: &[String],
) -> Result<Vec<String>, CliError> {
    if names.is_empty() && tags.is_empty() {
        if all_entries.is_empty() {
            return Err(CliError::from_core(CoreError::NotFound(
                "nothing stored yet: pin-vault add <name>".into(),
            )));
        }
        return Ok(all_entries.iter().map(|e| e.name.clone()).collect());
    }

    let by_name: HashMap<&str, &VaultEntryInfo> = all_entries
        .iter()
        .map(|e| (e.name.as_str(), e))
        .collect();

    if !names.is_empty() {
        for name in names {
            if !by_name.contains_key(name.as_str()) {
                return Err(CliError::from_core(CoreError::NotFound(format!(
                    "nothing stored as {name}: pin-vault list shows the names"
                ))));
            }
        }
        let mut seen = HashSet::new();
        let mut selected = Vec::new();
        for name in names {
            if !seen.insert(name.as_str()) {
                continue;
            }
            if tags.is_empty() {
                selected.push(name.clone());
            } else if let Some(info) = by_name.get(name.as_str()) {
                if tags.iter().any(|t| info.matches_tag(t)) {
                    selected.push(name.clone());
                }
            }
        }
        if selected.is_empty() {
            return Err(CliError::from_core(CoreError::NotFound(
                "no entries match the requested names and tags".into(),
            )));
        }
        return Ok(selected);
    }

    let selected: Vec<String> = all_entries
        .iter()
        .filter(|e| tags.iter().any(|t| e.matches_tag(t)))
        .map(|e| e.name.clone())
        .collect();
    if selected.is_empty() {
        return Err(CliError::from_core(CoreError::NotFound(
            "no entries match the requested tags".into(),
        )));
    }
    Ok(selected)
}

fn cmd_unlock(args: UnlockArgs) -> Result<(), CliError> {
    let vault_dir = resolve_vault_dir(args.wsl_distro.as_deref())?;
    let all_entries = MetaStore::list_entries(&vault_dir)?;
    let targets = resolve_unlock_targets(&all_entries, &args.names, &args.tags)?;

    let outer = DefaultOuterLayer;
    let (pin, ok_name, ok_rec) = if args.gui {
        let gui_bin = resolve_gui_binary()?;
        let pin = prompt_pin_via_gui(&gui_bin, targets.len())?;
        let (matched, rec) = verify_pin_any_record(&vault_dir, &targets, &pin, &outer)?;
        (pin, matched, rec)
    } else {
        let mut io = IoContext::from_env()?;
        need_pin(&mut io, &vault_dir, &targets, &outer)?
    };

    let entry_tags_by_name: HashMap<&str, &[String]> = all_entries
        .iter()
        .map(|e| (e.name.as_str(), e.tags.as_slice()))
        .collect();
    let filter = DeliveryFilter {
        targets: args.targets.clone(),
        tags: args.tags.clone(),
        secrets: Vec::new(),
    };

    let mut failed = false;
    let mut matched_any_receiver = false;
    let mut ok_rec = Some(ok_rec);

    for name in &targets {
        let rec = if name == &ok_name {
            ok_rec.take().unwrap()
        } else {
            match decrypt_entry_record(&vault_dir, name, &pin, &outer) {
                Ok(r) => r,
                Err(_) => {
                    eprintln!(
                        "✗ {name} does not open under this PIN, or the file was changed: not sent. Remove it and add it again"
                    );
                    failed = true;
                    continue;
                }
            }
        };

        let entry_tags = entry_tags_by_name.get(name.as_str()).copied().unwrap_or(&[]);
        let secret_tags: BTreeMap<String, Vec<String>> =
            MetaStore::read_entry_meta(&vault_dir, name)
                .map(|m| m.secrets.into_iter().map(|s| (s.key, s.tags)).collect())
                .unwrap_or_default();
        let plan = match plan_entry_delivery(name, entry_tags, &secret_tags, &rec, &filter) {
            Ok(p) => p,
            Err(CoreError::NotFound(_)) => continue,
            Err(err) => return Err(err.into()),
        };

        if plan.skip_reason == Some(SkipReason::NoExecutableReceivers) {
            if args.targets.is_empty() {
                println!("- {name}: no receiver, skipped");
            }
            continue;
        }
        if plan.targets.is_empty() {
            continue;
        }
        matched_any_receiver = true;

        let mut on_event = |_ev: DeliveryEvent| {};
        let results = deliver_plan(&plan, DeliveryOptions::cli(), &mut on_event);
        let show_target = rec.receivers.len() > 1 || !args.targets.is_empty();

        for (planned, res) in plan.targets.iter().zip(results) {
            let label = if show_target && !res.target.is_empty() {
                format!("{name} ({})", res.target)
            } else {
                name.to_string()
            };
            match res.result {
                Ok(()) => println!("✓ {label}"),
                Err(_) => {
                    eprintln!(
                        "✗ {label}: its receiver failed ({}), see above. pin-vault unlock {name} repeats it",
                        planned.argv.join(" ")
                    );
                    failed = true;
                }
            }
        }
    }

    if !args.targets.is_empty() && !matched_any_receiver && !failed {
        return Err(CliError::from_core(CoreError::NotFound(
            "no receivers match the requested targets".into(),
        )));
    }
    if failed {
        return Err(CliError {
            code: ExitCode::ExecutionOrIo,
            message: String::new(),
            show_usage: false,
        });
    }
    Ok(())
}

fn cmd_repin(args: RepinArgs) -> Result<(), CliError> {
    let vault_dir = resolve_vault_dir(args.wsl_distro.as_deref())?;
    let entries = MetaStore::list_entries(&vault_dir)?;
    if entries.is_empty() {
        return Err(CliError::from_core(CoreError::NotFound(
            "nothing stored yet: pin-vault add <name>".into(),
        )));
    }
    let names: Vec<String> = entries.into_iter().map(|e| e.name).collect();

    let mut io = IoContext::from_env()?;
    let outer = DefaultOuterLayer;
    let (old_pin, _matched, _rec) = need_pin(&mut io, &vault_dir, &names, &outer)?;

    for name in &names {
        if let Err(err) = decrypt_entry_record(&vault_dir, name, &old_pin, &outer) {
            return match err {
                CoreError::OuterLayer(_) => Err(err.into()),
                _ => Err(CliError::from_core(CoreError::AuthFailed(format!(
                    "{name} does not open under this PIN: nothing re-encrypted. Remove it and add it again, then repin"
                )))),
            };
        }
    }

    let new_pin = ask_new_pin(&mut io, "new PIN (6 characters at least): ")?;
    let count = repin_all(&vault_dir, &old_pin, &new_pin, &outer)?;
    println!("✓ new PIN for {count} file(s)");
    Ok(())
}

fn cmd_gui(args: GuiArgs) -> Result<(), CliError> {
    let vault_dir = resolve_vault_dir(args.wsl_distro.as_deref())?;
    let gui_bin = resolve_gui_binary()?;
    launch_gui(&gui_bin, &vault_dir)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_new_pin_err_preserves_io_and_maps_auth_failed() {
        let eof = map_new_pin_err(CoreError::AuthFailed("no PIN given".into()));
        assert_eq!(eof.code, ExitCode::Usage);
        assert_eq!(eof.message, "no PIN given");

        let io_err = map_new_pin_err(CoreError::Io("needs a terminal".into()));
        assert_eq!(io_err.code, ExitCode::ExecutionOrIo);
        assert_eq!(io_err.message, "needs a terminal");

        let invalid = map_new_pin_err(CoreError::InvalidInput("PIN exceeds limit".into()));
        assert_eq!(invalid.code, ExitCode::Usage);
        assert_eq!(invalid.message, "PIN exceeds limit");
    }
}
