use std::path::PathBuf;
#[cfg(any(windows, target_os = "linux"))]
use std::process::Command;

use crate::error::CoreError;

/// Return true when running inside Windows Subsystem for Linux.
pub fn is_wsl() -> bool {
    #[cfg(target_os = "linux")]
    {
        if std::env::var_os("WSL_INTEROP").is_some_and(|v| !v.is_empty()) {
            return true;
        }
        if let Ok(proc_version) = std::fs::read_to_string("/proc/version") {
            return proc_version.to_ascii_lowercase().contains("microsoft");
        }
        false
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

/// Map a WSL distro name and POSIX home path to `\\wsl.localhost\<distro>\<home_rel>\.local\share\pin-vault`.
pub fn wsl_unc_from_linux_home(distro: &str, linux_home: &str) -> Result<PathBuf, CoreError> {
    if distro.trim().is_empty() {
        return Err(CoreError::InvalidInput(
            "WSL distro name must not be empty".into(),
        ));
    }
    let trimmed = linux_home.trim();
    if trimmed.is_empty() || !trimmed.starts_with('/') {
        return Err(CoreError::Io(format!(
            "unexpected WSL home path for distro {distro}"
        )));
    }
    let rel = trimmed.trim_start_matches('/').replace('/', "\\");
    let mut unc = format!(r"\\wsl.localhost\{distro}");
    if !rel.is_empty() {
        unc.push('\\');
        unc.push_str(&rel);
    }
    unc.push_str(r"\.local\share\pin-vault");
    Ok(PathBuf::from(unc))
}

#[cfg(windows)]
fn resolve_wsl_distro_vault_dir(distro: &str) -> Result<PathBuf, CoreError> {
    let mut cmd = Command::new("wsl.exe");
    cmd.args(["-d", distro, "--", "sh", "-c", "printf %s \"$HOME\""]);
    crate::delivery::configure_no_window(&mut cmd);
    let output = cmd
        .output()
        .map_err(|e| CoreError::Io(format!("failed to execute wsl.exe: {e}")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(CoreError::Io(format!(
            "wsl.exe failed for distro {distro}: {}",
            stderr.trim()
        )));
    }
    let home = String::from_utf8(output.stdout)
        .map_err(|_| CoreError::Io("WSL home path is not valid UTF-8".into()))?;
    wsl_unc_from_linux_home(distro, &home)
}

#[cfg(target_os = "linux")]
fn resolve_wsl_windows_fallback() -> Option<PathBuf> {
    let cmd_out = Command::new("cmd.exe")
        .args(["/c", "echo", "%LOCALAPPDATA%"])
        .output()
        .ok()?;
    if !cmd_out.status.success() {
        return None;
    }
    let win_path = String::from_utf8(cmd_out.stdout).ok()?.trim().to_string();
    if win_path.is_empty() || win_path == "%LOCALAPPDATA%" {
        return None;
    }
    let wsl_out = Command::new("wslpath")
        .args(["-u", &win_path])
        .output()
        .ok()?;
    if !wsl_out.status.success() {
        return None;
    }
    let unix_base = String::from_utf8(wsl_out.stdout).ok()?.trim().to_string();
    if unix_base.is_empty() {
        return None;
    }
    let candidate = PathBuf::from(unix_base).join("pin-vault");
    if candidate.is_dir() {
        Some(candidate)
    } else {
        None
    }
}

/// Resolve the active vault directory following SPEC §6.1.
pub fn resolve_vault_dir(wsl_distro_flag: Option<&str>) -> Result<PathBuf, CoreError> {
    if let Some(home) = std::env::var_os("PIN_VAULT_HOME") {
        if !home.is_empty() {
            return Ok(PathBuf::from(home));
        }
    }

    #[cfg(windows)]
    {
        let env_distro = std::env::var("PIN_VAULT_WSL_DISTRO").ok();
        let effective_distro = wsl_distro_flag
            .filter(|s| !s.is_empty())
            .or_else(|| env_distro.as_deref().filter(|s| !s.is_empty()));
        if let Some(distro) = effective_distro {
            return resolve_wsl_distro_vault_dir(distro);
        }
        let local_app_data = std::env::var_os("LOCALAPPDATA")
            .filter(|v| !v.is_empty())
            .ok_or_else(|| CoreError::Io("LOCALAPPDATA is not set".into()))?;
        Ok(PathBuf::from(local_app_data).join("pin-vault"))
    }

    #[cfg(not(windows))]
    {
        if let Some(distro) = wsl_distro_flag.filter(|s| !s.is_empty()) {
            return Err(CoreError::InvalidInput(format!(
                "--wsl-distro ({distro}) is only supported on Windows"
            )));
        }
        let home = std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .ok_or_else(|| CoreError::Io("HOME is not set".into()))?;
        let primary = PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("pin-vault");
        if primary.exists() {
            return Ok(primary);
        }
        #[cfg(target_os = "linux")]
        if is_wsl() {
            if let Some(fallback) = resolve_wsl_windows_fallback() {
                return Ok(fallback);
            }
        }
        Ok(primary)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wsl_unc_mapping_handles_posix_paths() {
        let p = wsl_unc_from_linux_home("Ubuntu", "/home/alice").unwrap();
        assert_eq!(
            p,
            PathBuf::from(r"\\wsl.localhost\Ubuntu\home\alice\.local\share\pin-vault")
        );
        assert!(wsl_unc_from_linux_home("", "/home/alice").is_err());
        assert!(wsl_unc_from_linux_home("Ubuntu", "relative/path").is_err());
    }
}
