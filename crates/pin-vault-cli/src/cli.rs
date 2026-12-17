use pin_vault_core::crypto::validate_note;
use pin_vault_core::delivery::{tokenize_receiver, validate_receiver_argv};
use pin_vault_core::meta::{
    normalize_tags, validate_description, validate_entry_name, validate_kind,
    validate_non_empty_label, validate_tag,
};
use pin_vault_core::{CoreError, ExitCode};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliError {
    pub code: ExitCode,
    pub message: String,
    pub show_usage: bool,
}

impl CliError {
    pub fn usage(msg: impl Into<String>) -> Self {
        Self {
            code: ExitCode::Usage,
            message: msg.into(),
            show_usage: false,
        }
    }

    pub fn from_core(err: CoreError) -> Self {
        Self {
            code: err.exit_code(),
            message: err.to_string(),
            show_usage: false,
        }
    }
}

impl From<CoreError> for CliError {
    fn from(err: CoreError) -> Self {
        Self::from_core(err)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandKind {
    Help,
    List(ListArgs),
    Add(AddArgs),
    Get(GetArgs),
    Update(UpdateArgs),
    Remove(RemoveArgs),
    Unlock(UnlockArgs),
    Repin(RepinArgs),
    Migrate(MigrateArgs),
    Gui(GuiArgs),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListArgs {
    pub detailed: bool,
    pub json: bool,
    pub names: Vec<String>,
    pub tags: Vec<String>,
    pub kind: Option<String>,
    pub wsl_distro: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddArgs {
    pub name: String,
    pub from_stdin: bool,
    pub receiver_argv: Option<Vec<String>>,
    pub note: Option<String>,
    pub kind: Option<String>,
    pub description: Option<String>,
    pub tags: Vec<String>,
    pub expects: Option<String>,
    pub receiver_target: Option<String>,
    pub wsl_distro: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GetArgs {
    pub name: Option<String>,
    pub wsl_distro: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdatePart {
    Token,
    Receiver,
    Note,
}

impl UpdatePart {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Token => "token",
            Self::Receiver => "receiver",
            Self::Note => "note",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldPatch {
    Keep,
    Clear,
    Set(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateArgs {
    pub name: Option<String>,
    pub part: Option<UpdatePart>,
    pub from_stdin: bool,
    pub receiver_argv: Option<Vec<String>>,
    pub note: Option<String>,
    pub kind: FieldPatch,
    pub description: FieldPatch,
    pub tags: Option<Vec<String>>,
    pub expects: FieldPatch,
    pub receiver_target: FieldPatch,
    pub wsl_distro: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoveArgs {
    pub name: String,
    pub wsl_distro: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnlockArgs {
    pub names: Vec<String>,
    pub tags: Vec<String>,
    pub gui: bool,
    pub wsl_distro: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepinArgs {
    pub wsl_distro: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrateArgs {
    pub names: Vec<String>,
    pub wsl_distro: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuiArgs {
    pub wsl_distro: Option<String>,
}

pub fn usage_text() -> &'static str {
    "\
usage: pin-vault <command>
  list [--detailed] [--json] [--name <n>]... [--tag <t>]... [--kind <k>]
                                              list non-secret entry metadata without a PIN
  add <name> [--stdin] [--receiver <cmd> | --receiver-arg <a>... | -- <argv...>] [--note <text>]
      [--kind <k>] [--description <d>] [--tag <t>]... [--expects <e>] [--receiver-target <rt>]
                                              store a secret, receiver, note, and metadata
  get [name]                                  display a secret and its note
  update [name] [--token [--stdin] | --receiver <cmd> | --receiver-arg <a>... | -- <argv...> | --note <text>]
      [--kind <k>] [--description <d>] [--tag <t>]... [--clear-tags] [--expects <e>] [--receiver-target <rt>]
                                              change one payload part or update metadata
  remove <name>                               delete an entry after PIN verification
  unlock [names...] [--tag <t>]... [--group <t>]... [--gui]
                                              deliver secrets to receivers via stdin
  repin                                       re-encrypt all entries under a new PIN
  migrate [names...]                          convert legacy entries to pin-vault4
  gui                                         launch the desktop vault application
"
}

fn take_flag_value<'a>(
    args: &'a [String],
    idx: &mut usize,
    flag: &str,
) -> Result<&'a str, CliError> {
    *idx += 1;
    if *idx >= args.len() {
        return Err(CliError::usage(format!("{flag} requires a value")));
    }
    Ok(&args[*idx])
}

pub fn parse_args(args: &[String]) -> Result<CommandKind, CliError> {
    if args.is_empty() {
        return Err(CliError {
            code: ExitCode::Usage,
            message: String::new(),
            show_usage: true,
        });
    }

    let cmd = args[0].as_str();
    match cmd {
        "-h" | "--help" | "help" => return Ok(CommandKind::Help),
        "edit" => {
            return Err(CliError::usage(
                "pin-vault edit is gone: pin-vault update <name> changes the token, the receiver or the note",
            ));
        }
        "status" => {
            return Err(CliError::usage(
                "pin-vault status is gone: use pin-vault list",
            ));
        }
        _ => {}
    }

    let rest = &args[1..];
    if rest
        .iter()
        .take_while(|a| a.as_str() != "--")
        .any(|a| a == "-h" || a == "--help")
    {
        return Ok(CommandKind::Help);
    }

    match cmd {
        "list" => parse_list(rest).map(CommandKind::List),
        "add" => parse_add(rest).map(CommandKind::Add),
        "get" => parse_get(rest).map(CommandKind::Get),
        "update" => parse_update(rest).map(CommandKind::Update),
        "remove" => parse_remove(rest).map(CommandKind::Remove),
        "unlock" => parse_unlock(rest).map(CommandKind::Unlock),
        "repin" => parse_repin(rest).map(CommandKind::Repin),
        "migrate" => parse_migrate(rest).map(CommandKind::Migrate),
        "gui" => parse_gui(rest).map(CommandKind::Gui),
        _ => Err(CliError {
            code: ExitCode::Usage,
            message: format!("unknown command: {cmd}"),
            show_usage: true,
        }),
    }
}

fn parse_list(args: &[String]) -> Result<ListArgs, CliError> {
    let mut detailed = false;
    let mut json = false;
    let mut names = Vec::new();
    let mut tags = Vec::new();
    let mut kind = None;
    let mut wsl_distro = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--detailed" => detailed = true,
            "--json" => json = true,
            "--name" => {
                let val = take_flag_value(args, &mut i, "--name")?;
                validate_entry_name(val)?;
                names.push(val.to_string());
            }
            "--tag" => {
                let val = take_flag_value(args, &mut i, "--tag")?;
                validate_tag(val)?;
                tags.push(val.to_string());
            }
            "--kind" => {
                let val = take_flag_value(args, &mut i, "--kind")?;
                validate_kind(val)?;
                kind = Some(val.to_string());
            }
            "--wsl-distro" => {
                let val = take_flag_value(args, &mut i, "--wsl-distro")?;
                if val.trim().is_empty() {
                    return Err(CliError::usage("--wsl-distro must not be empty"));
                }
                wsl_distro = Some(val.to_string());
            }
            other => {
                return Err(CliError::usage(format!(
                    "unexpected argument for list: {other}"
                )));
            }
        }
        i += 1;
    }

    names.sort();
    names.dedup();

    Ok(ListArgs {
        detailed,
        json,
        names,
        tags: normalize_tags(tags)?,
        kind,
        wsl_distro,
    })
}

fn parse_add(args: &[String]) -> Result<AddArgs, CliError> {
    let mut name: Option<String> = None;
    let mut from_stdin = false;
    let mut raw_receiver: Option<String> = None;
    let mut receiver_args: Vec<String> = Vec::new();
    let mut has_receiver_arg = false;
    let mut dashdash_receiver: Option<Vec<String>> = None;
    let mut note: Option<String> = None;
    let mut kind: Option<String> = None;
    let mut description: Option<String> = None;
    let mut tags: Vec<String> = Vec::new();
    let mut expects: Option<String> = None;
    let mut receiver_target: Option<String> = None;
    let mut wsl_distro: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--" => {
                let tail = &args[i + 1..];
                if tail.is_empty() {
                    return Err(CliError::usage(
                        "receiver command after -- must not be empty",
                    ));
                }
                dashdash_receiver = Some(tail.to_vec());
                break;
            }
            "--stdin" => from_stdin = true,
            "--receiver" => {
                let val = take_flag_value(args, &mut i, "--receiver")?;
                raw_receiver = Some(val.to_string());
            }
            "--receiver-arg" => {
                let val = take_flag_value(args, &mut i, "--receiver-arg")?;
                has_receiver_arg = true;
                receiver_args.push(val.to_string());
            }
            "--note" => {
                let val = take_flag_value(args, &mut i, "--note")?;
                note = Some(val.to_string());
            }
            "--kind" => {
                let val = take_flag_value(args, &mut i, "--kind")?;
                kind = Some(val.to_string());
            }
            "--description" => {
                let val = take_flag_value(args, &mut i, "--description")?;
                description = Some(val.to_string());
            }
            "--tag" => {
                let val = take_flag_value(args, &mut i, "--tag")?;
                tags.push(val.to_string());
            }
            "--expects" => {
                let val = take_flag_value(args, &mut i, "--expects")?;
                expects = Some(val.to_string());
            }
            "--receiver-target" => {
                let val = take_flag_value(args, &mut i, "--receiver-target")?;
                receiver_target = Some(val.to_string());
            }
            "--wsl-distro" => {
                let val = take_flag_value(args, &mut i, "--wsl-distro")?;
                if val.trim().is_empty() {
                    return Err(CliError::usage("--wsl-distro must not be empty"));
                }
                wsl_distro = Some(val.to_string());
            }
            other if other.starts_with('-') => {
                return Err(CliError::usage(format!("unknown option for add: {other}")));
            }
            positional => {
                if name.is_some() {
                    return Err(CliError::usage(
                        "usage: pin-vault add <name> [--stdin] [--receiver <cmd> | --receiver-arg <a>... | -- <argv...>] [--note <text>]",
                    ));
                }
                name = Some(positional.to_string());
            }
        }
        i += 1;
    }

    let name = name.ok_or_else(|| {
        CliError::usage(
            "usage: pin-vault add <name> [--stdin] [--receiver <cmd> | --receiver-arg <a>... | -- <argv...>] [--note <text>]",
        )
    })?;
    validate_entry_name(&name)?;

    let receiver_sources = usize::from(raw_receiver.is_some())
        + usize::from(has_receiver_arg)
        + usize::from(dashdash_receiver.is_some());
    if receiver_sources > 1 {
        return Err(CliError::usage(
            "cannot combine --receiver, --receiver-arg, and --",
        ));
    }

    if let Some(ref n) = note {
        validate_note(n)?;
    }
    if let Some(ref k) = kind {
        validate_kind(k)?;
    }
    if let Some(ref d) = description {
        validate_description(d)?;
    }
    let tags = normalize_tags(tags)?;
    if let Some(ref e) = expects {
        validate_non_empty_label(e, "expects")?;
    }
    if let Some(ref rt) = receiver_target {
        validate_non_empty_label(rt, "receiver_target")?;
    }

    let receiver_argv = if let Some(cmd) = raw_receiver {
        let argv = tokenize_receiver(&cmd)?;
        validate_receiver_argv(&argv)?;
        Some(argv)
    } else if has_receiver_arg {
        if receiver_args.first().is_some_and(|s| s.is_empty()) {
            return Err(CliError::usage("receiver executable must not be empty"));
        }
        validate_receiver_argv(&receiver_args)?;
        Some(receiver_args)
    } else if let Some(argv) = dashdash_receiver {
        if argv.first().is_some_and(|s| s.is_empty()) {
            return Err(CliError::usage("receiver executable must not be empty"));
        }
        validate_receiver_argv(&argv)?;
        Some(argv)
    } else {
        None
    };

    Ok(AddArgs {
        name,
        from_stdin,
        receiver_argv,
        note,
        kind,
        description,
        tags,
        expects,
        receiver_target,
        wsl_distro,
    })
}

fn parse_get(args: &[String]) -> Result<GetArgs, CliError> {
    let mut name: Option<String> = None;
    let mut wsl_distro: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--wsl-distro" => {
                let val = take_flag_value(args, &mut i, "--wsl-distro")?;
                if val.trim().is_empty() {
                    return Err(CliError::usage("--wsl-distro must not be empty"));
                }
                wsl_distro = Some(val.to_string());
            }
            other if other.starts_with('-') => {
                return Err(CliError::usage(format!("unknown option for get: {other}")));
            }
            positional => {
                if name.is_some() {
                    return Err(CliError::usage("usage: pin-vault get [name]"));
                }
                validate_entry_name(positional)?;
                name = Some(positional.to_string());
            }
        }
        i += 1;
    }

    Ok(GetArgs { name, wsl_distro })
}

fn parse_field_patch(val: &str, validator: impl FnOnce(&str) -> Result<(), CoreError>) -> Result<FieldPatch, CliError> {
    if val.is_empty() {
        Ok(FieldPatch::Clear)
    } else {
        validator(val)?;
        Ok(FieldPatch::Set(val.to_string()))
    }
}

fn parse_update(args: &[String]) -> Result<UpdateArgs, CliError> {
    let mut name: Option<String> = None;
    let mut part: Option<UpdatePart> = None;
    let mut parts_count = 0usize;
    let mut from_stdin = false;
    let mut raw_receiver: Option<String> = None;
    let mut receiver_args: Vec<String> = Vec::new();
    let mut has_receiver_arg = false;
    let mut dashdash_receiver: Option<Vec<String>> = None;
    let mut note: Option<String> = None;
    let mut kind = FieldPatch::Keep;
    let mut description = FieldPatch::Keep;
    let mut tags: Vec<String> = Vec::new();
    let mut has_tags = false;
    let mut clear_tags = false;
    let mut expects = FieldPatch::Keep;
    let mut receiver_target = FieldPatch::Keep;
    let mut wsl_distro: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--" => {
                let tail = &args[i + 1..];
                if tail.is_empty() {
                    return Err(CliError::usage(
                        "receiver command after -- must not be empty",
                    ));
                }
                dashdash_receiver = Some(tail.to_vec());
                part = Some(UpdatePart::Receiver);
                parts_count += 1;
                break;
            }
            "--token" => {
                part = Some(UpdatePart::Token);
                parts_count += 1;
            }
            "--stdin" => from_stdin = true,
            "--receiver" => {
                let val = take_flag_value(args, &mut i, "--receiver")?;
                raw_receiver = Some(val.to_string());
                part = Some(UpdatePart::Receiver);
                parts_count += 1;
            }
            "--receiver-arg" => {
                let val = take_flag_value(args, &mut i, "--receiver-arg")?;
                if !has_receiver_arg {
                    part = Some(UpdatePart::Receiver);
                    parts_count += 1;
                }
                has_receiver_arg = true;
                receiver_args.push(val.to_string());
            }
            "--note" => {
                let val = take_flag_value(args, &mut i, "--note")?;
                note = Some(val.to_string());
                part = Some(UpdatePart::Note);
                parts_count += 1;
            }
            "--kind" => {
                let val = take_flag_value(args, &mut i, "--kind")?;
                kind = parse_field_patch(val, validate_kind)?;
            }
            "--description" => {
                let val = take_flag_value(args, &mut i, "--description")?;
                description = parse_field_patch(val, validate_description)?;
            }
            "--tag" => {
                let val = take_flag_value(args, &mut i, "--tag")?;
                validate_tag(val)?;
                has_tags = true;
                tags.push(val.to_string());
            }
            "--clear-tags" => clear_tags = true,
            "--expects" => {
                let val = take_flag_value(args, &mut i, "--expects")?;
                expects = parse_field_patch(val, |v| validate_non_empty_label(v, "expects"))?;
            }
            "--receiver-target" => {
                let val = take_flag_value(args, &mut i, "--receiver-target")?;
                receiver_target =
                    parse_field_patch(val, |v| validate_non_empty_label(v, "receiver_target"))?;
            }
            "--wsl-distro" => {
                let val = take_flag_value(args, &mut i, "--wsl-distro")?;
                if val.trim().is_empty() {
                    return Err(CliError::usage("--wsl-distro must not be empty"));
                }
                wsl_distro = Some(val.to_string());
            }
            other if other.starts_with('-') => {
                return Err(CliError::usage(format!(
                    "unknown option for update: {other}"
                )));
            }
            positional => {
                if name.is_some() {
                    return Err(CliError::usage(
                        "one name, and a value is never an argument: --token asks for it",
                    ));
                }
                validate_entry_name(positional)?;
                name = Some(positional.to_string());
            }
        }
        i += 1;
    }

