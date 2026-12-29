use std::fs;
use std::path::PathBuf;

#[test]
fn store_entry_auto_is_removed_from_cli_sources() {
    let src_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut stack = vec![src_dir];
    let mut hits = Vec::new();

    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                let text = fs::read_to_string(&path).unwrap();
                if text.contains("store_entry_auto") {
                    hits.push(path.display().to_string());
                }
            }
        }
    }

    assert!(
        hits.is_empty(),
        "store_entry_auto must be removed from crates/pin-vault-cli/src/, found in: {hits:?}"
    );
}

#[cfg(all(unix, feature = "test-seams"))]
mod unix_e2e {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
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
        let dir =
            std::env::temp_dir().join(format!("pv-s4b-{label}-{}-{nanos}", std::process::id()));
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

    fn write_mock_receiver(script: &Path, payload_log: &Path) {
        write_exec(
            script,
            &format!("#!/bin/sh\ncat > \"{}\"\n", payload_log.display()),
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

    fn has_link(entry: &Value, secret_key: &str, receiver_target: &str) -> bool {
        entry["links"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["secret_key"] == secret_key && l["receiver_target"] == receiver_target)
    }

    #[test]
    fn composite_entity_create_update_with_keys_attrs_and_delivery_format() {
        let root = temp_dir("composite-crud");
        let vault = root.join("vault");
        let wrap = root.join("wrap.sh");
        write_mock_wrap(&wrap);

        let recv = root.join("recv.sh");
        let recv_log = root.join("recv.log");
        write_mock_receiver(&recv, &recv_log);

        let pin = "composite-pin-42";
        let recv_spec = format!("host-eu={}", recv.display());

        let add = run_with_fds(
            &vault,
            &wrap,
            &[
                "add",
                "ci-runners/alpha",
                "--stdin",
                "--note",
                "composite entry",
                "--login",
                "alice-work",
                "--service",
                "github.com",
                "--attr",
                "env=prod",
                "--delivery-format",
                "json",
                "--receiver",
                &recv_spec,
            ],
            &format!("{pin}\n{pin}\n"),
            Some(b"alpha-secret"),
        );
        assert_eq!(
            add.status.code(),
            Some(0),
            "add stderr={}",
            String::from_utf8_lossy(&add.stderr)
        );

        let add_beta = run_with_fds(
            &vault,
            &wrap,
            &[
                "update",
                "ci-runners/beta",
                "--token",
                "--stdin",
                "--attr",
                "team=core",
            ],
            &format!("{pin}\n"),
            Some(b"beta-secret"),
        );
        assert_eq!(
            add_beta.status.code(),
            Some(0),
            "update beta stderr={}",
            String::from_utf8_lossy(&add_beta.stderr)
        );

        let entry = list_detailed_entry(&vault, "ci-runners");
        assert_eq!(entry["attributes"], json!({}));
        let secrets = entry["secrets"].as_array().unwrap();
        let alpha_meta = secrets.iter().find(|s| s["key"] == "alpha").unwrap();
        let beta_meta = secrets.iter().find(|s| s["key"] == "beta").unwrap();
        assert_eq!(
            alpha_meta["attributes"],
            json!({
                "env": "prod",
                "login": "alice-work",
                "service": "github.com",
            })
        );
        assert_eq!(beta_meta["attributes"], json!({ "team": "core" }));
        let secret_keys: Vec<&str> = secrets
            .iter()
            .map(|s| s["key"].as_str().unwrap())
            .collect();
        assert!(secret_keys.contains(&"alpha"), "missing alpha: {secret_keys:?}");
        assert!(secret_keys.contains(&"beta"), "missing beta: {secret_keys:?}");
        assert_eq!(entry["receivers"][0]["target"], "host-eu");
        assert_eq!(entry["receivers"][0]["payload_mode"], "json");

        let upd_fmt = run_with_fds(
            &vault,
            &wrap,
            &["update", "ci-runners", "--delivery-format", "auto"],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(
            upd_fmt.status.code(),
            Some(0),
            "update format stderr={}",
            String::from_utf8_lossy(&upd_fmt.stderr)
        );
        let after_fmt = list_detailed_entry(&vault, "ci-runners");
        assert_eq!(after_fmt["receivers"][0]["payload_mode"], "auto");

        let get_alpha = run_with_fds(
            &vault,
            &wrap,
            &["get", "ci-runners/alpha"],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(get_alpha.status.code(), Some(0));
        assert_eq!(get_alpha.stdout, b"alpha-secret");

        let get_beta = run_with_fds(
            &vault,
            &wrap,
            &["get", "ci-runners/beta"],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(get_beta.status.code(), Some(0));
        assert_eq!(get_beta.stdout, b"beta-secret");

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn link_unlink_link_all_and_legacy_receiver_rename() {
        let root = temp_dir("links-legacy");
        let vault = root.join("vault");
        let wrap = root.join("wrap.sh");
        write_mock_wrap(&wrap);

        let recv1 = root.join("recv1.sh");
        let recv2 = root.join("recv2.sh");
        write_mock_receiver(&recv1, &root.join("r1.log"));
        write_mock_receiver(&recv2, &root.join("r2.log"));

        let pin = "link-pin-99";
        let add = run_with_fds(
            &vault,
            &wrap,
            &[
                "add",
                "bundle/alpha",
                "--stdin",
                "--note",
                "legacy receiver test",
                "--receiver",
                &recv1.to_string_lossy(),
            ],
            &format!("{pin}\n{pin}\n"),
            Some(b"alpha-val"),
        );
        assert_eq!(
            add.status.code(),
            Some(0),
            "add stderr={}",
            String::from_utf8_lossy(&add.stderr)
        );

        let bad_link = run_with_fds(
            &vault,
            &wrap,
            &["update", "bundle", "--link", "alpha:host-eu"],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(
            bad_link.status.code(),
            Some(64),
            "expected exit 64 when linking unnamed legacy receiver, got {:?} stderr={}",
            bad_link.status.code(),
            String::from_utf8_lossy(&bad_link.stderr)
        );

        let bad_unlink = run_with_fds(
            &vault,
            &wrap,
            &["update", "bundle", "--unlink", "alpha:host-eu"],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(
            bad_unlink.status.code(),
            Some(64),
            "expected exit 64 when unlinking unnamed legacy receiver, got {:?} stderr={}",
            bad_unlink.status.code(),
            String::from_utf8_lossy(&bad_unlink.stderr)
        );

        let rename = run_with_fds(
            &vault,
            &wrap,
            &["update", "bundle", "--receiver-target", "legacy-main"],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(
            rename.status.code(),
            Some(0),
            "rename stderr={}",
            String::from_utf8_lossy(&rename.stderr)
        );
        let renamed_entry = list_detailed_entry(&vault, "bundle");
        assert_eq!(renamed_entry["receivers"][0]["target"], "legacy-main");
        assert!(has_link(&renamed_entry, "alpha", "legacy-main"));

        let add_beta = run_with_fds(
            &vault,
            &wrap,
            &["update", "bundle/beta", "--token", "--stdin"],
            &format!("{pin}\n"),
            Some(b"beta-val"),
        );
        assert_eq!(
            add_beta.status.code(),
            Some(0),
            "add beta stderr={}",
            String::from_utf8_lossy(&add_beta.stderr)
        );

        let add_recv2 = run_with_fds(
            &vault,
            &wrap,
            &[
                "update",
                "bundle",
                "--add-receiver",
                &format!("host-us={}", recv2.display()),
            ],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(
            add_recv2.status.code(),
            Some(0),
            "add receiver stderr={}",
            String::from_utf8_lossy(&add_recv2.stderr)
        );

        let link = run_with_fds(
            &vault,
            &wrap,
            &["update", "bundle", "--link", "beta:host-us"],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(
            link.status.code(),
            Some(0),
            "link stderr={}",
            String::from_utf8_lossy(&link.stderr)
        );
        assert!(has_link(
            &list_detailed_entry(&vault, "bundle"),
            "beta",
            "host-us"
        ));

        let unlink = run_with_fds(
            &vault,
            &wrap,
            &["update", "bundle", "--unlink", "beta:host-us"],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(
            unlink.status.code(),
            Some(0),
            "unlink stderr={}",
            String::from_utf8_lossy(&unlink.stderr)
        );
        assert!(!has_link(
            &list_detailed_entry(&vault, "bundle"),
            "beta",
            "host-us"
        ));

        let link_all = run_with_fds(
            &vault,
            &wrap,
            &["update", "bundle", "--link-all", "host-us"],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(
            link_all.status.code(),
            Some(0),
            "link-all stderr={}",
            String::from_utf8_lossy(&link_all.stderr)
        );
        let after_all = list_detailed_entry(&vault, "bundle");
        let host_us = after_all["receivers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["target"] == "host-us")
            .unwrap();
        assert_eq!(host_us["binding"], json!({ "mode": "all" }));
        assert!(has_link(&after_all, "alpha", "host-us"));
        assert!(has_link(&after_all, "beta", "host-us"));

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn remove_secret_rejects_when_referenced_and_force_cascades() {
        let root = temp_dir("remove-secret");
        let vault = root.join("vault");
        let wrap = root.join("wrap.sh");
        write_mock_wrap(&wrap);

        let recv1 = root.join("recv1.sh");
        let recv2 = root.join("recv2.sh");
        write_mock_receiver(&recv1, &root.join("r1.log"));
        write_mock_receiver(&recv2, &root.join("r2.log"));

        let pin = "rm-secret-pin-7";
        let add = run_with_fds(
            &vault,
            &wrap,
            &[
                "add",
                "svc/alpha",
                "--stdin",
                "--note",
                "cascade test",
                "--receiver",
                &format!("host-alpha={}", recv1.display()),
            ],
            &format!("{pin}\n{pin}\n"),
            Some(b"alpha-val"),
        );
        assert_eq!(add.status.code(), Some(0));

        let add_beta = run_with_fds(
            &vault,
            &wrap,
            &["update", "svc/beta", "--token", "--stdin"],
            &format!("{pin}\n"),
            Some(b"beta-val"),
        );
        assert_eq!(add_beta.status.code(), Some(0));

        let add_recv2 = run_with_fds(
            &vault,
            &wrap,
            &[
                "update",
                "svc",
                "--add-receiver",
                &format!("host-beta={}", recv2.display()),
            ],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(add_recv2.status.code(), Some(0));

        let link_beta = run_with_fds(
            &vault,
            &wrap,
            &["update", "svc", "--link", "beta:host-beta"],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(link_beta.status.code(), Some(0));

        let rejected = run_with_fds(
            &vault,
            &wrap,
            &["update", "svc", "--remove-secret", "beta"],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(
            rejected.status.code(),
            Some(64),
            "expected exit 64 for referenced secret removal, got {:?} stderr={}",
            rejected.status.code(),
            String::from_utf8_lossy(&rejected.stderr)
        );
        let still_there = list_detailed_entry(&vault, "svc");
        assert!(still_there["secrets"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["key"] == "beta"));

        let forced = run_with_fds(
            &vault,
            &wrap,
            &["update", "svc", "--remove-secret", "beta", "--force"],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(
            forced.status.code(),
            Some(0),
            "force remove stderr={}",
            String::from_utf8_lossy(&forced.stderr)
        );
        let after = list_detailed_entry(&vault, "svc");
        let keys: Vec<&str> = after["secrets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["key"].as_str().unwrap())
            .collect();
        assert_eq!(keys, vec!["alpha"]);
        let targets: Vec<&str> = after["receivers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["target"].as_str().unwrap())
            .collect();
        assert!(
            !targets.contains(&"host-beta"),
            "host-beta should be cascaded out, remaining targets: {targets:?}"
        );
        assert!(targets.contains(&"host-alpha"));

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn unlock_delivers_json_bundle_v1_for_bound_multi_secret_receiver() {
        let root = temp_dir("unlock-json-bundle");
        let vault = root.join("vault");
        let wrap = root.join("wrap.sh");
        write_mock_wrap(&wrap);

        let recv = root.join("recv.sh");
        let payload_log = root.join("bundle.json");
        write_mock_receiver(&recv, &payload_log);

        let pin = "unlock-bundle-pin";
        let add = run_with_fds(
            &vault,
            &wrap,
            &[
                "add",
                "ci-multi/alpha",
                "--stdin",
                "--note",
                "multi-secret bundle",
                "--delivery-format",
                "json",
                "--receiver",
                &format!("host-eu={}", recv.display()),
            ],
            &format!("{pin}\n{pin}\n"),
            Some(b"alpha-secret-val"),
        );
        assert_eq!(add.status.code(), Some(0));

        let add_beta = run_with_fds(
            &vault,
            &wrap,
            &["update", "ci-multi/beta", "--token", "--stdin"],
            &format!("{pin}\n"),
            Some(b"beta-secret-val"),
        );
        assert_eq!(add_beta.status.code(), Some(0));

        let link_all = run_with_fds(
            &vault,
            &wrap,
            &["update", "ci-multi", "--link-all", "host-eu"],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(link_all.status.code(), Some(0));

        let unlock = run_with_fds(
            &vault,
            &wrap,
            &["unlock", "ci-multi"],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(
            unlock.status.code(),
            Some(0),
            "unlock stderr={}",
            String::from_utf8_lossy(&unlock.stderr)
        );

        let raw = fs::read_to_string(&payload_log).unwrap();
        let parsed: Value = serde_json::from_str(&raw)
            .unwrap_or_else(|e| panic!("expected JsonBundleV1, got error {e}: {raw:?}"));
        assert_eq!(
            parsed,
            json!({
                "schema": 1,
                "entry": "ci-multi",
                "target": "host-eu",
                "secrets": {
                    "alpha": { "encoding": "utf8", "value": "alpha-secret-val" },
                    "beta": { "encoding": "utf8", "value": "beta-secret-val" }
                }
            })
        );

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn unlock_skips_login_only_account_and_returns_66_on_unmatched_target() {
        let root = temp_dir("unlock-login-only");
        let vault = root.join("vault");
        let wrap = root.join("wrap.sh");
        write_mock_wrap(&wrap);

        let pin = "login-only-pin";
        let add = run_with_fds(
            &vault,
            &wrap,
            &[
                "add",
                "github-work",
                "--stdin",
                "--login",
                "alice-work",
                "--service",
                "github.com",
                "--note",
                "work account",
                "--receiver",
                "",
            ],
            &format!("{pin}\n{pin}\n"),
            Some(b"acct-pass-value"),
        );
        assert_eq!(
            add.status.code(),
            Some(0),
            "add stderr={}",
            String::from_utf8_lossy(&add.stderr)
        );

        let unlock_ok = run_with_fds(
            &vault,
            &wrap,
            &["unlock", "github-work"],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(
            unlock_ok.status.code(),
            Some(0),
            "expected exit 0 for login-only account without --target, stderr={}",
            String::from_utf8_lossy(&unlock_ok.stderr)
        );

        let unlock_missing = run_with_fds(
            &vault,
            &wrap,
            &["unlock", "github-work", "--target", "no-such-target"],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(
            unlock_missing.status.code(),
            Some(66),
            "expected exit 66 for login-only account with unmatched --target, got {:?} stderr={}",
            unlock_missing.status.code(),
            String::from_utf8_lossy(&unlock_missing.stderr)
        );

        let _ = fs::remove_dir_all(root);
    }
}
