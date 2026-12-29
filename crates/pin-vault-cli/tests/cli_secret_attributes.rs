#[cfg(all(unix, feature = "test-seams"))]
mod unix_e2e {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Output, Stdio};
    use std::time::{SystemTime, UNIX_EPOCH};

    use serde_json::{json, Value};

    fn bin_path() -> &'static str {
        env!("CARGO_BIN_EXE_pin-vault")
    }

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "pv-secret-attrs-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_exec(path: &Path, content: &str) {
        fs::write(path, content).unwrap();
        let mut perms = fs::metadata(path).unwrap().permissions();
        perms.set_mode(0o700);
        fs::set_permissions(path, perms).unwrap();
    }

    fn write_mock_wrap(path: &Path) {
        write_exec(
            path,
            "#!/bin/sh\ncase \"$1\" in\n  wrap) printf 'MOCKW1'; cat ;;\n  unwrap) dd bs=6 skip=1 2>/dev/null ;;\n  *) exit 2 ;;\nesac\n",
        );
    }

    fn run_cli(home: &Path, args: &[&str]) -> Output {
        Command::new(bin_path())
            .args(args)
            .env("PIN_VAULT_HOME", home)
            .env("PIN_VAULT_WRAP", "/nonexistent/wrap-must-not-run")
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    fn run_with_fds(
        vault: &Path,
        wrap: &Path,
        args: &[&str],
        input_lines: &str,
        stdin_bytes: Option<&[u8]>,
    ) -> Output {
        let scratch = temp_dir("fd");
        let in_path = scratch.join("input.txt");
        fs::write(&in_path, input_lines).unwrap();
        let stdin_path = scratch.join("stdin.bin");
        if let Some(bytes) = stdin_bytes {
            fs::write(&stdin_path, bytes).unwrap();
        }

        let stdin_redir = if stdin_bytes.is_some() {
            format!("<\"{}\"", stdin_path.display())
        } else {
            "</dev/null".to_string()
        };
        let script = format!(
            "exec 7<\"{}\"\nexport PIN_VAULT_INPUT_FD=7\nexec \"$@\" {stdin_redir}\n",
            in_path.display()
        );

        let out = Command::new("/bin/sh")
            .arg("-c")
            .arg(&script)
            .arg("sh")
            .arg(bin_path())
            .args(args)
            .env("PIN_VAULT_HOME", vault)
            .env("PIN_VAULT_WRAP", wrap)
            .env("PIN_VAULT_TEST_KDF", "fast")
            .env("PIN_VAULT_TEST_ITER", "1000")
            .output()
            .unwrap();
        let _ = fs::remove_dir_all(scratch);
        out
    }

    fn list_detailed_entry(vault: &Path, name: &str) -> Value {
        let out = run_cli(vault, &["list", "--detailed", "--json"]);
        assert_eq!(
            out.status.code(),
            Some(0),
            "list failed: stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
        let parsed: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(parsed["version"], 3);
        parsed["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["name"] == name)
            .cloned()
            .unwrap_or_else(|| panic!("entry {name} not found in {parsed}"))
    }

    fn find_secret<'a>(entry: &'a Value, key: &str) -> &'a Value {
        entry["secrets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["key"] == key)
            .unwrap_or_else(|| panic!("secret {key} not found in {entry}"))
    }

    fn secret_attrs_or_empty(secret: &Value) -> Value {
        secret
            .get("attributes")
            .cloned()
            .unwrap_or_else(|| json!({}))
    }

    #[test]
    fn add_composite_stores_attributes_on_secret_and_leaves_entry_attributes_empty() {
        let root = temp_dir("add-composite");
        let vault = root.join("vault");
        let wrap = root.join("wrap.sh");
        write_mock_wrap(&wrap);
        let pin = "secret-attr-pin-1";

        let add = run_with_fds(
            &vault,
            &wrap,
            &[
                "add",
                "creds/github",
                "--stdin",
                "--note",
                "composite add test",
                "--service",
                "github.com",
                "--login",
                "alice@example.test",
                "--attr",
                "env=prod",
                "--attr",
                "team=core",
            ],
            &format!("{pin}\n{pin}\n\n"),
            Some(b"gh-token-value"),
        );
        assert_eq!(
            add.status.code(),
            Some(0),
            "add stderr={}",
            String::from_utf8_lossy(&add.stderr)
        );

        let entry = list_detailed_entry(&vault, "creds");
        assert_eq!(
            entry["attributes"],
            json!({}),
            "entry-level attributes must stay empty for composite add"
        );
        let secret = find_secret(&entry, "github");
        assert_eq!(
            secret["attributes"],
            json!({
                "env": "prod",
                "login": "alice@example.test",
                "service": "github.com",
                "team": "core",
            })
        );

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn add_plain_entry_preserves_entry_level_attributes() {
        let root = temp_dir("add-plain");
        let vault = root.join("vault");
        let wrap = root.join("wrap.sh");
        write_mock_wrap(&wrap);
        let pin = "secret-attr-pin-2";

        let add = run_with_fds(
            &vault,
            &wrap,
            &[
                "add",
                "single-entry",
                "--stdin",
                "--note",
                "plain add test",
                "--service",
                "gitlab.example.test",
                "--login",
                "bob@example.com",
                "--attr",
                "env=staging",
            ],
            &format!("{pin}\n{pin}\n\n"),
            Some(b"single-token-value"),
        );
        assert_eq!(
            add.status.code(),
            Some(0),
            "add stderr={}",
            String::from_utf8_lossy(&add.stderr)
        );

        let entry = list_detailed_entry(&vault, "single-entry");
        assert_eq!(
            entry["attributes"],
            json!({
                "env": "staging",
                "login": "bob@example.com",
                "service": "gitlab.example.test",
            })
        );
        for secret in entry["secrets"].as_array().unwrap() {
            assert_eq!(
                secret_attrs_or_empty(secret),
                json!({}),
                "plain add must not copy entry attributes onto secret records"
            );
        }

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn update_composite_with_token_merges_secret_attributes_without_overwriting_others_or_entry() {
        let root = temp_dir("update-with-token");
        let vault = root.join("vault");
        let wrap = root.join("wrap.sh");
        write_mock_wrap(&wrap);
        let pin = "secret-attr-pin-3";

        let add = run_with_fds(
            &vault,
            &wrap,
            &[
                "add",
                "bundle/alpha",
                "--stdin",
                "--note",
                "bundle test",
                "--service",
                "github.com",
                "--login",
                "alice@example.test",
                "--attr",
                "env=prod",
            ],
            &format!("{pin}\n{pin}\n\n"),
            Some(b"alpha-v1"),
        );
        assert_eq!(
            add.status.code(),
            Some(0),
            "add stderr={}",
            String::from_utf8_lossy(&add.stderr)
        );

        let set_root = run_with_fds(
            &vault,
            &wrap,
            &["update", "bundle", "--attr", "owner=platform"],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(
            set_root.status.code(),
            Some(0),
            "set root attr stderr={}",
            String::from_utf8_lossy(&set_root.stderr)
        );

        let add_beta = run_with_fds(
            &vault,
            &wrap,
            &[
                "update",
                "bundle/beta",
                "--token",
                "--stdin",
                "--service",
                "gitlab.example.test",
                "--login",
                "bob@example.com",
                "--attr",
                "env=dev",
            ],
            &format!("{pin}\n"),
            Some(b"beta-v1"),
        );
        assert_eq!(
            add_beta.status.code(),
            Some(0),
            "update beta stderr={}",
            String::from_utf8_lossy(&add_beta.stderr)
        );

        let merge_alpha = run_with_fds(
            &vault,
            &wrap,
            &[
                "update",
                "bundle/alpha",
                "--token",
                "--stdin",
                "--attr",
                "tier=gold",
            ],
            &format!("{pin}\n"),
            Some(b"alpha-v2"),
        );
        assert_eq!(
            merge_alpha.status.code(),
            Some(0),
            "merge alpha stderr={}",
            String::from_utf8_lossy(&merge_alpha.stderr)
        );

        let entry = list_detailed_entry(&vault, "bundle");
        assert_eq!(entry["attributes"], json!({"owner": "platform"}));
        assert_eq!(
            find_secret(&entry, "alpha")["attributes"],
            json!({
                "env": "prod",
                "login": "alice@example.test",
                "service": "github.com",
                "tier": "gold",
            })
        );
        assert_eq!(
            find_secret(&entry, "beta")["attributes"],
            json!({
                "env": "dev",
                "login": "bob@example.com",
                "service": "gitlab.example.test",
            })
        );

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn update_composite_metadata_only_updates_existing_and_rejects_missing_key() {
        let root = temp_dir("update-meta-only");
        let vault = root.join("vault");
        let wrap = root.join("wrap.sh");
        write_mock_wrap(&wrap);
        let pin = "secret-attr-pin-4";

        let add = run_with_fds(
            &vault,
            &wrap,
            &[
                "add",
                "acct/primary",
                "--stdin",
                "--note",
                "meta-only test",
                "--service",
                "github.com",
                "--login",
                "alice@example.test",
                "--attr",
                "env=prod",
            ],
            &format!("{pin}\n{pin}\n\n"),
            Some(b"primary-secret"),
        );
        assert_eq!(
            add.status.code(),
            Some(0),
            "add stderr={}",
            String::from_utf8_lossy(&add.stderr)
        );

        let update_ok = run_with_fds(
            &vault,
            &wrap,
            &[
                "update",
                "acct/primary",
                "--service",
                "github.example.com",
                "--login",
                "alice-new@example.test",
                "--attr",
                "tier=p1",
            ],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(
            update_ok.status.code(),
            Some(0),
            "metadata-only update stderr={}",
            String::from_utf8_lossy(&update_ok.stderr)
        );

        let before_missing = list_detailed_entry(&vault, "acct");
        assert_eq!(before_missing["attributes"], json!({}));
        assert_eq!(
            find_secret(&before_missing, "primary")["attributes"],
            json!({
                "env": "prod",
                "login": "alice-new@example.test",
                "service": "github.example.com",
                "tier": "p1",
            })
        );

        let update_missing = run_with_fds(
            &vault,
            &wrap,
            &[
                "update",
                "acct/nonexistent",
                "--service",
                "bad.example.test",
                "--login",
                "ghost@example.test",
                "--attr",
                "foo=bar",
            ],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(
            update_missing.status.code(),
            Some(66),
            "missing key metadata-only update must exit 66 (NotFound); stdout={} stderr={}",
            String::from_utf8_lossy(&update_missing.stdout),
            String::from_utf8_lossy(&update_missing.stderr)
        );

        let after_missing = list_detailed_entry(&vault, "acct");
        assert_eq!(
            after_missing, before_missing,
            "failed metadata-only update must not modify the entry"
        );

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn list_detailed_json_and_text_render_per_secret_attributes_sorted() {
        let root = temp_dir("list-detailed");
        let vault = root.join("vault");
        let wrap = root.join("wrap.sh");
        write_mock_wrap(&wrap);
        let pin = "secret-attr-pin-5";

        let add = run_with_fds(
            &vault,
            &wrap,
            &[
                "add",
                "suite/with-attrs",
                "--stdin",
                "--note",
                "list detailed test",
                "--attr",
                "z_key=last",
                "--service",
                "api.example.test",
                "--login",
                "user@example.test",
                "--attr",
                "a_key=first",
            ],
            &format!("{pin}\n{pin}\n\n"),
            Some(b"secret-with-attrs"),
        );
        assert_eq!(
            add.status.code(),
            Some(0),
            "add stderr={}",
            String::from_utf8_lossy(&add.stderr)
        );

        let add_plain = run_with_fds(
            &vault,
            &wrap,
            &["update", "suite/plain", "--token", "--stdin"],
            &format!("{pin}\n"),
            Some(b"secret-plain"),
        );
        assert_eq!(
            add_plain.status.code(),
            Some(0),
            "update plain stderr={}",
            String::from_utf8_lossy(&add_plain.stderr)
        );

        let entry = list_detailed_entry(&vault, "suite");
        assert_eq!(
            find_secret(&entry, "with-attrs")["attributes"],
            json!({
                "a_key": "first",
                "login": "user@example.test",
                "service": "api.example.test",
                "z_key": "last",
            })
        );
        assert_eq!(
            secret_attrs_or_empty(find_secret(&entry, "plain")),
            json!({})
        );

        let text_out = run_cli(&vault, &["list", "--detailed"]);
        assert_eq!(
            text_out.status.code(),
            Some(0),
            "list --detailed stderr={}",
            String::from_utf8_lossy(&text_out.stderr)
        );
        let stdout = String::from_utf8(text_out.stdout).unwrap();
        let expected_line = "  secret [with-attrs]: a_key=first login=user@example.test service=api.example.test z_key=last";
        assert!(
            stdout.lines().any(|line| line == expected_line),
            "expected line {expected_line:?} in stdout:\n{stdout}"
        );
        assert!(
            !stdout.contains("  secret [plain]:"),
            "secret without attributes must not print a secret attribute line:\n{stdout}"
        );

        let _ = fs::remove_dir_all(root);
    }
}