    let receiver_sources = usize::from(raw_receiver.is_some())
        + usize::from(has_receiver_arg)
        + usize::from(dashdash_receiver.is_some());
    if receiver_sources > 1 {
        return Err(CliError::usage(
            "cannot combine --receiver, --receiver-arg, and --",
        ));
    }
    if parts_count > 1 {
        return Err(CliError::usage(
            "one part at a time: --receiver, --note or --token",
        ));
    }
    if from_stdin && part != Some(UpdatePart::Token) {
        return Err(CliError::usage("--stdin is for --token"));
    }
    if has_tags && clear_tags {
        return Err(CliError::usage("cannot combine --tag and --clear-tags"));
    }

    if let Some(ref n) = note {
        validate_note(n)?;
    }

    let receiver_argv = if let Some(cmd) = raw_receiver {
        let argv = tokenize_receiver(&cmd)?;
        validate_receiver_argv(&argv)?;
        Some(argv)
    } else if has_receiver_arg {
        if receiver_args.first().is_some_and(|s| s.is_empty()) {
            return Err(CliError::usage("receiver executable must not be empty"));
        }
        validate_receiver_argv(&receiver_args)?;
        Some(receiver_args)
    } else if let Some(argv) = dashdash_receiver {
        if argv.first().is_some_and(|s| s.is_empty()) {
            return Err(CliError::usage("receiver executable must not be empty"));
        }
        validate_receiver_argv(&argv)?;
        Some(argv)
    } else {
        None
    };

