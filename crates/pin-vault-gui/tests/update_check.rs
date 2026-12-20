use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use pin_vault_gui::state::{UpdateCheckStatus, VaultUiState};
use pin_vault_gui::update_check::{
    available_update, current_app_version, evaluate_check_outcome, format_display_version,
    is_cache_stale, is_newer_version, load_update_cache, parse_update_cache, resolve_app_version,
    UpdateCache, UpdateCheckResult,
};

static NEXT_DIR_ID: AtomicU64 = AtomicU64::new(1);

struct TempVaultDir {
    dir: PathBuf,
}

impl TempVaultDir {
    fn new(label: &str) -> Self {
        let id = NEXT_DIR_ID.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock after unix epoch")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "pv-update-check-{label}-{}-{id}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp vault dir");
        Self { dir }
    }

    fn path(&self) -> &Path {
        &self.dir
    }
}

impl Drop for TempVaultDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn is_newer_version_compares_semver_with_optional_v_prefix() {
    assert!(is_newer_version("2.0.0", "2.0.1"));
    assert!(is_newer_version("2.0.0", "2.1.0"));
    assert!(is_newer_version("2.0.0", "3.0.0"));
    assert!(is_newer_version("2.0.0", "v2.0.1"));
    assert!(is_newer_version("v2.0.0", "2.1.0"));
    assert!(is_newer_version("v2.0.0", "v2.0.1"));
    assert!(is_newer_version("2.9.9", "2.10.0"));
}

#[test]
fn is_newer_version_returns_false_for_equal_older_or_malformed() {
    assert!(!is_newer_version("2.0.0", "2.0.0"));
    assert!(!is_newer_version("v2.0.0", "2.0.0"));
    assert!(!is_newer_version("2.0.0", "v2.0.0"));

    assert!(!is_newer_version("2.1.0", "2.0.9"));
    assert!(!is_newer_version("2.0.1", "2.0.0"));
    assert!(!is_newer_version("3.0.0", "2.9.9"));

    assert!(!is_newer_version("", "2.0.1"));
    assert!(!is_newer_version("2.0.0", ""));
    assert!(!is_newer_version("2.0", "2.0.1"));
    assert!(!is_newer_version("2.0.0", "2.1"));
    assert!(!is_newer_version("2.0.0", "2.0.1.0"));
    assert!(!is_newer_version("2.0.0", "not-a-version"));
    assert!(!is_newer_version("2.0.0", "vv2.0.1"));
}

