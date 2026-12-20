use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Cache validity window in seconds (24 hours).
pub const UPDATE_CHECK_TTL_SECS: u64 = 86_400;

const UPDATE_CACHE_FILENAME: &str = "update-check.json";

/// Cached result of the most recent background update check.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct UpdateCache {
    pub checked_at: u64,
    pub latest_version: String,
}

/// Outcome of a manual update check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCheckResult {
    UpdateAvailable(String),
    UpToDate,
    Failed,
}

/// Format a version string with a single leading `v` prefix.
pub fn format_display_version(version: &str) -> String {
    let trimmed = version.trim();
    let bare = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    format!("v{bare}")
}

fn parse_bare_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let mut parts = raw.split('.');
    let major = parse_numeric_part(parts.next()?)?;
    let minor = parse_numeric_part(parts.next()?)?;
    let patch = parse_numeric_part(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw.trim();
    let stripped = trimmed.strip_prefix('v').unwrap_or(trimmed);
    parse_bare_semver(stripped)
}

/// Resolve the application version from a release tag override, falling back when invalid.
pub fn resolve_app_version<'a>(release_override: Option<&'a str>, fallback: &'a str) -> &'a str {
    let Some(raw) = release_override else {
        return fallback;
    };
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    if parse_bare_semver(stripped).is_some() {
        stripped
    } else {
        fallback
    }
}

/// Return the embedded release version or the crate version from Cargo metadata.
pub fn current_app_version() -> &'static str {
    resolve_app_version(
        option_env!("PIN_VAULT_RELEASE_VERSION"),
        env!("CARGO_PKG_VERSION"),
    )
}

fn parse_numeric_part(part: &str) -> Option<u64> {
    if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    part.parse::<u64>().ok()
}

/// Return `true` when `latest` is a valid `MAJOR.MINOR.PATCH` version newer than `current`.
pub fn is_newer_version(current: &str, latest: &str) -> bool {
    match (parse_semver(current), parse_semver(latest)) {
        (Some(cur), Some(lat)) => lat > cur,
        _ => false,
    }
}

/// Parse an `update-check.json` payload, rejecting invalid JSON or empty versions.
pub fn parse_update_cache(json: &str) -> Option<UpdateCache> {
    let cache: UpdateCache = serde_json::from_str(json).ok()?;
    if cache.latest_version.trim().is_empty() {
        return None;
    }
    Some(cache)
}

/// Return `true` when the cache is missing or at least `UPDATE_CHECK_TTL_SECS` old.
pub fn is_cache_stale(cache: Option<&UpdateCache>, now_epoch: u64) -> bool {
    match cache {
        None => true,
        Some(c) => now_epoch.saturating_sub(c.checked_at) >= UPDATE_CHECK_TTL_SECS,
    }
}

/// Return the cached latest version string if it is strictly newer than `current`.
pub fn available_update(current: &str, cache: Option<&UpdateCache>) -> Option<String> {
    let cache = cache?;
    if is_newer_version(current, &cache.latest_version) {
        Some(cache.latest_version.clone())
    } else {
        None
    }
}

/// Evaluate a manual update check from the updater exit status and refreshed cache.
pub fn evaluate_check_outcome(
    succeeded: bool,
    current: &str,
    cache: Option<&UpdateCache>,
) -> UpdateCheckResult {
    if !succeeded {
        return UpdateCheckResult::Failed;
    }
    let Some(cache) = cache else {
        return UpdateCheckResult::Failed;
    };
    if parse_semver(&cache.latest_version).is_none() {
        return UpdateCheckResult::Failed;
    }
    if let Some(version) = available_update(current, Some(cache)) {
        UpdateCheckResult::UpdateAvailable(version)
    } else {
        UpdateCheckResult::UpToDate
    }
}

/// Load and validate `<vault_dir>/update-check.json`, returning `None` on any error.
pub fn load_update_cache(vault_dir: &Path) -> Option<UpdateCache> {
    let path = vault_dir.join(UPDATE_CACHE_FILENAME);
    let raw = std::fs::read_to_string(path).ok()?;
    parse_update_cache(&raw)
}

fn update_check_disabled() -> bool {
    std::env::var("PIN_VAULT_NO_UPDATE_CHECK")
        .ok()
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

fn now_unix_epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn sibling_tool(name: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let candidate = exe.parent()?.join(name);
    candidate.is_file().then_some(candidate)
}

fn run_updater_check(vault_dir: &Path) -> bool {
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let program = sibling_tool("pin-vault-update.cmd")
            .unwrap_or_else(|| PathBuf::from("pin-vault-update.cmd"));
        let mut c = Command::new(program);
        c.arg("--check").creation_flags(CREATE_NO_WINDOW);
        c
    };

    #[cfg(not(windows))]
    let mut cmd = {
        let program =
            sibling_tool("pin-vault-update").unwrap_or_else(|| PathBuf::from("pin-vault-update"));
        let mut c = Command::new(program);
        c.arg("--check");
        c
    };

    cmd.env("PIN_VAULT_HOME", vault_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Spawn a detached background update check when the cache is missing or stale.
pub fn spawn_background_check_if_stale(
    vault_dir: PathBuf,
    current_version: &'static str,
) -> Option<Receiver<Option<String>>> {
    if update_check_disabled() {
        return None;
    }

    let cache = load_update_cache(&vault_dir);
    if !is_cache_stale(cache.as_ref(), now_unix_epoch()) {
        return None;
    }

    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = run_updater_check(&vault_dir);
        let refreshed = load_update_cache(&vault_dir);
        let update = available_update(current_version, refreshed.as_ref());
        let _ = tx.send(update);
    });
    Some(rx)
}

/// Spawn a detached manual update check that bypasses the 24-hour cache TTL.
pub fn spawn_manual_update_check(
    vault_dir: PathBuf,
    current_version: &'static str,
) -> Receiver<UpdateCheckResult> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let succeeded = run_updater_check(&vault_dir);
        let refreshed = load_update_cache(&vault_dir);
        let outcome = evaluate_check_outcome(succeeded, current_version, refreshed.as_ref());
        let _ = tx.send(outcome);
    });
    rx
}

/// Launch the external `pin-vault-update` tool so the user can install an update.
pub fn launch_updater() -> Result<(), String> {
    #[cfg(windows)]
    let mut cmd = {
        if let Some(ps1) = sibling_tool("pin-vault-update.ps1") {
            let mut c = Command::new("powershell.exe");
            c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
                .arg(ps1);
            c
        } else {
            let target = sibling_tool("pin-vault-update.cmd")
                .unwrap_or_else(|| PathBuf::from("pin-vault-update.cmd"));
            let mut c = Command::new("cmd.exe");
            c.args(["/C", "start", ""]).arg(target);
            c
        }
    };

    #[cfg(not(windows))]
    let mut cmd = {
        let program =
            sibling_tool("pin-vault-update").unwrap_or_else(|| PathBuf::from("pin-vault-update"));
        Command::new(program)
    };

    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("Failed to launch pin-vault-update: {err}"))
}
