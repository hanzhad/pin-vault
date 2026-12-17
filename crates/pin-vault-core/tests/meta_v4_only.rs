use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use pin_vault_core::{EntryFormat, EntryMetadata, MetaStore};

static COUNTER: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "pin-vault-meta-v4-only-{}-{}-{n}",
        label,
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn entry_format_accepts_only_pin_vault4() {
    assert_eq!(EntryFormat::parse("pin-vault4"), Some(EntryFormat::PinVault4));
    assert_eq!(EntryFormat::PinVault4.as_str(), "pin-vault4");

    assert_eq!(EntryFormat::parse("pin-vault1"), None);
    assert_eq!(EntryFormat::parse("pin-vault2"), None);
    assert_eq!(EntryFormat::parse("pin-vault3"), None);
    assert_eq!(EntryFormat::parse("pin-vault5"), None);
    assert_eq!(EntryFormat::parse(""), None);
}

#[test]
fn v1_ini_meta_is_unrecognized_while_v2_json_parses_cleanly() {
    assert!(EntryMetadata::parse_bytes(b"receiver_present=1\nformat=pin-vault3\n").is_none());
    assert!(EntryMetadata::parse_bytes(b"receiver_present=0\n").is_none());
    assert!(EntryMetadata::parse_bytes(b"receiver_present=1\nformat=pin-vault1\n").is_none());

    let v2_json = br#"{"schema":2,"format":"pin-vault4","receiver_present":true,"receiver_command":"/usr/bin/env cat","kind":"token","description":"CI token","tags":["ci"],"expects":"token","receiver_target":"runner"}"#;
    let parsed = EntryMetadata::parse_bytes(v2_json).expect("valid v2 JSON meta must parse");
    assert_eq!(parsed.schema, 2);
    assert_eq!(parsed.format.as_deref(), Some("pin-vault4"));
    assert_eq!(parsed.receiver_present, Some(true));
    assert_eq!(parsed.receiver_command.as_deref(), Some("/usr/bin/env cat"));
    assert_eq!(parsed.kind.as_deref(), Some("token"));
    assert_eq!(parsed.description.as_deref(), Some("CI token"));
    assert_eq!(parsed.tags, vec!["ci"]);
    assert_eq!(parsed.expects.as_deref(), Some("token"));
    assert_eq!(parsed.receiver_target.as_deref(), Some("runner"));
}

#[test]
fn meta_store_treats_v1_ini_sidecar_as_missing_metadata() {
    let dir = temp_dir("list");
    fs::write(dir.join("legacy-meta.bin"), b"opaque").unwrap();
    fs::write(
        dir.join("legacy-meta.meta"),
        b"receiver_present=1\nformat=pin-vault3\n",
    )
    .unwrap();

    fs::write(dir.join("modern.bin"), b"opaque").unwrap();
    fs::write(
        dir.join("modern.meta"),
        br#"{"schema":2,"format":"pin-vault4","receiver_present":true,"receiver_command":null,"kind":"token","description":"Modern","tags":[],"expects":null,"receiver_target":null}"#,
    )
    .unwrap();

    let entries = MetaStore::list_entries(&dir).unwrap();
    assert_eq!(entries.len(), 2);

    assert_eq!(entries[0].name, "legacy-meta");
    assert_eq!(entries[0].format, None);
    assert_eq!(entries[0].receiver_present, None);

    assert_eq!(entries[1].name, "modern");
    assert_eq!(entries[1].format.as_deref(), Some("pin-vault4"));
    assert_eq!(entries[1].receiver_present, Some(true));
    assert_eq!(entries[1].description.as_deref(), Some("Modern"));

    let _ = fs::remove_dir_all(dir);
}
