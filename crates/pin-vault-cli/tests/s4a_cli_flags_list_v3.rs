#[allow(dead_code)]
#[path = "../src/cli.rs"]
mod cli;
#[allow(dead_code)]
#[path = "../src/io_seams.rs"]
mod io_seams;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use cli::{parse_args, CommandKind};
use pin_vault_core::{CoreError, ExitCode};
use serde_json::{json, Value};

fn bin_path() -> &'static str {
    env!("CARGO_BIN_EXE_pin-vault")
}

fn s(items: &[&str]) -> Vec<String> {
    items.iter().map(|x| (*x).to_string()).collect()
}

fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("pv-s4a-{label}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn run_cli(home: &Path, args: &[&str]) -> Output {
    Command::new(bin_path())
        .args(args)
        .env("PIN_VAULT_HOME", home)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

#[test]
fn parses_entity_and_entity_slash_key_addresses() {
    assert!(matches!(
        parse_args(&s(&["add", "ci-runners"])),
        Ok(CommandKind::Add(_))
    ));
    assert!(matches!(
        parse_args(&s(&["add", "ci-runners/api-token"])),
        Ok(CommandKind::Add(_))
    ));
    assert!(matches!(
        parse_args(&s(&["get", "ci-runners"])),
        Ok(CommandKind::Get(_))
    ));
    assert!(matches!(
        parse_args(&s(&["get", "ci-runners/api-token"])),
        Ok(CommandKind::Get(_))
    ));
    assert!(matches!(
        parse_args(&s(&["update", "ci-runners", "--note", "ok"])),
        Ok(CommandKind::Update(_))
    ));
    assert!(matches!(
        parse_args(&s(&["update", "ci-runners/api-token", "--token"])),
        Ok(CommandKind::Update(_))
    ));

    for bad in [
        "a/b/c",
        "ci-runners/",
        "/api-token",
        "ci-runners/bad key",
        "ci-runners/-leading",
        "ci-runners/key;bad",
        "../escape/key",
        "ci-runners/../key",
    ] {
        for cmd in [
            vec!["add", bad],
            vec!["get", bad],
            vec!["update", bad, "--token"],
        ] {
            let err = parse_args(&s(&cmd)).expect_err(&format!("expected Usage error for {cmd:?}"));
            assert_eq!(err.code, ExitCode::Usage, "unexpected code for {cmd:?}");
        }
    }
}

#[test]
fn parses_slice_4a_cli_flags_and_rejects_invalid_values() {
    assert!(matches!(
        parse_args(&s(&[
            "add",
            "github-work",
            "--login",
            "alice-work",
            "--service",
            "github.com",
            "--attr",
            "env=prod",
            "--attr",
            "team=core",
            "--delivery-format",
            "json",
            "--receiver-target",
            "runner-eu",
        ])),
        Ok(CommandKind::Add(_))
    ));

    for fmt in ["auto", "raw", "json"] {
        assert!(
            matches!(
                parse_args(&s(&["add", "svc", "--delivery-format", fmt])),
                Ok(CommandKind::Add(_))
            ),
            "expected --delivery-format {fmt} to parse on add"
        );
        assert!(
            matches!(
                parse_args(&s(&["update", "svc", "--delivery-format", fmt])),
                Ok(CommandKind::Update(_))
            ),
            "expected --delivery-format {fmt} to parse on update"
        );
    }

    for args in [
        vec!["update", "ci-runners", "--link", "api-key:host-eu"],
        vec!["update", "ci-runners", "--unlink", "api-key:host-eu"],
        vec!["update", "ci-runners", "--link-all", "host-ap"],
        vec!["update", "ci-runners", "--remove-secret", "api-key"],
        vec!["update", "ci-runners", "--remove-secret", "api-key", "--force"],
        vec!["update", "ci-runners", "--receiver-target", "legacy-main"],
        vec![
            "update",
            "github-work",
            "--login",
            "alice-work",
            "--service",
            "example.com",
            "--attr",
            "region=eu",
        ],
    ] {
        assert!(
            matches!(parse_args(&s(&args)), Ok(CommandKind::Update(_))),
            "expected valid update flags for {args:?}"
        );
    }

    for bad in [
        vec!["add", "svc", "--delivery-format", "xml"],
        vec!["update", "svc", "--delivery-format", "yaml"],
        vec!["add", "svc", "--attr", "missing-equals"],
        vec!["add", "svc", "--attr", "BADKEY=value"],
        vec!["add", "svc", "--attr", "env="],
        vec!["update", "svc", "--link", "missing-colon"],
        vec!["update", "svc", "--link", ":host-eu"],
        vec!["update", "svc", "--link", "api-key:"],
        vec!["update", "svc", "--unlink", "missing-colon"],
        vec!["update", "svc", "--remove-secret", ""],
    ] {
        let err = parse_args(&s(&bad)).expect_err(&format!("expected Usage error for {bad:?}"));
        assert_eq!(err.code, ExitCode::Usage, "unexpected code for {bad:?}");
    }
}

#[test]
fn io_context_pick_secret_seam_behaves_deterministically() {
    let mut io_empty = io_seams::IoContext::from_env().unwrap();
    let empty_err = io_empty
        .pick_secret(&[])
        .expect_err("empty secret key list must fail");
    assert!(matches!(empty_err, CoreError::NotFound(_)));

    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::io::AsRawFd;

        let root = temp_dir("pick-secret");
        let input_path = root.join("input.txt");
        let mut writer = fs::File::create(&input_path).unwrap();
        writeln!(writer, "2").unwrap();
        writer.flush().unwrap();
        drop(writer);

        let reader = fs::File::open(&input_path).unwrap();
        let prev = std::env::var_os("PIN_VAULT_INPUT_FD");
        std::env::set_var("PIN_VAULT_INPUT_FD", reader.as_raw_fd().to_string());

        let mut io = io_seams::IoContext::from_env().unwrap();
        let keys = s(&["alpha", "beta", "gamma"]);
        let picked = io.pick_secret(&keys).unwrap();
        assert_eq!(picked, "beta");

        match prev {
            Some(val) => std::env::set_var("PIN_VAULT_INPUT_FD", val),
            None => std::env::remove_var("PIN_VAULT_INPUT_FD"),
        }
        let _ = fs::remove_dir_all(root);
    }
}

