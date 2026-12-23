use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

fn bin_path() -> &'static str {
    env!("CARGO_BIN_EXE_pin-vault")
}

fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("pv-dd-{label}-{}-{nanos}", std::process::id()));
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
fn status_command_is_gone_with_exit_64() {
    let root = temp_dir("status-gone");
    let missing = root.join("missing-vault");

    for args in [
        &["status"][..],
        &["status", "--json"],
        &["status", "--help"],
    ] {
        let out = run_cli(&missing, args);
        assert_eq!(
            out.status.code(),
            Some(64),
            "expected exit 64 for {args:?}, got {:?}",
            out.status.code()
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("pin-vault status is gone: use pin-vault list"),
            "unexpected stderr for {args:?}: {stderr}"
        );
        assert!(!missing.exists());
    }

    let _ = fs::remove_dir_all(root);
}

#[test]
fn list_missing_vault_compact_and_detailed() {
    let root = temp_dir("list-missing");
    let missing = root.join("missing-vault");

    let human = run_cli(&missing, &["list"]);
    assert_eq!(human.status.code(), Some(0));
    assert!(human.stderr.is_empty());
    assert_eq!(
        String::from_utf8_lossy(&human.stdout).trim(),
        "nothing stored yet: pin-vault add <name>"
    );
    assert!(!missing.exists());

    for args in [&["list", "--json"][..], &["list", "--detailed", "--json"]] {
        let out = run_cli(&missing, args);
        assert_eq!(out.status.code(), Some(0));
        assert!(out.stderr.is_empty());
        assert!(!missing.exists());
        let raw = &out.stdout;
        assert!(!raw.starts_with(b"\xef\xbb\xbf"));
        assert!(!raw.contains(&b'\r'));
        assert!(raw.ends_with(b"\n"));
        let parsed: Value = serde_json::from_slice(raw).unwrap();
        assert_eq!(
            parsed,
            serde_json::json!({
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
fn list_compact_vs_detailed_and_filters_without_outer_unwrap() {
    let root = temp_dir("list-modes");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();

    fs::write(vault.join("zeta.bin"), b"opaque-zeta").unwrap();
    fs::write(
        vault.join("zeta.meta"),
        br#"{"schema":2,"format":"pin-vault4","receiver_present":true,"receiver_command":"/usr/local/bin/ci-runners unlock","kind":"token","description":"Runner PAT","tags":["prod","ci"],"expects":"PAT on stdin","receiver_target":"ci-runners"}"#,
    )
    .unwrap();

    fs::write(vault.join("alpha.bin"), b"opaque-alpha").unwrap();
    fs::write(
        vault.join("alpha.meta"),
        br#"{"schema":2,"format":"pin-vault4","receiver_present":false,"receiver_command":null,"kind":"password","description":null,"tags":["local"],"expects":null,"receiver_target":null}"#,
    )
    .unwrap();

    fs::write(vault.join("no-meta.bin"), b"opaque-entry").unwrap();

    let run_no_wrap = |args: &[&str]| -> Output {
        Command::new(bin_path())
            .args(args)
            .env("PIN_VAULT_HOME", &vault)
            .env("PIN_VAULT_WRAP", "/nonexistent/wrap-must-not-run")
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };

    // Default human output is compact: NAME + DESCRIPTION only.
    let compact_human = run_no_wrap(&["list"]);
    assert_eq!(compact_human.status.code(), Some(0));
    assert!(compact_human.stderr.is_empty());
    let compact_text = String::from_utf8(compact_human.stdout).unwrap();
    let first_line = compact_text.lines().next().unwrap();
    assert!(first_line.contains("NAME"));
    assert!(first_line.contains("DESCRIPTION"));
    assert!(!first_line.contains("KIND"));
    assert!(!first_line.contains("TAGS"));
    assert!(!first_line.contains("RECV"));
    assert!(!first_line.contains("TARGET"));
    assert!(!compact_text.contains("receiver:"));
    assert!(compact_text.contains("alpha"));
    assert!(compact_text.contains("no-meta"));
    assert!(compact_text.contains("zeta"));
    assert!(compact_text.contains("Runner PAT"));

    // Default JSON output is compact: version, vault_exists, entry_count, and {name, description}.
    let compact_json_out = run_no_wrap(&["list", "--json"]);
    assert_eq!(compact_json_out.status.code(), Some(0));
    assert!(compact_json_out.stderr.is_empty());
    let compact_json: Value = serde_json::from_slice(&compact_json_out.stdout).unwrap();
    assert_eq!(
        compact_json,
        serde_json::json!({
            "version": 3,
            "vault_exists": true,
            "entry_count": 3,
            "entries": [
                {"name": "alpha", "description": null, "secret_count": 1, "receiver_count": 0, "deliverable": false},
                {"name": "no-meta", "description": null, "secret_count": null, "receiver_count": null, "deliverable": null},
                {"name": "zeta", "description": "Runner PAT", "secret_count": 1, "receiver_count": 1, "deliverable": true}
            ]
        })
    );

    // --detailed enables full metadata in human and JSON output.
    let detailed_human = run_no_wrap(&["list", "--detailed"]);
    assert_eq!(detailed_human.status.code(), Some(0));
    let detailed_text = String::from_utf8(detailed_human.stdout).unwrap();
    let detailed_header = detailed_text.lines().next().unwrap();
    assert!(detailed_header.contains("NAME"));
    assert!(detailed_header.contains("KIND"));
    assert!(detailed_header.contains("TAGS"));
    assert!(detailed_header.contains("RECV"));
    assert!(detailed_header.contains("TARGET"));
    assert!(detailed_header.contains("DESCRIPTION"));
    assert!(detailed_text.contains("  receiver: /usr/local/bin/ci-runners unlock"));

    let detailed_json_out = run_no_wrap(&["list", "--detailed", "--json"]);
    assert_eq!(detailed_json_out.status.code(), Some(0));
    let detailed_json: Value = serde_json::from_slice(&detailed_json_out.stdout).unwrap();
    assert_eq!(detailed_json["version"], 3);
    assert_eq!(detailed_json["vault_exists"], true);
    assert_eq!(detailed_json["entry_count"], 3);
    assert_eq!(detailed_json["entries"][2]["name"], "zeta");
    assert_eq!(detailed_json["entries"][2]["format"], "pin-vault4");
    assert_eq!(detailed_json["entries"][2]["receiver_present"], true);
    assert_eq!(
        detailed_json["entries"][2]["receiver_command"],
        "/usr/local/bin/ci-runners unlock"
    );
    assert_eq!(detailed_json["entries"][2]["kind"], "token");
    assert_eq!(
        detailed_json["entries"][2]["tags"],
        serde_json::json!(["ci", "prod"])
    );

    // Any filter (--name, --tag, --kind) automatically enables detailed output.
    let by_name_human = run_no_wrap(&["list", "--name", "zeta"]);
    assert_eq!(by_name_human.status.code(), Some(0));
    let by_name_text = String::from_utf8(by_name_human.stdout).unwrap();
    assert!(by_name_text.contains("KIND"));
    assert!(by_name_text.contains("  receiver: /usr/local/bin/ci-runners unlock"));
    assert!(!by_name_text.contains("alpha"));

    let by_name_json_out = run_no_wrap(&["list", "--name", "alpha", "--name", "zeta", "--json"]);
    assert_eq!(by_name_json_out.status.code(), Some(0));
    let by_name_json: Value = serde_json::from_slice(&by_name_json_out.stdout).unwrap();
    assert_eq!(by_name_json["version"], 3);
    assert_eq!(by_name_json["vault_exists"], true);
    assert_eq!(by_name_json["entry_count"], 2);
    assert_eq!(by_name_json["entries"][0]["name"], "alpha");
    assert_eq!(by_name_json["entries"][0]["kind"], "password");
    assert_eq!(by_name_json["entries"][1]["name"], "zeta");
    assert_eq!(by_name_json["entries"][1]["receiver_target"], "ci-runners");

    let by_tag_json_out = run_no_wrap(&["list", "--tag", "ci", "--json"]);
    assert_eq!(by_tag_json_out.status.code(), Some(0));
    let by_tag_json: Value = serde_json::from_slice(&by_tag_json_out.stdout).unwrap();
    assert_eq!(by_tag_json["entry_count"], 1);
    assert_eq!(by_tag_json["entries"][0]["name"], "zeta");
    assert_eq!(
        by_tag_json["entries"][0]["receiver_command"],
        "/usr/local/bin/ci-runners unlock"
    );

    let by_kind_human = run_no_wrap(&["list", "--kind", "token"]);
    assert_eq!(by_kind_human.status.code(), Some(0));
    let by_kind_text = String::from_utf8(by_kind_human.stdout).unwrap();
    assert!(by_kind_text.contains("TARGET"));
    assert!(by_kind_text.contains("  receiver: /usr/local/bin/ci-runners unlock"));

    let no_match = run_no_wrap(&["list", "--name", "missing"]);
    assert_eq!(no_match.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&no_match.stdout).trim(),
        "no matching entries"
    );

    let bad_name = run_no_wrap(&["list", "--name", "../bad"]);
    assert_eq!(bad_name.status.code(), Some(64));

    let _ = fs::remove_dir_all(root);
}

#[test]
fn dashdash_usage_errors_for_add_and_update() {
    let root = temp_dir("dd-usage");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();

    for bad_args in [
        &["add", "gate", "--"][..],
        &["update", "gate", "--"],
        &["add", "gate", "--receiver", "/bin/cat", "--", "/bin/cat"],
        &[
            "add",
            "gate",
            "--receiver-arg",
            "/bin/cat",
            "--",
            "/bin/cat",
        ],
        &[
            "update",
            "gate",
            "--receiver",
            "/bin/cat",
            "--",
            "/bin/cat",
        ],
        &[
            "update",
            "gate",
            "--receiver-arg",
            "/bin/cat",
            "--",
            "/bin/cat",
        ],
        &["update", "gate", "--token", "--", "/bin/cat"],
    ] {
        let out = run_cli(&vault, bad_args);
        assert_eq!(
            out.status.code(),
            Some(64),
            "expected exit 64 for {bad_args:?}, got {:?}, stderr={}",
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    let _ = fs::remove_dir_all(root);
}

#[cfg(all(unix, feature = "test-seams"))]
mod unix_dashdash_e2e {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn write_exec(path: &Path, content: &str) {
        fs::write(path, content).unwrap();
        let mut perms = fs::metadata(path).unwrap().permissions();
        perms.set_mode(0o700);
        fs::set_permissions(path, perms).unwrap();
    }

    fn run_with_fd7(
        home: &Path,
        wrap: &Path,
        args: &[&str],
        fd7_input: &str,
    ) -> Output {
        let fd7_file = home.parent().unwrap().join("fd7.in");
        fs::write(&fd7_file, fd7_input).unwrap();

        let mut cmd = Command::new("/bin/sh");
        cmd.arg("-c")
            .arg(r#"bin="$1"; shift; exec "$bin" "$@" 7<"$PV_FD7_FILE""#)
            .arg("sh")
            .arg(bin_path())
            .args(args)
            .env("PIN_VAULT_HOME", home)
            .env("PIN_VAULT_WRAP", wrap)
            .env("PIN_VAULT_INPUT_FD", "7")
            .env("PIN_VAULT_TEST_KDF_MEM_KIB", "1024")
            .env("PIN_VAULT_TEST_KDF_ITERS", "1")
            .env("PIN_VAULT_TEST_KDF_PAR", "1")
            .env("PV_FD7_FILE", &fd7_file)
            .stdin(Stdio::null());
        cmd.output().unwrap()
    }

    #[test]
    fn dashdash_add_update_and_help_passthrough() {
        let root = temp_dir("dd-e2e");
        let vault = root.join("vault");
        let wrap = root.join("mock-wrap.sh");
        let recv = root.join("mock-recv.sh");
        let argv_log = root.join("recv.argv");
        let secret_log = root.join("recv.secret");

        write_exec(
            &wrap,
            "#!/bin/sh\ncase \"$1\" in\n  wrap) printf 'MOCKW1'; cat ;;\n  unwrap) dd bs=6 skip=1 2>/dev/null ;;\n  *) exit 2 ;;\nesac\n",
        );
        write_exec(
            &recv,
            &format!(
                "#!/bin/sh\n: > \"{}\"\nfor a in \"$@\"; do printf '%s\\n' \"$a\" >> \"{}\"; done\ncat > \"{}\"\n",
                argv_log.display(),
                argv_log.display(),
                secret_log.display(),
            ),
        );

        let recv_str = recv.to_string_lossy().to_string();
        let pin = "dashdash-pin-123";

        // add with -- passes --help and -h to receiver_argv instead of showing pin-vault help.
        let add_out = run_with_fd7(
            &vault,
            &wrap,
            &[
                "add",
                "dd-entry",
                "--note",
                "",
                "--description",
                "Dashdash test",
                "--",
                &recv_str,
                "--help",
                "-h",
                "--flag",
                "arg with spaces",
            ],
            &format!("{pin}\n{pin}\nsecret-dd-1\n"),
        );
        assert_eq!(
            add_out.status.code(),
            Some(0),
            "stderr={}",
            String::from_utf8_lossy(&add_out.stderr)
        );
        assert!(String::from_utf8_lossy(&add_out.stdout).contains("stored dd-entry"));

        let list_out = run_cli(&vault, &["list", "--name", "dd-entry", "--json"]);
        assert_eq!(list_out.status.code(), Some(0));
        let list_json: Value = serde_json::from_slice(&list_out.stdout).unwrap();
        assert_eq!(list_json["entries"][0]["receiver_present"], true);
        let cmd_str = list_json["entries"][0]["receiver_command"]
            .as_str()
            .unwrap();
        assert!(cmd_str.contains("--help"));
        assert!(cmd_str.contains("-h"));

        let unlock1 = run_with_fd7(&vault, &wrap, &["unlock", "dd-entry"], &format!("{pin}\n"));
        assert_eq!(unlock1.status.code(), Some(0));
        assert_eq!(fs::read_to_string(&secret_log).unwrap(), "secret-dd-1");
        assert_eq!(
            fs::read_to_string(&argv_log).unwrap(),
            "--help\n-h\n--flag\narg with spaces\n"
        );

        // update with -- passes -h to receiver_argv instead of showing pin-vault help.
        let upd_out = run_with_fd7(
            &vault,
            &wrap,
            &["update", "dd-entry", "--", &recv_str, "-h", "--updated"],
            &format!("{pin}\n"),
        );
        assert_eq!(
            upd_out.status.code(),
            Some(0),
            "stderr={}",
            String::from_utf8_lossy(&upd_out.stderr)
        );

        let unlock2 = run_with_fd7(&vault, &wrap, &["unlock", "dd-entry"], &format!("{pin}\n"));
        assert_eq!(unlock2.status.code(), Some(0));
        assert_eq!(fs::read_to_string(&secret_log).unwrap(), "secret-dd-1");
        assert_eq!(fs::read_to_string(&argv_log).unwrap(), "-h\n--updated\n");

        let _ = fs::remove_dir_all(root);
    }
}
