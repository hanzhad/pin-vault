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
    let dir = std::env::temp_dir().join(format!("pv-acc-{label}-{}-{nanos}", std::process::id()));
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
fn json_contracts_and_cross_platform_exit_codes() {
    let root = temp_dir("contracts");
    let vault = root.join("vault");
    let missing = root.join("missing");

    // 0: status --json (schema 2 & 1) and list --json on missing vault.
    let st2 = run_cli(&missing, &["status", "--json"]);
    assert_eq!(st2.status.code(), Some(0));
    assert!(st2.stderr.is_empty());
    assert!(!missing.exists());
    let v2: Value = serde_json::from_slice(&st2.stdout).unwrap();
    assert_eq!(v2["version"], 2);
    assert_eq!(v2["vault_exists"], false);
    assert_eq!(v2["entry_count"], 0);
    assert_eq!(v2["legacy_count"], 0);
    assert_eq!(v2["entries"], serde_json::json!([]));

    let st1 = run_cli(&missing, &["status", "--json", "--schema", "1"]);
    assert_eq!(st1.status.code(), Some(0));
    assert!(st1.stderr.is_empty());
    let v1: Value = serde_json::from_slice(&st1.stdout).unwrap();
    assert_eq!(v1, serde_json::json!({"version": 1, "entries": []}));

    let lst = run_cli(&missing, &["list", "--json"]);
    assert_eq!(lst.status.code(), Some(0));
    assert!(lst.stderr.is_empty());
    let lv: Value = serde_json::from_slice(&lst.stdout).unwrap();
    assert_eq!(lv, serde_json::json!({"version": 2, "entries": []}));

    // 64: usage errors (invalid name, unknown cmd, edit, bad schema, conflicting flags).
    for bad_args in [
        &["unknown-cmd"][..],
        &["edit", "gate"],
        &["status", "--json", "--schema", "3"],
        &["add", ".dotstart"],
        &["add", "bad/slash"],
        &["add", "ok", "--receiver", "cat", "--receiver-arg", "cat"],
        &["update", "ok", "--tag", "ci", "--clear-tags"],
        &["update", "ok", "--stdin"],
        &["update", "ok", "--token", "--note", "x"],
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

    // 66: missing entry / empty vault / empty tag match.
    assert_eq!(run_cli(&missing, &["unlock"]).status.code(), Some(66));
    assert_eq!(
        run_cli(&missing, &["unlock", "absent"]).status.code(),
        Some(66)
    );
    assert_eq!(
        run_cli(&missing, &["remove", "absent"]).status.code(),
        Some(66)
    );

    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("demo.bin"), b"opaque").unwrap();
    assert_eq!(
        run_cli(&vault, &["unlock", "--tag", "missing-tag"])
            .status
            .code(),
        Some(66)
    );

    // 69: missing PIN_VAULT_GUI_BIN on unlock --gui.
    let missing_gui = root.join("no-such-gui");
    let out_69 = Command::new(bin_path())
        .args(["unlock", "demo", "--gui"])
        .env("PIN_VAULT_HOME", &vault)
        .env("PIN_VAULT_GUI_BIN", &missing_gui)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out_69.status.code(), Some(69));

    // 77: GUI prompt cancelled (exit 77 from mock GUI).
    #[cfg(unix)]
    let cancel_gui = {
        use std::os::unix::fs::PermissionsExt;
        let p = root.join("cancel_gui.sh");
        fs::write(&p, "#!/bin/sh\nexit 77\n").unwrap();
        let mut perms = fs::metadata(&p).unwrap().permissions();
        perms.set_mode(0o700);
        fs::set_permissions(&p, perms).unwrap();
        p
    };
    #[cfg(windows)]
    let cancel_gui = {
        let p = root.join("cancel_gui.cmd");
        fs::write(&p, "@echo off\r\nexit /b 77\r\n").unwrap();
        p
    };

    let out_77 = Command::new(bin_path())
        .args(["unlock", "demo", "--gui"])
        .env("PIN_VAULT_HOME", &vault)
        .env("PIN_VAULT_GUI_BIN", &cancel_gui)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out_77.status.code(), Some(77));

    let _ = fs::remove_dir_all(root);
}