#[test]
fn list_json_v3_missing_vault_returns_version_3() {
    let root = temp_dir("list-v3-missing");
    let missing = root.join("missing-vault");

    for args in [&["list", "--json"][..], &["list", "--detailed", "--json"]] {
        let out = run_cli(&missing, args);
        assert_eq!(out.status.code(), Some(0));
        assert!(out.stderr.is_empty());
        let parsed: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(
            parsed,
            json!({
                "version": 3,
                "vault_exists": false,
                "entry_count": 0,
                "entries": []
            })
        );
    }

    let _ = fs::remove_dir_all(root);
}

#[test]
fn list_json_v3_compact_uses_null_counts_for_missing_or_corrupt_meta() {
    let root = temp_dir("list-v3-compact");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();

    fs::write(vault.join("composite.bin"), b"opaque").unwrap();
    fs::write(
        vault.join("composite.meta"),
        br#"{
            "schema": 3,
            "format": "pin-vault4",
            "receiver_present": true,
            "kind": "token",
            "description": "Runner tokens",
            "tags": ["ci"],
            "secrets": [
                {"key": "alpha", "kind": "token", "description": null, "tags": [], "expects": null},
                {"key": "zeta", "kind": "token", "description": null, "tags": [], "expects": null}
            ],
            "attributes": {"login": "alice-work", "service": "github.com"},
            "receivers": [
                {"target": "host-eu", "command": "/bin/cat", "tags": [], "binding": {"mode": "all"}, "payload_mode": "json"},
                {"target": "host-us", "command": "/bin/cat", "tags": [], "binding": {"mode": "keys", "keys": ["zeta"]}, "payload_mode": "raw"}
            ]
        }"#,
    )
    .unwrap();

    fs::write(vault.join("missing-meta.bin"), b"opaque").unwrap();

    fs::write(vault.join("corrupt-meta.bin"), b"opaque").unwrap();
    fs::write(vault.join("corrupt-meta.meta"), b"{not valid json").unwrap();

    let out = run_cli(&vault, &["list", "--json"]);
    assert_eq!(out.status.code(), Some(0));
    let parsed: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(parsed["version"], 3);
    assert_eq!(parsed["vault_exists"], true);
    assert_eq!(parsed["entry_count"], 3);

    let entries = parsed["entries"].as_array().unwrap();
    let composite = entries.iter().find(|e| e["name"] == "composite").unwrap();
    assert_eq!(composite["secret_count"], 2);
    assert_eq!(composite["receiver_count"], 2);
    assert_eq!(composite["deliverable"], true);

    for name in ["missing-meta", "corrupt-meta"] {
        let entry = entries.iter().find(|e| e["name"] == name).unwrap();
        assert!(
            entry["secret_count"].is_null(),
            "{name} secret_count must be null, got {}",
            entry["secret_count"]
        );
        assert!(
            entry["receiver_count"].is_null(),
            "{name} receiver_count must be null, got {}",
            entry["receiver_count"]
        );
        assert!(
            entry["deliverable"].is_null(),
            "{name} deliverable must be null, got {}",
            entry["deliverable"]
        );
    }

    let _ = fs::remove_dir_all(root);
}