#[test]
fn parse_update_cache_accepts_valid_json_and_rejects_invalid() {
    let valid = r#"{"checked_at": 1700000000, "latest_version": "2.1.0"}"#;
    let parsed = parse_update_cache(valid).expect("valid cache JSON should parse");
    assert_eq!(parsed.checked_at, 1_700_000_000);
    assert_eq!(parsed.latest_version, "2.1.0");

    let with_v = r#"{"checked_at": 42, "latest_version": "v2.2.0"}"#;
    let parsed_v = parse_update_cache(with_v).expect("prefixed version JSON should parse");
    assert_eq!(parsed_v.checked_at, 42);
    assert_eq!(parsed_v.latest_version, "v2.2.0");

    assert!(parse_update_cache(r#"{"checked_at": 1700000000, "latest_version": ""}"#).is_none());
    assert!(parse_update_cache(r#"{"checked_at": 1700000000}"#).is_none());
    assert!(parse_update_cache(r#"{"latest_version": "2.1.0"}"#).is_none());
    assert!(parse_update_cache("").is_none());
    assert!(parse_update_cache("not json").is_none());
    assert!(parse_update_cache(r#"{"checked_at": "bad", "latest_version": "2.1.0"}"#).is_none());
}

#[test]
fn is_cache_stale_enforces_24h_ttl_and_handles_none_or_clock_skew() {
    assert!(is_cache_stale(None, 1_700_000_000));

    let cache = UpdateCache {
        checked_at: 1_700_000_000,
        latest_version: "2.1.0".to_string(),
    };

    assert!(!is_cache_stale(Some(&cache), 1_700_000_000));
    assert!(!is_cache_stale(Some(&cache), 1_700_000_000 + 86_399));
    assert!(is_cache_stale(Some(&cache), 1_700_000_000 + 86_400));
    assert!(is_cache_stale(Some(&cache), 1_700_000_000 + 100_000));
    assert!(!is_cache_stale(Some(&cache), 1_699_999_000));
}

#[test]
fn available_update_returns_latest_only_when_newer() {
    assert!(available_update("2.0.0", None).is_none());

    let newer = UpdateCache {
        checked_at: 1_700_000_000,
        latest_version: "2.1.0".to_string(),
    };
    assert_eq!(
        available_update("2.0.0", Some(&newer)).as_deref(),
        Some("2.1.0")
    );

    let newer_prefixed = UpdateCache {
        checked_at: 1_700_000_000,
        latest_version: "v2.1.0".to_string(),
    };
    assert_eq!(
        available_update("2.0.0", Some(&newer_prefixed)).as_deref(),
        Some("v2.1.0")
    );

    let equal = UpdateCache {
        checked_at: 1_700_000_000,
        latest_version: "2.0.0".to_string(),
    };
    assert!(available_update("2.0.0", Some(&equal)).is_none());

    let older = UpdateCache {
        checked_at: 1_700_000_000,
        latest_version: "1.9.9".to_string(),
    };
    assert!(available_update("2.0.0", Some(&older)).is_none());

    let malformed = UpdateCache {
        checked_at: 1_700_000_000,
        latest_version: "invalid".to_string(),
    };
    assert!(available_update("2.0.0", Some(&malformed)).is_none());
}

#[test]
fn load_update_cache_reads_vault_file_and_handles_missing_or_invalid() {
    let vault = TempVaultDir::new("load");
    let cache_path = vault.path().join("update-check.json");

    assert!(load_update_cache(vault.path()).is_none());

    fs::write(&cache_path, "not valid json").expect("write invalid cache");
    assert!(load_update_cache(vault.path()).is_none());

    fs::write(
        &cache_path,
        r#"{"checked_at": 1700000000, "latest_version": ""}"#,
    )
    .expect("write empty version cache");
    assert!(load_update_cache(vault.path()).is_none());

    fs::write(
        &cache_path,
        r#"{"checked_at": 1700000123, "latest_version": "2.3.4"}"#,
    )
    .expect("write valid cache");
    let loaded = load_update_cache(vault.path()).expect("valid cache file should load");
    assert_eq!(loaded.checked_at, 1_700_000_123);
    assert_eq!(loaded.latest_version, "2.3.4");
}

#[test]
fn resolve_app_version_prefers_valid_release_override_and_strips_v_prefix() {
    assert_eq!(resolve_app_version(Some("v3.2.1"), "3.1.0"), "3.2.1");
    assert_eq!(resolve_app_version(Some("V3.2.1"), "3.1.0"), "3.2.1");
    assert_eq!(resolve_app_version(Some("3.2.1"), "3.1.0"), "3.2.1");
}

#[test]
fn resolve_app_version_falls_back_when_override_is_missing_empty_or_non_semver() {
    assert_eq!(resolve_app_version(Some(""), "3.1.0"), "3.1.0");
    assert_eq!(resolve_app_version(Some("snapshot"), "3.1.0"), "3.1.0");
    assert_eq!(resolve_app_version(None, "3.1.0"), "3.1.0");
}

#[test]
fn available_update_with_resolved_release_version_avoids_self_update_loop() {
    let matching_release = UpdateCache {
        checked_at: 100,
        latest_version: "v3.2.1".into(),
    };
    assert_eq!(
        available_update(
            resolve_app_version(Some("v3.2.1"), "3.1.0"),
            Some(&matching_release),
        ),
        None
    );

    let newer_release = UpdateCache {
        checked_at: 100,
        latest_version: "v3.3.0".into(),
    };
    assert_eq!(
        available_update(
            resolve_app_version(Some("v3.2.1"), "3.1.0"),
            Some(&newer_release),
        ),
        Some("v3.3.0".into())
    );
}

#[test]
fn current_app_version_returns_valid_version_and_matches_pkg_when_unset() {
    let version = current_app_version();
    assert!(!version.is_empty());
    assert!(is_newer_version("0.0.0", version));
    if option_env!("PIN_VAULT_RELEASE_VERSION").is_none()
        && std::env::var("PIN_VAULT_RELEASE_VERSION").is_err()
    {
        assert_eq!(version, env!("CARGO_PKG_VERSION"));
    }
}

#[test]
fn format_display_version_normalizes_to_single_leading_v() {
    assert_eq!(format_display_version("3.4.1"), "v3.4.1");
    assert_eq!(format_display_version("v3.4.1"), "v3.4.1");
    assert_eq!(format_display_version("V3.4.1"), "v3.4.1");
    assert_eq!(format_display_version(" 3.4.1 "), "v3.4.1");
    assert_eq!(format_display_version(" v3.4.1 "), "v3.4.1");
}

#[test]
fn evaluate_check_outcome_classifies_available_up_to_date_and_failed() {
    let newer_bare = UpdateCache {
        checked_at: 1_700_000_000,
        latest_version: "3.5.0".to_string(),
    };
    assert_eq!(
        evaluate_check_outcome(true, "3.4.1", Some(&newer_bare)),
        UpdateCheckResult::UpdateAvailable("3.5.0".to_string())
    );

    let newer_prefixed = UpdateCache {
        checked_at: 1_700_000_000,
        latest_version: "v3.5.0".to_string(),
    };
    assert_eq!(
        evaluate_check_outcome(true, "3.4.1", Some(&newer_prefixed)),
        UpdateCheckResult::UpdateAvailable("v3.5.0".to_string())
    );

    let equal = UpdateCache {
        checked_at: 1_700_000_000,
        latest_version: "v3.4.1".to_string(),
    };
    assert_eq!(
        evaluate_check_outcome(true, "3.4.1", Some(&equal)),
        UpdateCheckResult::UpToDate
    );

    let older = UpdateCache {
        checked_at: 1_700_000_000,
        latest_version: "3.3.9".to_string(),
    };
    assert_eq!(
        evaluate_check_outcome(true, "3.4.1", Some(&older)),
        UpdateCheckResult::UpToDate
    );

    assert_eq!(
        evaluate_check_outcome(true, "3.4.1", None),
        UpdateCheckResult::Failed
    );

    let malformed = UpdateCache {
        checked_at: 1_700_000_000,
        latest_version: "not-a-version".to_string(),
    };
    assert_eq!(
        evaluate_check_outcome(true, "3.4.1", Some(&malformed)),
        UpdateCheckResult::Failed
    );

    assert_eq!(
        evaluate_check_outcome(false, "3.4.1", Some(&newer_prefixed)),
        UpdateCheckResult::Failed
    );
}

#[test]
fn apply_manual_update_check_result_updates_state_transitions() {
    let vault = TempVaultDir::new("manual-state");
    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load empty vault");

    assert_eq!(state.update_check_status, UpdateCheckStatus::Idle);
    assert!(!state.is_checking_for_updates());

    state.update_dismissed = true;
    state.apply_manual_update_check_result(UpdateCheckResult::UpdateAvailable("v3.5.0".into()));
    assert_eq!(state.available_update.as_deref(), Some("v3.5.0"));
    assert!(!state.update_dismissed);
    assert_eq!(
        state.update_check_status,
        UpdateCheckStatus::UpdateAvailable("v3.5.0".into())
    );

    state.update_dismissed = true;
    state.apply_manual_update_check_result(UpdateCheckResult::Failed);
    assert_eq!(state.available_update.as_deref(), Some("v3.5.0"));
    assert!(state.update_dismissed);
    assert_eq!(state.update_check_status, UpdateCheckStatus::Failed);

    state.apply_manual_update_check_result(UpdateCheckResult::UpToDate);
    assert!(state.available_update.is_none());
    assert_eq!(state.update_check_status, UpdateCheckStatus::UpToDate);
}
