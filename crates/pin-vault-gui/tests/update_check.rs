use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use pin_vault_gui::update_check::{
    available_update, is_cache_stale, is_newer_version, load_update_cache, parse_update_cache,
    UpdateCache,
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
