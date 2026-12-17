use std::path::PathBuf;

use pin_vault_core::{CoreError, ExitCode};

/// Operating mode selected from command-line arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuiMode {
    Manager {
        vault: Option<PathBuf>,
        wsl_distro: Option<String>,
    },
    PromptPin {
        title: String,
        entries: Option<usize>,
    },
    UnlockOnLogon {
        vault: Option<PathBuf>,
        wsl_distro: Option<String>,
    },
    ShowHelp,
    ShowVersion,
}

/// Usage text printed for `--help`.
pub fn help_text() -> &'static str {
    "\
usage: pin-vault-gui [options]

Modes:
  (default)                   Open the desktop vault manager
  --prompt-pin                Show a masked PIN dialog and print PIN to stdout
  --unlock-on-logon           Unlock vault entries at logon and close on success

Options:
  --vault <path>              Use an explicit vault directory
  --wsl-distro <name>         Target a WSL distribution vault on Windows
  --title <text>              Set window title for --prompt-pin
  --entries <n>               Show entry count hint in --prompt-pin
  -h, --help                  Show this help message
  -V, --version               Show version information
"
}

fn next_value<I>(args: &mut I, flag: &str) -> Result<String, CoreError>
where
    I: Iterator<Item = String>,
{
    let Some(val) = args.next() else {
        return Err(CoreError::InvalidInput(format!(
            "missing value for {flag}"
        )));
    };
    Ok(val)
}

/// Parse command-line arguments (excluding `argv[0]`) into a `GuiMode`.
pub fn parse_args<I>(iter: I) -> Result<GuiMode, CoreError>
where
    I: IntoIterator<Item = String>,
{
    let mut args = iter.into_iter();
    let mut prompt_pin = false;
    let mut unlock_on_logon = false;
    let mut vault: Option<PathBuf> = None;
    let mut wsl_distro: Option<String> = None;
    let mut title: Option<String> = None;
    let mut entries: Option<usize> = None;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(GuiMode::ShowHelp),
            "-V" | "--version" => return Ok(GuiMode::ShowVersion),
            "--prompt-pin" => prompt_pin = true,
            "--unlock-on-logon" => unlock_on_logon = true,
            "--vault" => {
                let val = next_value(&mut args, "--vault")?;
                if val.is_empty() {
                    return Err(CoreError::InvalidInput(
                        "--vault path must not be empty".into(),
                    ));
                }
                vault = Some(PathBuf::from(val));
            }
            "--wsl-distro" => {
                let val = next_value(&mut args, "--wsl-distro")?;
                if val.is_empty() {
                    return Err(CoreError::InvalidInput(
                        "--wsl-distro name must not be empty".into(),
                    ));
                }
                wsl_distro = Some(val);
            }
            "--title" => {
                let val = next_value(&mut args, "--title")?;
                title = Some(val);
            }
            "--entries" => {
                let val = next_value(&mut args, "--entries")?;
                let parsed = val.parse::<usize>().map_err(|_| {
                    CoreError::InvalidInput(format!("invalid --entries count: {val}"))
                })?;
                entries = Some(parsed);
            }
            other => {
                return Err(CoreError::InvalidInput(format!(
                    "unknown argument: {other}"
                )));
            }
        }
    }

    if prompt_pin && unlock_on_logon {
        return Err(CoreError::InvalidInput(
            "cannot combine --prompt-pin and --unlock-on-logon".into(),
        ));
    }

    if prompt_pin {
        if vault.is_some() || wsl_distro.is_some() {
            return Err(CoreError::InvalidInput(
                "--vault and --wsl-distro are not valid with --prompt-pin".into(),
            ));
        }
        let resolved_title = title
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| "pin-vault PIN".to_string());
        return Ok(GuiMode::PromptPin {
            title: resolved_title,
            entries,
        });
    }

    if title.is_some() || entries.is_some() {
        return Err(CoreError::InvalidInput(
            "--title and --entries require --prompt-pin".into(),
        ));
    }

    if unlock_on_logon {
        return Ok(GuiMode::UnlockOnLogon { vault, wsl_distro });
    }

    Ok(GuiMode::Manager { vault, wsl_distro })
}

/// Map a `CoreError` to a numeric process exit code.
pub fn error_exit_code(err: &CoreError) -> i32 {
    err.exit_code().as_i32()
}

/// Return standard usage exit code.
pub fn usage_exit_code() -> i32 {
    ExitCode::Usage.as_i32()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|x| (*x).to_string()).collect()
    }

    #[test]
    fn parse_default_manager_and_options() {
        assert_eq!(
            parse_args(s(&[])).unwrap(),
            GuiMode::Manager {
                vault: None,
                wsl_distro: None,
            }
        );

        assert_eq!(
            parse_args(s(&["--vault", "/tmp/my-vault", "--wsl-distro", "Ubuntu"])).unwrap(),
            GuiMode::Manager {
                vault: Some(PathBuf::from("/tmp/my-vault")),
                wsl_distro: Some("Ubuntu".to_string()),
            }
        );
    }

    #[test]
    fn parse_prompt_pin_and_logon_modes() {
        assert_eq!(
            parse_args(s(&["--prompt-pin", "--title", "Unlock Vault", "--entries", "4"])).unwrap(),
            GuiMode::PromptPin {
                title: "Unlock Vault".to_string(),
                entries: Some(4),
            }
        );

        assert_eq!(
            parse_args(s(&["--prompt-pin"])).unwrap(),
            GuiMode::PromptPin {
                title: "pin-vault PIN".to_string(),
                entries: None,
            }
        );

        assert_eq!(
            parse_args(s(&["--unlock-on-logon", "--vault", "/tmp/v"])).unwrap(),
            GuiMode::UnlockOnLogon {
                vault: Some(PathBuf::from("/tmp/v")),
                wsl_distro: None,
            }
        );
    }

    #[test]
    fn reject_invalid_flag_combinations() {
        for bad in [
            s(&["--prompt-pin", "--unlock-on-logon"]),
            s(&["--prompt-pin", "--vault", "/tmp/v"]),
            s(&["--title", "abc"]),
            s(&["--entries", "2"]),
            s(&["--prompt-pin", "--entries", "nope"]),
            s(&["--vault"]),
            s(&["--vault", ""]),
            s(&["--unknown"]),
        ] {
            let err = parse_args(bad).unwrap_err();
            assert_eq!(err.exit_code(), ExitCode::Usage);
        }
    }
}