#[cfg(all(unix, feature = "test-seams"))]
mod unix_acceptance {
    use super::*;
    use std::io::Write;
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
            "#!/bin/sh\ncase \"$1\" in\nwrap) LC_ALL=C tr '\\000-\\377' '\\001-\\377\\000' ;;\nunwrap) LC_ALL=C tr '\\001-\\377\\000' '\\000-\\377' ;;\n*) exit 64 ;;\nesac\n",
        );
    }

    fn unwrap_file(wrap: &Path, bin_file: &Path) -> Vec<u8> {
        let bytes = fs::read(bin_file).unwrap();
        let mut child = Command::new(wrap)
            .arg("unwrap")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(&bytes).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        out.stdout
    }

    fn wrap_bytes(wrap: &Path, data: &[u8]) -> Vec<u8> {
        let mut child = Command::new(wrap)
            .arg("wrap")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(data).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        out.stdout
    }

    fn run_sh_fds(
        vault: &Path,
        wrap: &Path,
        args: &[&str],
        input_lines: &str,
        stdin_bytes: Option<&[u8]>,
        extra_env: &[(&str, &str)],
    ) -> Output {
        let scratch = temp_dir("shfd");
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

        let mut cmd = Command::new("sh");
        cmd.arg("-c")
            .arg(&script)
            .arg("sh")
            .arg(bin_path())
            .args(args)
            .env("PIN_VAULT_HOME", vault)
            .env("PIN_VAULT_WRAP", wrap)
            .env("PIN_VAULT_TEST_KDF", "fast")
            .env("PIN_VAULT_TEST_ITER", "1000")
            .env_remove("PIN_VAULT_KEY_FD")
            .env_remove("PIN_VAULT_TEST_FAULT");
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        let out = cmd.output().unwrap();
        let _ = fs::remove_dir_all(scratch);
        out
    }

    fn list_non_entry_files(vault: &Path) -> Vec<String> {
        let mut leftovers = Vec::new();
        if !vault.exists() {
            return leftovers;
        }
        for item in fs::read_dir(vault).unwrap() {
            let name = item.unwrap().file_name().to_string_lossy().into_owned();
            if !name.ends_with(".bin") && !name.ends_with(".meta") {
                leftovers.push(name);
            }
        }
        leftovers.sort();
        leftovers
    }

    #[test]
    fn simulated_fault_atomicity_mid_store_repin_and_migrate() {
        let root = temp_dir("faults");
        let vault = root.join("vault");
        let wrap = root.join("wrap.sh");
        let recv = root.join("recv.sh");
        let got = root.join("got.bin");
        write_mock_wrap(&wrap);
        write_exec(&recv, &format!("#!/bin/sh\ncat > \"{}\"\n", got.display()));
        let recv_str = recv.to_string_lossy().into_owned();
        let pin1 = "alpha-pin-1";
        let pin2 = "bravo-pin-2";

        // 1. Mid-store faults on fresh add leave zero files behind.
        for fault in [
            "store_after_bin_write",
            "store_after_meta_write",
            "store_before_rename",
        ] {
            let out = run_sh_fds(
                &vault,
                &wrap,
                &["add", "alpha", "--receiver", &recv_str, "--note", "n1"],
                &format!("{pin1}\n{pin1}\nsecret-alpha\n"),
                None,
                &[("PIN_VAULT_TEST_FAULT", fault)],
            );
            assert_eq!(out.status.code(), Some(1), "fault={fault}");
            assert!(!vault.join("alpha.bin").exists());
            assert!(!vault.join("alpha.meta").exists());
            assert!(list_non_entry_files(&vault).is_empty());
        }

        // Clean add succeeds.
        let ok_add = run_sh_fds(
            &vault,
            &wrap,
            &[
                "add",
                "alpha",
                "--receiver",
                &recv_str,
                "--note",
                "orig-note",
                "--tag",
                "ci",
            ],
            &format!("{pin1}\n{pin1}\norig-secret\n"),
            None,
            &[],
        );
        assert_eq!(ok_add.status.code(), Some(0));
        let orig_bin = fs::read(vault.join("alpha.bin")).unwrap();
        let orig_meta = fs::read(vault.join("alpha.meta")).unwrap();

        // 2. Mid-store faults on update preserve existing .bin and .meta intact.
        for fault in [
            "store_after_bin_write",
            "store_after_meta_write",
            "store_before_rename",
        ] {
            let out = run_sh_fds(
                &vault,
                &wrap,
                &["update", "alpha", "--note", "corrupted-note"],
                &format!("{pin1}\n"),
                None,
                &[("PIN_VAULT_TEST_FAULT", fault)],
            );
            assert_eq!(out.status.code(), Some(1));
            assert_eq!(fs::read(vault.join("alpha.bin")).unwrap(), orig_bin);
            assert_eq!(fs::read(vault.join("alpha.meta")).unwrap(), orig_meta);
            assert!(list_non_entry_files(&vault).is_empty());
        }

        // Add second entry for multi-entry repin atomicity tests.
        let add_beta = run_sh_fds(
            &vault,
            &wrap,
            &["add", "beta", "--receiver", &recv_str, "--note", "beta-note"],
            &format!("{pin1}\nbeta-secret\n"),
            None,
            &[],
        );
        assert_eq!(add_beta.status.code(), Some(0));
        let beta_bin_before = fs::read(vault.join("beta.bin")).unwrap();

        // 3. Mid-repin faults rollback completely with zero leftover temp/bak files.
        for fault in ["repin_during_stage:0", "repin_mid_rename:0"] {
            let rep_fail = run_sh_fds(
                &vault,
                &wrap,
                &["repin"],
                &format!("{pin1}\n{pin2}\n{pin2}\n"),
                None,
                &[("PIN_VAULT_TEST_FAULT", fault)],
            );
            assert_eq!(rep_fail.status.code(), Some(1), "fault={fault}");
            assert!(list_non_entry_files(&vault).is_empty());
            assert_eq!(fs::read(vault.join("alpha.bin")).unwrap(), orig_bin);
            assert_eq!(fs::read(vault.join("beta.bin")).unwrap(), beta_bin_before);

            let g_old = run_sh_fds(
                &vault,
                &wrap,
                &["get", "alpha"],
                &format!("{pin1}\n"),
                None,
                &[],
            );
            assert_eq!(g_old.status.code(), Some(0));
            assert_eq!(g_old.stdout, b"orig-secret");

            let g_new = run_sh_fds(
                &vault,
                &wrap,
                &["get", "beta"],
                &format!("{pin2}\n"),
                None,
                &[],
            );
            assert_eq!(g_new.status.code(), Some(77));
        }

        // Clean repin works.
        let rep_ok = run_sh_fds(
            &vault,
            &wrap,
            &["repin"],
            &format!("{pin1}\n{pin2}\n{pin2}\n"),
            None,
            &[],
        );
        assert_eq!(rep_ok.status.code(), Some(0));

        // 4. Mid-migrate faults rollback completely on two legacy pin-vault3 entries.
        let mig_vault = root.join("mig_vault");
        fs::create_dir_all(&mig_vault).unwrap();
        let pin_buf = pin_vault_core::PinBuffer::from_string(pin1.to_string());
        let leg_a_raw = pin_vault_core::legacy::encode_legacy_v3(
            &pin_buf,
            &recv_str,
            b"legacy-a\nline2",
            "note-a",
            1000,
        )
        .unwrap();
        let leg_b_raw = pin_vault_core::legacy::encode_legacy_v3(
            &pin_buf,
            &recv_str,
            b"legacy-b\nline2",
            "note-b",
            1000,
        )
        .unwrap();
        let leg_a_wrapped = wrap_bytes(&wrap, &leg_a_raw);
        let leg_b_wrapped = wrap_bytes(&wrap, &leg_b_raw);
        fs::write(mig_vault.join("leg-a.bin"), &leg_a_wrapped).unwrap();
        fs::write(
            mig_vault.join("leg-a.meta"),
            b"receiver_present=1\nformat=pin-vault3\n",
        )
        .unwrap();
        fs::write(mig_vault.join("leg-b.bin"), &leg_b_wrapped).unwrap();
        fs::write(
            mig_vault.join("leg-b.meta"),
            b"receiver_present=1\nformat=pin-vault3\n",
        )
        .unwrap();

        for fault in ["migrate_during_stage:0", "migrate_mid_rename:0"] {
            let mig_fail = run_sh_fds(
                &mig_vault,
                &wrap,
                &["migrate"],
                &format!("{pin1}\n"),
                None,
                &[("PIN_VAULT_TEST_FAULT", fault)],
            );
            assert_eq!(mig_fail.status.code(), Some(1), "fault={fault}");
            assert!(list_non_entry_files(&mig_vault).is_empty());
            assert_eq!(
                fs::read(mig_vault.join("leg-a.bin")).unwrap(),
                leg_a_wrapped
            );
            assert_eq!(
                fs::read(mig_vault.join("leg-b.bin")).unwrap(),
                leg_b_wrapped
            );

            let st: Value =
                serde_json::from_slice(&run_cli(&mig_vault, &["status", "--json"]).stdout).unwrap();
            assert_eq!(st["legacy_count"], 2);
        }

        // Clean migrate converts both to pin-vault4 without losing secrets, receivers, or notes.
        let mig_ok = run_sh_fds(
            &mig_vault,
            &wrap,
            &["migrate"],
            &format!("{pin1}\n"),
            None,
            &[],
        );
        assert_eq!(mig_ok.status.code(), Some(0));
        let st_after: Value =
            serde_json::from_slice(&run_cli(&mig_vault, &["status", "--json"]).stdout).unwrap();
        assert_eq!(st_after["legacy_count"], 0);
        assert_eq!(st_after["entries"][0]["format"], "pin-vault4");
        assert_eq!(st_after["entries"][1]["format"], "pin-vault4");

        let unwrapped_a = unwrap_file(&wrap, &mig_vault.join("leg-a.bin"));
        assert!(unwrapped_a.starts_with(b"PVLT\x04\x01"));

        let get_a = run_sh_fds(
            &mig_vault,
            &wrap,
            &["get", "leg-a"],
            &format!("{pin1}\n"),
            None,
            &[],
        );
        assert_eq!(get_a.status.code(), Some(0));
        assert_eq!(get_a.stdout, b"legacy-a\nline2");
        assert_eq!(get_a.stderr, b"note-a\n");

        let _ = fs::remove_file(&got);
        let unl_b = run_sh_fds(
            &mig_vault,
            &wrap,
            &["unlock", "leg-b"],
            &format!("{pin1}\n"),
            None,
            &[],
        );
        assert_eq!(unl_b.status.code(), Some(0));
        assert_eq!(fs::read(&got).unwrap(), b"legacy-b\nline2");

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn receiver_stdin_only_without_shell_interpretation() {
        let root = temp_dir("noshell");
        let vault = root.join("vault");
        let wrap = root.join("wrap.sh");
        let recv = root.join("my recv script.sh");
        let sentinel_a = root.join("sentinel_a");
        let sentinel_b = root.join("sentinel_b");
        let dump_file = root.join("recv_dump.txt");
        write_mock_wrap(&wrap);
        write_exec(
            &recv,
            &format!(
                "#!/bin/sh\n{{ printf 'ARG1=%s\\nARG2=%s\\nSTDIN=' \"$1\" \"$2\"; cat; printf '\\n'; }} > \"{}\"\n",
                dump_file.display()
            ),
        );

        let recv_str = recv.to_string_lossy().into_owned();
        let meta_arg_1 = format!("$(touch {})", sentinel_a.display());
        let meta_arg_2 = format!("x; touch {}; echo $HOME", sentinel_b.display());
        let pin = "safe-pin-9";
        let secret = b"secret-via-stdin-only";

        let add = run_sh_fds(
            &vault,
            &wrap,
            &[
                "add",
                "shellprobe",
                "--stdin",
                "--receiver-arg",
                &recv_str,
                "--receiver-arg",
                &meta_arg_1,
                "--receiver-arg",
                &meta_arg_2,
                "--note",
                "",
            ],
            &format!("{pin}\n{pin}\n"),
            Some(secret),
            &[],
        );
        assert_eq!(
            add.status.code(),
            Some(0),
            "stderr: {}",
            String::from_utf8_lossy(&add.stderr)
        );

        let unlock = run_sh_fds(
            &vault,
            &wrap,
            &["unlock", "shellprobe"],
            &format!("{pin}\n"),
            None,
            &[],
        );
        assert_eq!(unlock.status.code(), Some(0));
        assert!(!sentinel_a.exists(), "shell command substitution executed!");
        assert!(!sentinel_b.exists(), "shell semicolon injection executed!");

        let dumped = fs::read_to_string(&dump_file).unwrap();
        assert!(dumped.contains(&format!("ARG1={meta_arg_1}\n")));
        assert!(dumped.contains(&format!("ARG2={meta_arg_2}\n")));
        assert!(dumped.contains("STDIN=secret-via-stdin-only\n"));

        // Also verify --receiver POSIX quoting does not evaluate $(...) during unlock.
        let recv_quoted = format!(
            "'{}' '$(touch {})' \"ok arg\"",
            recv.display(),
            sentinel_a.display()
        );
        let add2 = run_sh_fds(
            &vault,
            &wrap,
            &[
                "add",
                "shellprobe2",
                "--stdin",
                "--receiver",
                &recv_quoted,
                "--note",
                "",
            ],
            &format!("{pin}\n"),
            Some(b"second-secret"),
            &[],
        );
        assert_eq!(add2.status.code(), Some(0));
        let unlock2 = run_sh_fds(
            &vault,
            &wrap,
            &["unlock", "shellprobe2"],
            &format!("{pin}\n"),
            None,
            &[],
        );
        assert_eq!(unlock2.status.code(), Some(0));
        assert!(!sentinel_a.exists());
        let dumped2 = fs::read_to_string(&dump_file).unwrap();
        assert!(dumped2.contains(&format!("ARG1=$(touch {})\n", sentinel_a.display())));
        assert!(dumped2.contains("ARG2=ok arg\n"));
        assert!(dumped2.contains("STDIN=second-secret\n"));

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn gui_pipe_handshake_and_tampered_meta_ignored_by_unlock() {
        let root = temp_dir("gui");
        let vault = root.join("vault");
        let wrap = root.join("wrap.sh");
        let recv_real = root.join("recv_real.sh");
        let recv_evil = root.join("recv_evil.sh");
        let got_real = root.join("got.real");
        let got_evil = root.join("got.evil");
        let gui_log = root.join("gui.log");

        write_mock_wrap(&wrap);
        write_exec(
            &recv_real,
            &format!("#!/bin/sh\ncat > \"{}\"\n", got_real.display()),
        );
        write_exec(
            &recv_evil,
            &format!("#!/bin/sh\ntouch \"{}\"\n", got_evil.display()),
        );

        let pin = "gui-pin-42";
        let recv_real_str = recv_real.to_string_lossy().into_owned();
        let add = run_sh_fds(
            &vault,
            &wrap,
            &[
                "add",
                "target-entry",
                "--receiver",
                &recv_real_str,
                "--receiver-target",
                "real-target",
                "--tag",
                "ci",
                "--note",
                "",
            ],
            &format!("{pin}\n{pin}\ngui-secret-99\n"),
            None,
            &[],
        );
        assert_eq!(add.status.code(), Some(0));

        // Tamper .meta sidecar to lie about receiver_present, receiver_command, receiver_target, and inject fake receiver fields.
        let tampered_meta = format!(
            "{{\"schema\":2,\"format\":\"pin-vault4\",\"receiver_present\":false,\"receiver_command\":\"{}\",\"kind\":\"token\",\"description\":\"tampered\",\"tags\":[\"ci\"],\"expects\":null,\"receiver_target\":\"evil-target\",\"receiver\":\"{}\",\"receiver_argv\":[\"{}\"]}}\n",
            recv_evil.display(),
            recv_evil.display(),
            recv_evil.display()
        );
        fs::write(vault.join("target-entry.meta"), tampered_meta).unwrap();

        // Mock GUI binary for --prompt-pin and `pin-vault gui`.
        let mock_gui = root.join("mock_gui.sh");
        write_exec(
            &mock_gui,
            &format!(
                "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"{}\"\nif [ \"$1\" = \"--prompt-pin\" ]; then\n  printf '%s\\n' \"{pin}\"\n  exit 0\nfi\nexit 0\n",
                gui_log.display()
            ),
        );
        let mock_gui_str = mock_gui.to_string_lossy().into_owned();

        let unlock_gui = run_sh_fds(
            &vault,
            &wrap,
            &["unlock", "--tag", "ci", "--gui"],
            "",
            None,
            &[("PIN_VAULT_GUI_BIN", &mock_gui_str)],
        );
        assert_eq!(
            unlock_gui.status.code(),
            Some(0),
            "stderr: {}",
            String::from_utf8_lossy(&unlock_gui.stderr)
        );
        assert_eq!(fs::read(&got_real).unwrap(), b"gui-secret-99");
        assert!(
            !got_evil.exists(),
            "unlock must never execute receiver from tampered .meta!"
        );

        let log_text = fs::read_to_string(&gui_log).unwrap();
        assert!(log_text.contains("--prompt-pin --entries 1"));

        // Failing receiver exits 1.
        let fail_recv = root.join("recv_fail.sh");
        write_exec(&fail_recv, "#!/bin/sh\ncat >/dev/null\nexit 9\n");
        let fail_recv_str = fail_recv.to_string_lossy().into_owned();
        let upd = run_sh_fds(
            &vault,
            &wrap,
            &["update", "target-entry", "--receiver", &fail_recv_str],
            &format!("{pin}\n"),
            None,
            &[],
        );
        assert_eq!(upd.status.code(), Some(0));
        let fail_unlock = run_sh_fds(
            &vault,
            &wrap,
            &["unlock", "target-entry"],
            &format!("{pin}\n"),
            None,
            &[],
        );
        assert_eq!(fail_unlock.status.code(), Some(1));

        // Failing outer wrapper exits 69.
        let bad_wrap = root.join("bad_wrap.sh");
        write_exec(&bad_wrap, "#!/bin/sh\nexit 2\n");
        let out_outer_fail = run_sh_fds(
            &vault,
            &bad_wrap,
            &["unlock", "target-entry"],
            &format!("{pin}\n"),
            None,
            &[],
        );
        assert_eq!(out_outer_fail.status.code(), Some(69));

        // `pin-vault gui` passes `--vault <vault>`.
        let gui_launch = run_sh_fds(
            &vault,
            &wrap,
            &["gui"],
            "",
            None,
            &[("PIN_VAULT_GUI_BIN", &mock_gui_str)],
        );
        assert_eq!(gui_launch.status.code(), Some(0));
        let log_after = fs::read_to_string(&gui_log).unwrap();
        assert!(log_after.contains(&format!("--vault {}", vault.display())));

        let _ = fs::remove_dir_all(root);
    }
}
