use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use pin_vault_core::delivery::resolve_executable;
use pin_vault_core::memory::{read_pin_line_no_bufreader, MAX_PIN_BYTES};
use pin_vault_core::paths::is_wsl;
use pin_vault_core::{CoreError, PinBuffer};

fn is_executable_candidate(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.is_file()
            && std::fs::metadata(path)
                .map(|m| m.permissions().mode() & 0o111 != 0)
                .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|s| !s.is_empty())
}

/// Resolve `pin-vault-gui` binary path following SPEC §5.1 lookup order.
pub fn resolve_gui_binary() -> Result<PathBuf, CoreError> {
    if let Some(explicit) = non_empty_env("PIN_VAULT_GUI_BIN") {
        return resolve_executable(&explicit).map_err(|_| {
            CoreError::OuterLayer(format!(
                "PIN_VAULT_GUI_BIN does not point to an executable: {explicit}"
            ))
        });
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling_name = if cfg!(windows) {
                "pin-vault-gui.exe"
            } else {
                "pin-vault-gui"
            };
            let sibling = dir.join(sibling_name);
            if is_executable_candidate(&sibling) {
                return Ok(sibling);
            }
        }
    }

    if is_wsl() {
        let has_display =
            non_empty_env("DISPLAY").is_some() || non_empty_env("WAYLAND_DISPLAY").is_some();
        let candidates = if has_display {
            ["pin-vault-gui", "pin-vault-gui.exe"]
        } else {
            ["pin-vault-gui.exe", "pin-vault-gui"]
        };
        for candidate in candidates {
            if let Ok(found) = resolve_executable(candidate) {
                return Ok(found);
            }
        }
    } else {
        let candidate = if cfg!(windows) {
            "pin-vault-gui.exe"
        } else {
            "pin-vault-gui"
        };
        if let Ok(found) = resolve_executable(candidate) {
            return Ok(found);
        }
    }

    Err(CoreError::OuterLayer(
        "pin-vault-gui binary not found: install pin-vault-gui or set PIN_VAULT_GUI_BIN".into(),
    ))
}

/// Prompt for PIN via `pin-vault-gui --prompt-pin` without `BufReader`.
pub fn prompt_pin_via_gui(gui_bin: &Path, entry_count: usize) -> Result<PinBuffer, CoreError> {
    let mut child = Command::new(gui_bin)
        .args(["--prompt-pin", "--entries", &entry_count.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| {
            CoreError::OuterLayer(format!(
                "failed to launch GUI PIN prompt ({}): {e}",
                gui_bin.display()
            ))
        })?;

    let pin_result = if let Some(mut stdout) = child.stdout.take() {
        read_pin_line_no_bufreader(&mut stdout, MAX_PIN_BYTES)
    } else {
        Err(CoreError::OuterLayer(
            "failed to capture stdout from GUI PIN prompt".into(),
        ))
    };

    let status = child.wait().map_err(|e| {
        CoreError::OuterLayer(format!("failed waiting for GUI PIN prompt: {e}"))
    })?;

    if !status.success() {
        return match status.code() {
            Some(69) => Err(CoreError::OuterLayer(
                "GUI PIN prompt could not access display".into(),
            )),
            _ => Err(CoreError::AuthFailed("PIN prompt cancelled".into())),
        };
    }

    pin_result
}

/// Launch `pin-vault-gui` desktop manager.
pub fn launch_gui(gui_bin: &Path, vault_dir: &Path) -> Result<(), CoreError> {
    let status = Command::new(gui_bin)
        .arg("--vault")
        .arg(vault_dir)
        .status()
        .map_err(|e| {
            CoreError::OuterLayer(format!(
                "failed to launch GUI ({}): {e}",
                gui_bin.display()
            ))
        })?;

    if status.success() {
        Ok(())
    } else {
        Err(CoreError::Io(format!(
            "pin-vault-gui exited with status {}",
            status.code().unwrap_or(-1)
        )))
    }
}