    let tags_patch = if clear_tags {
        Some(Vec::new())
    } else if has_tags {
        Some(normalize_tags(tags)?)
    } else {
        None
    };

    Ok(UpdateArgs {
        name,
        part,
        from_stdin,
        receiver_argv,
        note,
        kind,
        description,
        tags: tags_patch,
        expects,
        receiver_target,
        wsl_distro,
    })
}

fn parse_remove(args: &[String]) -> Result<RemoveArgs, CliError> {
    let mut name: Option<String> = None;
    let mut wsl_distro: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--wsl-distro" => {
                let val = take_flag_value(args, &mut i, "--wsl-distro")?;
                if val.trim().is_empty() {
                    return Err(CliError::usage("--wsl-distro must not be empty"));
                }
                wsl_distro = Some(val.to_string());
            }
            other if other.starts_with('-') => {
                return Err(CliError::usage(format!(
                    "unknown option for remove: {other}"
                )));
            }
            positional => {
                if name.is_some() {
                    return Err(CliError::usage("usage: pin-vault remove <name>"));
                }
                validate_entry_name(positional)?;
                name = Some(positional.to_string());
            }
        }
        i += 1;
    }

    let name = name.ok_or_else(|| CliError::usage("usage: pin-vault remove <name>"))?;
    Ok(RemoveArgs { name, wsl_distro })
}

