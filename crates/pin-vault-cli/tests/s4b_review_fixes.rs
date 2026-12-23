#[cfg(all(unix, feature = "test-seams"))]
mod unix_review_fixes {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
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
        let dir =
            std::env::temp_dir().join(format!("pv-s4b-fix-{label}-{}-{nanos}", std::process::id()));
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
        assert_eq!(out.status.code(), Some(0));
        let parsed: Value = serde_json::from_slice(&out.stdout).unwrap();
        parsed["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["name"] == name)
            .cloned()
            .unwrap()
    }

    #[test]
    fn update_token_without_key_updates_sole_named_secret() {
        let root = temp_dir("default-key");
        let vault = root.join("vault");
        let wrap = root.join("wrap.sh");
        write_mock_wrap(&wrap);
        let recv = root.join("recv.sh");
        let recv_log = root.join("recv.log");
        write_mock_receiver(&recv, &recv_log);
        let pin = "fix-pin-1";

        let add = run_with_fds(
            &vault,
            &wrap,
            &[
                "add",
                "ci-runners/alpha",
                "--stdin",
                "--note",
                "single named key",
                "--receiver",
                &format!("host-eu={}", recv.display()),
            ],
            &format!("{pin}\n{pin}\n"),
            Some(b"old-val"),
        );
        assert_eq!(add.status.code(), Some(0));

        let upd = run_with_fds(
            &vault,
            &wrap,
            &["update", "ci-runners", "--token", "--stdin"],
            &format!("{pin}\n"),
            Some(b"new-val"),
        );
        assert_eq!(
            upd.status.code(),
            Some(0),
            "stderr={}",
            String::from_utf8_lossy(&upd.stderr)
        );

        let entry = list_detailed_entry(&vault, "ci-runners");
        let keys: Vec<&str> = entry["secrets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["key"].as_str().unwrap())
            .collect();
        assert_eq!(keys, vec!["alpha"]);

        let got = run_with_fds(
            &vault,
            &wrap,
            &["get", "ci-runners/alpha"],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(got.status.code(), Some(0));
        assert_eq!(got.stdout, b"new-val");

        let unlock = run_with_fds(
            &vault,
            &wrap,
            &["unlock", "ci-runners"],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(unlock.status.code(), Some(0));
        assert_eq!(fs::read(&recv_log).unwrap(), b"new-val");

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn update_delivery_format_with_unmatched_target_exits_64() {
        let root = temp_dir("unmatched-fmt-target");
        let vault = root.join("vault");
        let wrap = root.join("wrap.sh");
        write_mock_wrap(&wrap);
        let recv1 = root.join("recv1.sh");
        let recv2 = root.join("recv2.sh");
        write_mock_receiver(&recv1, &root.join("r1.log"));
        write_mock_receiver(&recv2, &root.join("r2.log"));
        let pin = "fix-pin-2";

        let add = run_with_fds(
            &vault,
            &wrap,
            &[
                "add",
                "svc/alpha",
                "--stdin",
                "--note",
                "target check",
                "--receiver",
                &format!("host-eu={}", recv1.display()),
            ],
            &format!("{pin}\n{pin}\n"),
            Some(b"secret-val"),
        );
        assert_eq!(add.status.code(), Some(0));

        let add2 = run_with_fds(
            &vault,
            &wrap,
            &[
                "update",
                "svc",
                "--add-receiver",
                &format!("host-us={}", recv2.display()),
            ],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(add2.status.code(), Some(0));

        let bad = run_with_fds(
            &vault,
            &wrap,
            &[
                "update",
                "svc",
                "--receiver-target",
                "no-such",
                "--delivery-format",
                "json",
            ],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(
            bad.status.code(),
            Some(64),
            "expected exit 64, got {:?} stderr={}",
            bad.status.code(),
            String::from_utf8_lossy(&bad.stderr)
        );

        let entry = list_detailed_entry(&vault, "svc");
        for recv in entry["receivers"].as_array().unwrap() {
            assert_eq!(recv["payload_mode"], "auto");
        }

        let _ = fs::remove_dir_all(root);
    }
}