#[test]
fn list_json_v3_detailed_includes_secrets_attributes_and_sorted_links() {
    let root = temp_dir("list-v3-detailed");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();

    fs::write(vault.join("ci-runners.bin"), b"opaque").unwrap();
    fs::write(
        vault.join("ci-runners.meta"),
        br#"{
            "schema": 3,
            "format": "pin-vault4",
            "receiver_present": true,
            "kind": "token",
            "description": "CI tokens",
            "tags": ["ci"],
            "secrets": [
                {"key": "zeta", "kind": "token", "description": null, "tags": [], "expects": null},
                {"key": "alpha", "kind": "token", "description": null, "tags": [], "expects": null}
            ],
            "attributes": {"service": "github.com", "login": "alice-work"},
            "receivers": [
                {"target": "host-us", "command": "/bin/cat", "tags": [], "binding": {"mode": "keys", "keys": ["zeta"]}, "payload_mode": "raw"},
                {"target": "host-eu", "command": "/bin/cat", "tags": [], "binding": {"mode": "all"}, "payload_mode": "json"},
                {"target": "host-ap", "command": "/bin/cat", "tags": [], "binding": {"mode": "keys", "keys": ["alpha", "zeta"]}, "payload_mode": "auto"}
            ]
        }"#,
    )
    .unwrap();

    let out = run_cli(&vault, &["list", "--detailed", "--json"]);
    assert_eq!(out.status.code(), Some(0));
    let parsed: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(parsed["version"], 3);
    assert_eq!(parsed["entry_count"], 1);

    let entry = &parsed["entries"][0];
    assert_eq!(entry["name"], "ci-runners");
    assert_eq!(
        entry["attributes"],
        json!({"login": "alice-work", "service": "github.com"})
    );
    assert_eq!(entry["secrets"].as_array().unwrap().len(), 2);
    assert_eq!(
        entry["links"],
        json!([
            {"secret_key": "alpha", "receiver_target": "host-ap"},
            {"secret_key": "alpha", "receiver_target": "host-eu"},
            {"secret_key": "zeta", "receiver_target": "host-ap"},
            {"secret_key": "zeta", "receiver_target": "host-eu"},
            {"secret_key": "zeta", "receiver_target": "host-us"}
        ])
    );

    let _ = fs::remove_dir_all(root);
}