fn parse_unlock(args: &[String]) -> Result<UnlockArgs, CliError> {
    let mut names = Vec::new();
    let mut tags = Vec::new();
    let mut gui = false;
    let mut wsl_distro = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--tag" | "--group" => {
                let flag = args[i].clone();
                let val = take_flag_value(args, &mut i, &flag)?;
                validate_tag(val)?;
                tags.push(val.to_string());
            }
            "--gui" => gui = true,
            "--wsl-distro" => {
                let val = take_flag_value(args, &mut i, "--wsl-distro")?;
                if val.trim().is_empty() {
                    return Err(CliError::usage("--wsl-distro must not be empty"));
                }
                wsl_distro = Some(val.to_string());
            }
            other if other.starts_with('-') => {
                return Err(CliError::usage(format!(
                    "unknown option for unlock: {other}"
                )));
            }
            positional => {
                validate_entry_name(positional)?;
                names.push(positional.to_string());
            }
        }
        i += 1;
    }

    Ok(UnlockArgs {
        names,
        tags: normalize_tags(tags)?,
        gui,
        wsl_distro,
    })
}

fn parse_repin(args: &[String]) -> Result<RepinArgs, CliError> {
    let mut wsl_distro = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--wsl-distro" => {
                let val = take_flag_value(args, &mut i, "--wsl-distro")?;
                if val.trim().is_empty() {
                    return Err(CliError::usage("--wsl-distro must not be empty"));
                }
                wsl_distro = Some(val.to_string());
            }
            other => {
                return Err(CliError::usage(format!(
                    "unexpected argument for repin: {other}"
                )));
            }
        }
        i += 1;
    }
    Ok(RepinArgs { wsl_distro })
}

