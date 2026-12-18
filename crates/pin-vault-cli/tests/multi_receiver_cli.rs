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
    let dir = std::env::temp_dir().join(format!("pv-mr-{label}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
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

#[test]
fn list_multi_receiver_detailed_and_receiver_tag_filter() {
    let root = temp_dir("list-mr");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();

    fs::write(vault.join("multi.bin"), b"opaque-multi").unwrap();
    fs::write(
        vault.join("multi.meta"),
        br#"{"schema":2,"format":"pin-vault4","receiver_present":true,"receiver_command":"/usr/local/bin/wsl-recv --mode wsl","kind":"token","description":"Multi target PAT","tags":["shared"],"expects":"PAT on stdin","receiver_target":"wsl","receivers":[{"target":"wsl","command":"/usr/local/bin/wsl-recv --mode wsl","tags":["local"]},{"target":"vps","command":"/usr/local/bin/vps-recv --mode vps","tags":["remote"]}]}"#,
    )
    .unwrap();

    let detailed_json_out = run_cli(&vault, &["list", "--detailed", "--json"]);
    assert_eq!(detailed_json_out.status.code(), Some(0));
    assert!(detailed_json_out.stderr.is_empty());
    let detailed_json: Value = serde_json::from_slice(&detailed_json_out.stdout).unwrap();
    assert_eq!(detailed_json["entry_count"], 1);
    let entry = &detailed_json["entries"][0];
    assert_eq!(entry["name"], "multi");
    assert_eq!(entry["receiver_present"], true);
    let receivers = entry["receivers"].as_array().unwrap();
    assert_eq!(receivers.len(), 2);
    assert_eq!(receivers[0]["target"], "wsl");
    assert_eq!(receivers[0]["command"], "/usr/local/bin/wsl-recv --mode wsl");
    assert_eq!(receivers[0]["tags"], serde_json::json!(["local"]));
    assert_eq!(receivers[1]["target"], "vps");
    assert_eq!(receivers[1]["command"], "/usr/local/bin/vps-recv --mode vps");
    assert_eq!(receivers[1]["tags"], serde_json::json!(["remote"]));

    // Human detailed output prints each receiver target and command.
    let detailed_human = run_cli(&vault, &["list", "--detailed"]);
    assert_eq!(detailed_human.status.code(), Some(0));
    let human_text = String::from_utf8(detailed_human.stdout).unwrap();
    assert!(
        human_text.contains("wsl") && human_text.contains("/usr/local/bin/wsl-recv --mode wsl"),
        "expected wsl receiver in detailed output:\n{human_text}"
    );
    assert!(
        human_text.contains("vps") && human_text.contains("/usr/local/bin/vps-recv --mode vps"),
        "expected vps receiver in detailed output:\n{human_text}"
    );

    // list --tag matches receiver-level tags as well as entry-level tags.
    let by_recv_tag = run_cli(&vault, &["list", "--tag", "remote", "--json"]);
    assert_eq!(by_recv_tag.status.code(), Some(0));
    let by_recv_tag_json: Value = serde_json::from_slice(&by_recv_tag.stdout).unwrap();
    assert_eq!(by_recv_tag_json["entry_count"], 1);
    assert_eq!(by_recv_tag_json["entries"][0]["name"], "multi");

    let no_match = run_cli(&vault, &["list", "--tag", "unknown-tag", "--json"]);
    assert_eq!(no_match.status.code(), Some(0));
    let no_match_json: Value = serde_json::from_slice(&no_match.stdout).unwrap();
    assert_eq!(no_match_json["entry_count"], 0);

    let _ = fs::remove_dir_all(root);
}

#[cfg(all(unix, feature = "test-seams"))]
mod unix_e2e {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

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

    fn write_mock_receiver(script: &Path, secret_log: &Path, argv_log: &Path) {
        write_exec(
            script,
            &format!(
                "#!/bin/sh\n: > \"{}\"\nfor a in \"$@\"; do printf '%s\\n' \"$a\" >> \"{}\"; done\ncat > \"{}\"\n",
                argv_log.display(),
                argv_log.display(),
                secret_log.display(),
            ),
        );
    }

    fn write_failing_receiver(script: &Path, marker: &Path) {
        write_exec(
            script,
            &format!("#!/bin/sh\ncat > \"{}\"\nexit 1\n", marker.display()),
        );
    }

    fn run_with_fds(
        vault: &Path,
        wrap: &Path,
        args: &[&str],
        input_lines: &str,
        stdin_bytes: Option<&[u8]>,
    ) -> Output {
        let scratch = temp_dir("mr-fd");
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

    #[test]
    fn add_multiple_receivers_and_list_detailed() {
        let root = temp_dir("add-multi");
        let vault = root.join("vault");
        let wrap = root.join("wrap.sh");
        write_mock_wrap(&wrap);

        let wsl_recv = root.join("recv_wsl.sh");
        let wsl_secret = root.join("wsl.secret");
        let wsl_argv = root.join("wsl.argv");
        write_mock_receiver(&wsl_recv, &wsl_secret, &wsl_argv);

        let vps_recv = root.join("recv_vps.sh");
        let vps_secret = root.join("vps.secret");
        let vps_argv = root.join("vps.argv");
        write_mock_receiver(&vps_recv, &vps_secret, &vps_argv);

        let wsl_spec = format!("wsl={} --mode wsl", wsl_recv.display());
        let vps_spec = format!("vps={} --mode vps", vps_recv.display());
        let pin = "multi-pin-123";

        let add = run_with_fds(
            &vault,
            &wrap,
            &[
                "add",
                "multi-pat",
                "--stdin",
                "--note",
                "shared pat",
                "--receiver",
                &wsl_spec,
                "--receiver",
                &vps_spec,
            ],
            &format!("{pin}\n{pin}\n"),
            Some(b"secret-multi-1"),
        );
        assert_eq!(
            add.status.code(),
            Some(0),
            "add stderr={}",
            String::from_utf8_lossy(&add.stderr)
        );

        let list_json_out = run_cli(&vault, &["list", "--detailed", "--json"]);
        assert_eq!(list_json_out.status.code(), Some(0));
        let list_json: Value = serde_json::from_slice(&list_json_out.stdout).unwrap();
        let entry = &list_json["entries"][0];
        assert_eq!(entry["name"], "multi-pat");
        assert_eq!(entry["receiver_present"], true);
        let receivers = entry["receivers"].as_array().unwrap();
        assert_eq!(receivers.len(), 2);
        assert_eq!(receivers[0]["target"], "wsl");
        assert!(receivers[0]["command"]
            .as_str()
            .unwrap()
            .contains(&wsl_recv.to_string_lossy().to_string()));
        assert_eq!(receivers[1]["target"], "vps");
        assert!(receivers[1]["command"]
            .as_str()
            .unwrap()
            .contains(&vps_recv.to_string_lossy().to_string()));

        let detailed_human = run_cli(&vault, &["list", "--detailed"]);
        assert_eq!(detailed_human.status.code(), Some(0));
        let human = String::from_utf8(detailed_human.stdout).unwrap();
        assert!(human.contains("wsl") && human.contains(&wsl_recv.to_string_lossy().to_string()));
        assert!(human.contains("vps") && human.contains(&vps_recv.to_string_lossy().to_string()));

        let unlock = run_with_fds(
            &vault,
            &wrap,
            &["unlock", "multi-pat"],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(
            unlock.status.code(),
            Some(0),
            "unlock stderr={}",
            String::from_utf8_lossy(&unlock.stderr)
        );
        assert_eq!(fs::read_to_string(&wsl_secret).unwrap(), "secret-multi-1");
        assert_eq!(fs::read_to_string(&wsl_argv).unwrap(), "--mode\nwsl\n");
        assert_eq!(fs::read_to_string(&vps_secret).unwrap(), "secret-multi-1");
        assert_eq!(fs::read_to_string(&vps_argv).unwrap(), "--mode\nvps\n");

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn update_add_remove_receiver_and_rotate_token() {
        let root = temp_dir("upd-mr");
        let vault = root.join("vault");
        let wrap = root.join("wrap.sh");
        write_mock_wrap(&wrap);

        let wsl_recv = root.join("recv_wsl.sh");
        let wsl_secret = root.join("wsl.secret");
        let wsl_argv = root.join("wsl.argv");
        write_mock_receiver(&wsl_recv, &wsl_secret, &wsl_argv);

        let vps_recv = root.join("recv_vps.sh");
        let vps_secret = root.join("vps.secret");
        let vps_argv = root.join("vps.argv");
        write_mock_receiver(&vps_recv, &vps_secret, &vps_argv);

        let dr_recv = root.join("recv_dr.sh");
        let dr_secret = root.join("dr.secret");
        let dr_argv = root.join("dr.argv");
        write_mock_receiver(&dr_recv, &dr_secret, &dr_argv);

        let pin = "update-pin-123";
        let wsl_cmd = wsl_recv.to_string_lossy().to_string();
        let vps_cmd = format!("{} --from-vps", vps_recv.display());
        let dr_cmd = dr_recv.to_string_lossy().to_string();

        // Start with a legacy single-receiver entry.
        let add = run_with_fds(
            &vault,
            &wrap,
            &[
                "add",
                "pat",
                "--stdin",
                "--note",
                "keep",
                "--receiver",
                &wsl_cmd,
                "--receiver-target",
                "wsl",
            ],
            &format!("{pin}\n{pin}\n"),
            Some(b"secret-v1"),
        );
        assert_eq!(
            add.status.code(),
            Some(0),
            "add stderr={}",
            String::from_utf8_lossy(&add.stderr)
        );

        // Append a second receiver with --add-receiver <cmd> --receiver-target --receiver-tag.
        let add_vps = run_with_fds(
            &vault,
            &wrap,
            &[
                "update",
                "pat",
                "--add-receiver",
                &vps_cmd,
                "--receiver-target",
                "vps",
                "--receiver-tag",
                "remote",
            ],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(
            add_vps.status.code(),
            Some(0),
            "add_vps stderr={}",
            String::from_utf8_lossy(&add_vps.stderr)
        );

        // Append a third receiver via --add-receiver ... -- <argv...>.
        let add_dr = run_with_fds(
            &vault,
            &wrap,
            &[
                "update",
                "pat",
                "--add-receiver",
                "--receiver-target",
                "backup",
                "--receiver-tag",
                "dr",
                "--",
                &dr_cmd,
                "--flag",
                "arg with spaces",
            ],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(
            add_dr.status.code(),
            Some(0),
            "add_dr stderr={}",
            String::from_utf8_lossy(&add_dr.stderr)
        );

        // list --tag matches receiver tag.
        let by_tag = run_cli(&vault, &["list", "--tag", "dr", "--json"]);
        assert_eq!(by_tag.status.code(), Some(0));
        let by_tag_json: Value = serde_json::from_slice(&by_tag.stdout).unwrap();
        assert_eq!(by_tag_json["entry_count"], 1);
        assert_eq!(by_tag_json["entries"][0]["receivers"].as_array().unwrap().len(), 3);

        // Unlock delivers original secret to all 3 receivers.
        let unlock1 = run_with_fds(&vault, &wrap, &["unlock", "pat"], &format!("{pin}\n"), None);
        assert_eq!(unlock1.status.code(), Some(0));
        assert_eq!(fs::read_to_string(&wsl_secret).unwrap(), "secret-v1");
        assert_eq!(fs::read_to_string(&vps_secret).unwrap(), "secret-v1");
        assert_eq!(fs::read_to_string(&dr_secret).unwrap(), "secret-v1");
        assert_eq!(
            fs::read_to_string(&dr_argv).unwrap(),
            "--flag\narg with spaces\n"
        );

        // Removing a non-existent receiver target exits 66.
        let rm_missing = run_with_fds(
            &vault,
            &wrap,
            &["update", "pat", "--remove-receiver", "nonexistent"],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(rm_missing.status.code(), Some(66));

        // Remove backup receiver.
        let rm_dr = run_with_fds(
            &vault,
            &wrap,
            &["update", "pat", "--remove-receiver", "backup"],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(
            rm_dr.status.code(),
            Some(0),
            "rm_dr stderr={}",
            String::from_utf8_lossy(&rm_dr.stderr)
        );

        // Rotate token via --token --stdin and verify all remaining receivers stay intact.
        let rotate = run_with_fds(
            &vault,
            &wrap,
            &["update", "pat", "--token", "--stdin"],
            &format!("{pin}\n"),
            Some(b"secret-v2"),
        );
        assert_eq!(
            rotate.status.code(),
            Some(0),
            "rotate stderr={}",
            String::from_utf8_lossy(&rotate.stderr)
        );

        let after_meta_out = run_cli(&vault, &["list", "--detailed", "--json"]);
        assert_eq!(after_meta_out.status.code(), Some(0));
        let after_meta: Value = serde_json::from_slice(&after_meta_out.stdout).unwrap();
        let remaining = after_meta["entries"][0]["receivers"].as_array().unwrap();
        let targets: Vec<&str> = remaining
            .iter()
            .map(|r| r["target"].as_str().unwrap())
            .collect();
        assert_eq!(targets, vec!["wsl", "vps"]);

        let _ = fs::remove_file(&wsl_secret);
        let _ = fs::remove_file(&vps_secret);
        let _ = fs::remove_file(&dr_secret);

        let unlock2 = run_with_fds(&vault, &wrap, &["unlock", "pat"], &format!("{pin}\n"), None);
        assert_eq!(unlock2.status.code(), Some(0));
        assert_eq!(fs::read_to_string(&wsl_secret).unwrap(), "secret-v2");
        assert_eq!(fs::read_to_string(&vps_secret).unwrap(), "secret-v2");
        assert!(!dr_secret.exists(), "removed receiver must not run");

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn unlock_fanout_partial_failure_and_target_tag_filters() {
        let root = temp_dir("unlock-mr");
        let vault = root.join("vault");
        let wrap = root.join("wrap.sh");
        write_mock_wrap(&wrap);

        let wsl_recv = root.join("recv_wsl.sh");
        let wsl_secret = root.join("wsl.secret");
        let wsl_argv = root.join("wsl.argv");
        write_mock_receiver(&wsl_recv, &wsl_secret, &wsl_argv);

        let fail_recv = root.join("recv_fail.sh");
        let fail_marker = root.join("fail.secret");
        write_failing_receiver(&fail_recv, &fail_marker);

        let vps_recv = root.join("recv_vps.sh");
        let vps_secret = root.join("vps.secret");
        let vps_argv = root.join("vps.argv");
        write_mock_receiver(&vps_recv, &vps_secret, &vps_argv);

        let pin = "fanout-pin-123";
        let add_fanout = run_with_fds(
            &vault,
            &wrap,
            &[
                "add",
                "fanout",
                "--stdin",
                "--note",
                "",
                "--receiver",
                &format!("wsl={}", wsl_recv.display()),
                "--receiver",
                &format!("broken={}", fail_recv.display()),
                "--receiver",
                &format!("vps={}", vps_recv.display()),
            ],
            &format!("{pin}\n{pin}\n"),
            Some(b"fanout-secret"),
        );
        assert_eq!(
            add_fanout.status.code(),
            Some(0),
            "add_fanout stderr={}",
            String::from_utf8_lossy(&add_fanout.stderr)
        );

        // Partial failure: broken receiver exits non-zero, other receivers still get secret, CLI exits 1.
        let unlock_partial = run_with_fds(
            &vault,
            &wrap,
            &["unlock", "fanout"],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(unlock_partial.status.code(), Some(1));
        assert_eq!(fs::read_to_string(&wsl_secret).unwrap(), "fanout-secret");
        assert_eq!(fs::read_to_string(&vps_secret).unwrap(), "fanout-secret");

        // Second entry with receiver-level tags for --target and --tag filtering.
        let add_tagged = run_with_fds(
            &vault,
            &wrap,
            &["add", "tagged", "--stdin", "--note", "", "--receiver", ""],
            &format!("{pin}\n"),
            Some(b"tagged-secret"),
        );
        assert_eq!(add_tagged.status.code(), Some(0));

        let add_local = run_with_fds(
            &vault,
            &wrap,
            &[
                "update",
                "tagged",
                "--add-receiver",
                &wsl_recv.to_string_lossy(),
                "--receiver-target",
                "wsl",
                "--receiver-tag",
                "local",
            ],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(add_local.status.code(), Some(0));

        let add_remote = run_with_fds(
            &vault,
            &wrap,
            &[
                "update",
                "tagged",
                "--add-receiver",
                &vps_recv.to_string_lossy(),
                "--receiver-target",
                "vps",
                "--receiver-tag",
                "remote",
            ],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(add_remote.status.code(), Some(0));

        // unlock <name> --target vps delivers only to vps.
        let _ = fs::remove_file(&wsl_secret);
        let _ = fs::remove_file(&vps_secret);
        let by_target = run_with_fds(
            &vault,
            &wrap,
            &["unlock", "tagged", "--target", "vps"],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(
            by_target.status.code(),
            Some(0),
            "by_target stderr={}",
            String::from_utf8_lossy(&by_target.stderr)
        );
        assert!(!wsl_secret.exists(), "wsl must not receive when --target vps");
        assert_eq!(fs::read_to_string(&vps_secret).unwrap(), "tagged-secret");

        // unlock --tag local delivers only to receivers tagged local.
        let _ = fs::remove_file(&wsl_secret);
        let _ = fs::remove_file(&vps_secret);
        let by_tag = run_with_fds(
            &vault,
            &wrap,
            &["unlock", "--tag", "local"],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(
            by_tag.status.code(),
            Some(0),
            "by_tag stderr={}",
            String::from_utf8_lossy(&by_tag.stderr)
        );
        assert_eq!(fs::read_to_string(&wsl_secret).unwrap(), "tagged-secret");
        assert!(!vps_secret.exists(), "vps must not receive when --tag local");

        // unlock <name> --target nonexistent exits 66.
        let missing_target = run_with_fds(
            &vault,
            &wrap,
            &["unlock", "tagged", "--target", "nonexistent"],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(missing_target.status.code(), Some(66));

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn legacy_single_receiver_backward_compatibility() {
        let root = temp_dir("legacy-compat");
        let vault = root.join("vault");
        let wrap = root.join("wrap.sh");
        write_mock_wrap(&wrap);

        let recv1 = root.join("recv1.sh");
        let secret1 = root.join("recv1.secret");
        let argv1 = root.join("recv1.argv");
        write_mock_receiver(&recv1, &secret1, &argv1);

        let recv2 = root.join("recv2.sh");
        let secret2 = root.join("recv2.secret");
        let argv2 = root.join("recv2.argv");
        write_mock_receiver(&recv2, &secret2, &argv2);

        let pin = "legacy-pin-123";
        let recv1_cmd = format!("{} --legacy", recv1.display());
        let recv2_cmd = format!("{} --v2", recv2.display());

        let add = run_with_fds(
            &vault,
            &wrap,
            &[
                "add",
                "legacy-pat",
                "--stdin",
                "--note",
                "legacy note",
                "--kind",
                "token",
                "--description",
                "Legacy entry",
                "--tag",
                "prod",
                "--receiver-target",
                "primary",
                "--receiver",
                &recv1_cmd,
            ],
            &format!("{pin}\n{pin}\n"),
            Some(b"legacy-secret-1"),
        );
        assert_eq!(add.status.code(), Some(0));

        let list_out = run_cli(&vault, &["list", "--detailed", "--json"]);
        assert_eq!(list_out.status.code(), Some(0));
        let list_json: Value = serde_json::from_slice(&list_out.stdout).unwrap();
        let entry = &list_json["entries"][0];
        assert_eq!(entry["name"], "legacy-pat");
        assert_eq!(entry["receiver_present"], true);
        assert_eq!(entry["receiver_target"], "primary");
        assert!(entry["receiver_command"]
            .as_str()
            .unwrap()
            .contains("--legacy"));

        let unlock1 = run_with_fds(
            &vault,
            &wrap,
            &["unlock", "legacy-pat"],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(unlock1.status.code(), Some(0));
        assert_eq!(fs::read_to_string(&secret1).unwrap(), "legacy-secret-1");

        let upd_tok = run_with_fds(
            &vault,
            &wrap,
            &["update", "legacy-pat", "--token", "--stdin"],
            &format!("{pin}\n"),
            Some(b"legacy-secret-2"),
        );
        assert_eq!(upd_tok.status.code(), Some(0));

        let upd_recv = run_with_fds(
            &vault,
            &wrap,
            &["update", "legacy-pat", "--receiver", &recv2_cmd],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(upd_recv.status.code(), Some(0));

        let unlock2 = run_with_fds(
            &vault,
            &wrap,
            &["unlock", "legacy-pat"],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(unlock2.status.code(), Some(0));
        assert_eq!(fs::read_to_string(&secret2).unwrap(), "legacy-secret-2");
        assert_eq!(fs::read_to_string(&argv2).unwrap(), "--v2\n");

        let _ = fs::remove_dir_all(root);
    }
}