fn parse_migrate(args: &[String]) -> Result<MigrateArgs, CliError> {
    let mut names = Vec::new();
    let mut wsl_distro = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--wsl-distro" => {
                let val = take_flag_value(args, &mut i, "--wsl-distro")?;
                if val.trim().is_empty() {
                    return Err(CliError::usage("--wsl-distro must not be empty"));
                }
                wsl_distro = Some(val.to_string());
            }
            other if other.starts_with('-') => {
                return Err(CliError::usage(format!(
                    "unknown option for migrate: {other}"
                )));
            }
            positional => {
                validate_entry_name(positional)?;
                names.push(positional.to_string());
            }
        }
        i += 1;
    }
    Ok(MigrateArgs { names, wsl_distro })
}

fn parse_gui(args: &[String]) -> Result<GuiArgs, CliError> {
    let mut wsl_distro = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--wsl-distro" => {
                let val = take_flag_value(args, &mut i, "--wsl-distro")?;
                if val.trim().is_empty() {
                    return Err(CliError::usage("--wsl-distro must not be empty"));
                }
                wsl_distro = Some(val.to_string());
            }
            other => {
                return Err(CliError::usage(format!(
                    "unexpected argument for gui: {other}"
                )));
            }
        }
        i += 1;
    }
    Ok(GuiArgs { wsl_distro })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|x| (*x).to_string()).collect()
    }

    #[test]
    fn help_edit_and_status_rejection() {
        assert_eq!(parse_args(&s(&["--help"])).unwrap(), CommandKind::Help);
        assert_eq!(parse_args(&s(&["-h"])).unwrap(), CommandKind::Help);
        assert_eq!(parse_args(&s(&["list", "--help"])).unwrap(), CommandKind::Help);

        let err = parse_args(&s(&["edit", "gate"])).unwrap_err();
        assert_eq!(err.code, ExitCode::Usage);
        assert!(err.message.contains("update"));

        let st_err = parse_args(&s(&["status"])).unwrap_err();
        assert_eq!(st_err.code, ExitCode::Usage);
        assert_eq!(st_err.message, "pin-vault status is gone: use pin-vault list");

        let st_help_err = parse_args(&s(&["status", "--help"])).unwrap_err();
        assert_eq!(st_help_err.code, ExitCode::Usage);
        assert_eq!(
            st_help_err.message,
            "pin-vault status is gone: use pin-vault list"
        );

        assert!(!usage_text()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|w| w == "edit" || w == "status"));
    }

    #[test]
    fn list_flag_validation() {
        let ls = parse_args(&s(&[
            "list",
            "--detailed",
            "--json",
            "--name",
            "zeta",
            "--name",
            "alpha",
            "--name",
            "zeta",
            "--tag",
            "prod",
            "--tag",
            "ci",
            "--tag",
            "prod",
            "--kind",
            "token",
        ]))
        .unwrap();
        assert_eq!(
            ls,
            CommandKind::List(ListArgs {
                detailed: true,
                json: true,
                names: vec!["alpha".into(), "zeta".into()],
                tags: vec!["ci".into(), "prod".into()],
                kind: Some("token".into()),
                wsl_distro: None,
            })
        );

        assert_eq!(
            parse_args(&s(&["list", "--name", "../bad"]))
                .unwrap_err()
                .code,
            ExitCode::Usage
        );
    }

    #[test]
    fn add_and_update_pre_pin_validation() {
        assert_eq!(
            parse_args(&s(&[
                "add",
                "gate",
                "--receiver",
                "",
                "--receiver-arg",
                "/bin/cat"
            ]))
            .unwrap_err()
            .code,
            ExitCode::Usage
        );

        assert_eq!(
            parse_args(&s(&["add", "../bad"])).unwrap_err().code,
            ExitCode::Usage
        );

        assert_eq!(
            parse_args(&s(&["update", "gate", "--stdin"]))
                .unwrap_err()
                .code,
            ExitCode::Usage
        );

        assert_eq!(
            parse_args(&s(&["update", "gate", "--token", "--note", "x"]))
                .unwrap_err()
                .code,
            ExitCode::Usage
        );

        assert_eq!(
            parse_args(&s(&["update", "gate", "--tag", "ci", "--clear-tags"]))
                .unwrap_err()
                .code,
            ExitCode::Usage
        );

        let upd = parse_args(&s(&[
            "update",
            "gate",
            "--kind",
            "",
            "--description",
            "",
            "--expects",
            "",
            "--receiver-target",
            "",
            "--clear-tags",
        ]))
        .unwrap();
        assert_eq!(
            upd,
            CommandKind::Update(UpdateArgs {
                name: Some("gate".into()),
                part: None,
                from_stdin: false,
                receiver_argv: None,
                note: None,
                kind: FieldPatch::Clear,
                description: FieldPatch::Clear,
                tags: Some(vec![]),
                expects: FieldPatch::Clear,
                receiver_target: FieldPatch::Clear,
                wsl_distro: None,
            })
        );
    }
}

