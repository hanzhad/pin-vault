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
    let dir = std::env::temp_dir().join(format!("pv-cli-{label}-{}-{nanos}", std::process::id()));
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
fn help_edit_and_empty_metadata_commands() {
    let root = temp_dir("meta-empty");
    let missing = root.join("missing-vault");

    let help = run_cli(&missing, &["--help"]);
    assert_eq!(help.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&help.stdout).starts_with("usage: pin-vault"));
    assert!(help.stderr.is_empty());

    let short_help = run_cli(&missing, &["-h"]);
    assert_eq!(short_help.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&short_help.stdout).starts_with("usage: pin-vault"));
    assert!(short_help.stderr.is_empty());

    let edit = run_cli(&missing, &["edit", "gate"]);
    assert_eq!(edit.status.code(), Some(64));
    assert!(String::from_utf8_lossy(&edit.stderr).contains("update"));

    // status --json on missing directory must exit 0 and not create directory.
    let status_missing = run_cli(&missing, &["status", "--json"]);
    assert_eq!(status_missing.status.code(), Some(0));
    assert!(status_missing.stderr.is_empty());
    assert!(!missing.exists());
    let raw = &status_missing.stdout;
    assert!(!raw.starts_with(b"\xef\xbb\xbf"));
    assert!(!raw.contains(&b'\r'));
    assert!(raw.ends_with(b"\n"));
    let parsed: Value = serde_json::from_slice(raw).unwrap();
    assert_eq!(parsed["version"], 2);
    assert_eq!(parsed["vault_exists"], false);
    assert_eq!(parsed["entry_count"], 0);
    assert_eq!(parsed["legacy_count"], 0);
    assert_eq!(parsed["entries"].as_array().unwrap().len(), 0);

    // list --json on missing directory must exit 0 and not create directory.
    let list_missing = run_cli(&missing, &["list", "--json"]);
    assert_eq!(list_missing.status.code(), Some(0));
    assert!(list_missing.stderr.is_empty());
    assert!(!missing.exists());
    let list_parsed: Value = serde_json::from_slice(&list_missing.stdout).unwrap();
    assert_eq!(list_parsed["version"], 2);
    assert_eq!(list_parsed["entries"].as_array().unwrap().len(), 0);

    // Plain status on missing directory.
    let plain_status = run_cli(&missing, &["status"]);
    assert_eq!(plain_status.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&plain_status.stdout).trim(),
        "nothing stored yet: pin-vault add <name>"
    );
    assert!(!missing.exists());

    // Unknown --schema -> exit 64.
    let bad_schema = run_cli(&missing, &["status", "--json", "--schema", "9"]);
    assert_eq!(bad_schema.status.code(), Some(64));

    let _ = fs::remove_dir_all(root);
}

#[test]
fn list_and_status_read_metadata_without_outer_unwrap() {
    let root = temp_dir("meta-pop");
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
        b"receiver_present=0\nformat=pin-vault3\n",
    )
    .unwrap();

    fs::write(vault.join("legacy-no-meta.bin"), b"opaque-legacy").unwrap();

    // Use a non-existent PIN_VAULT_WRAP to prove status/list never call outer unwrap.
    let st = Command::new(bin_path())
        .args(["status", "--json"])
        .env("PIN_VAULT_HOME", &vault)
        .env("PIN_VAULT_WRAP", "/nonexistent/wrap-must-not-run")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(st.status.code(), Some(0));
    assert!(st.stderr.is_empty());
    let st_json: Value = serde_json::from_slice(&st.stdout).unwrap();
    assert_eq!(st_json["version"], 2);
    assert_eq!(st_json["vault_exists"], true);
    assert_eq!(st_json["entry_count"], 3);
    assert_eq!(st_json["legacy_count"], 2);

    let names: Vec<&str> = st_json["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["alpha", "legacy-no-meta", "zeta"]);

    // --schema 1 parity
    let st1 = Command::new(bin_path())
        .args(["status", "--json", "--schema", "1"])
        .env("PIN_VAULT_HOME", &vault)
        .env("PIN_VAULT_WRAP", "/nonexistent/wrap-must-not-run")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(st1.status.code(), Some(0));
    let st1_json: Value = serde_json::from_slice(&st1.stdout).unwrap();
    assert_eq!(st1_json["version"], 1);
    assert_eq!(st1_json["entries"][0]["name"], "alpha");
    assert_eq!(st1_json["entries"][0]["receiver_present"], false);
    assert_eq!(st1_json["entries"][1]["name"], "legacy-no-meta");
    assert!(st1_json["entries"][1]["receiver_present"].is_null());
    assert_eq!(st1_json["entries"][2]["name"], "zeta");
    assert_eq!(st1_json["entries"][2]["receiver_present"], true);
    assert!(st1_json["entries"][2].get("receiver_command").is_none());

    // list filters
    let list_tag = Command::new(bin_path())
        .args(["list", "--json", "--tag", "ci", "--kind", "token"])
        .env("PIN_VAULT_HOME", &vault)
        .env("PIN_VAULT_WRAP", "/nonexistent/wrap-must-not-run")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(list_tag.status.code(), Some(0));
    let list_json: Value = serde_json::from_slice(&list_tag.stdout).unwrap();
    assert_eq!(list_json["entries"].as_array().unwrap().len(), 1);
    assert_eq!(list_json["entries"][0]["name"], "zeta");
    assert_eq!(
        list_json["entries"][0]["receiver_command"],
        "/usr/local/bin/ci-runners unlock"
    );
    assert_eq!(list_json["entries"][0]["tags"], serde_json::json!(["ci", "prod"]));

    // Human-readable list shows receiver_command when present.
    let list_human = Command::new(bin_path())
        .args(["list", "--tag", "ci"])
        .env("PIN_VAULT_HOME", &vault)
        .env("PIN_VAULT_WRAP", "/nonexistent/wrap-must-not-run")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(list_human.status.code(), Some(0));
    let human_text = String::from_utf8(list_human.stdout).unwrap();
    assert!(human_text.contains("receiver: /usr/local/bin/ci-runners unlock"));

    // Pre-PIN unlock missing / empty intersection checks
    let missing_unlock = run_cli(&vault, &["unlock", "no-such-entry"]);
    assert_eq!(missing_unlock.status.code(), Some(66));

    let empty_tag_unlock = run_cli(&vault, &["unlock", "--tag", "nonexistent"]);
    assert_eq!(empty_tag_unlock.status.code(), Some(66));

    let empty_intersection = run_cli(&vault, &["unlock", "alpha", "--tag", "ci"]);
    assert_eq!(empty_intersection.status.code(), Some(66));

    let _ = fs::remove_dir_all(root);
}

#[cfg(all(unix, feature = "test-seams"))]
mod unix_e2e {
    use super::*;
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    fn write_exec(path: &Path, content: &str) {
        fs::write(path, content).unwrap();
        let mut perms = fs::metadata(path).unwrap().permissions();
        perms.set_mode(0o700);
        fs::set_permissions(path, perms).unwrap();
    }

    // Helper using `sh -c` to open input/key FDs cleanly without O_CLOEXEC issues.
    fn run_via_sh_fds(
        vault: &Path,
        wrap: &Path,
        args: &[&str],
        input_lines: &str,
        key_bytes: Option<&[u8]>,
        stdin_bytes: Option<&[u8]>,
        extra_env: &[(&str, &str)],
    ) -> Output {
        let scratch = temp_dir("shfd");
        let in_path = scratch.join("input.txt");
        fs::write(&in_path, input_lines).unwrap();
        let key_path = scratch.join("keys.bin");
        if let Some(bytes) = key_bytes {
            fs::write(&key_path, bytes).unwrap();
        }
        let stdin_path = scratch.join("stdin.bin");
        if let Some(bytes) = stdin_bytes {
            fs::write(&stdin_path, bytes).unwrap();
        }

        let mut script = format!(
            "exec 7<\"{}\"\nexport PIN_VAULT_INPUT_FD=7\n",
            in_path.display()
        );
        if key_bytes.is_some() {
            script.push_str(&format!(
                "exec 8<\"{}\"\nexport PIN_VAULT_KEY_FD=8\n",
                key_path.display()
            ));
        }
        let stdin_redir = if stdin_bytes.is_some() {
            format!("<\"{}\"", stdin_path.display())
        } else {
            "</dev/null".to_string()
        };
        script.push_str(&format!("exec \"$@\" {stdin_redir}\n"));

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
            .env_remove("PIN_VAULT_KEY_FD");
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        let out = cmd.output().unwrap();
        let _ = fs::remove_dir_all(scratch);
        out
    }

    #[test]
    fn full_cli_lifecycle_v4_metadata_unlock_gui_migrate_repin() {
        let root = temp_dir("e2e");
        let vault = root.join("vault");
        let wrap = root.join("wrap.sh");
        let recv_ok = root.join("recv_ok.sh");
        let recv_fail = root.join("recv_fail.sh");
        let got_alpha = root.join("got.alpha");
        let got_arg = root.join("got.arg");

        write_exec(
            &wrap,
            "#!/bin/sh\ncase \"$1\" in\nwrap) LC_ALL=C tr '\\000-\\377' '\\001-\\377\\000' ;;\nunwrap) LC_ALL=C tr '\\001-\\377\\000' '\\000-\\377' ;;\n*) exit 64 ;;\nesac\n",
        );
        write_exec(
            &recv_ok,
            &format!("#!/bin/sh\ncat > \"{}\"\n", got_alpha.display()),
        );
        write_exec(&recv_fail, "#!/bin/sh\ncat >/dev/null\nexit 3\n");

        let recv_space = root.join("my recv.sh");
        write_exec(
            &recv_space,
            &format!("#!/bin/sh\nprintf '%s|' \"$1\" > \"{}\"\ncat >> \"{}\"\n", got_arg.display(), got_arg.display()),
        );

        let pin1 = "hunter22";
        let pin2 = "correct-horse-9";

        // 1. Add first entry with metadata and --receiver
        let recv_ok_str = recv_ok.to_string_lossy().into_owned();
        let add1 = run_via_sh_fds(
            &vault,
            &wrap,
            &[
                "add",
                "alpha",
                "--receiver",
                &recv_ok_str,
                "--note",
                "primary note",
                "--kind",
                "token",
                "--description",
                "Primary CI token",
                "--tag",
                "ci",
                "--tag",
                "prod",
                "--expects",
                "PAT on stdin",
                "--receiver-target",
                "ci-runners",
            ],
            &format!("{pin1}\n{pin1}\ntok-alpha-1\n"),
            None,
            None,
            &[],
        );
        assert_eq!(add1.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&add1.stderr));

        // 2. Add second entry with --stdin (exact binary/multiline) and --receiver-arg (path with spaces!)
        let recv_space_str = recv_space.to_string_lossy().into_owned();
        let binary_secret = b"line1\n  line2 \t\nno-nl";
        let add2 = run_via_sh_fds(
            &vault,
            &wrap,
            &[
                "add",
                "bravo",
                "--stdin",
                "--receiver-arg",
                &recv_space_str,
                "--receiver-arg",
                "arg-one",
                "--note",
                "",
                "--tag",
                "ops",
            ],
            &format!("{pin1}\n"),
            None,
            Some(binary_secret),
            &[],
        );
        assert_eq!(add2.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&add2.stderr));

        // 3. Add third entry with empty receiver and failing receiver fourth entry
        let recv_fail_str = recv_fail.to_string_lossy().into_owned();
        let add3 = run_via_sh_fds(
            &vault,
            &wrap,
            &["add", "charlie", "--receiver", "", "--note", ""],
            &format!("{pin1}\ntok-charlie-3\n"),
            None,
            None,
            &[],
        );
        assert_eq!(add3.status.code(), Some(0));

        // 4. get piped exact bytes + note on stderr
        let get_alpha = run_via_sh_fds(&vault, &wrap, &["get", "alpha"], &format!("{pin1}\n"), None, None, &[]);
        assert_eq!(get_alpha.status.code(), Some(0));
        assert_eq!(get_alpha.stdout, b"tok-alpha-1");
        assert_eq!(get_alpha.stderr, b"primary note\n");

        let get_bravo = run_via_sh_fds(&vault, &wrap, &["get", "bravo"], &format!("{pin1}\n"), None, None, &[]);
        assert_eq!(get_bravo.status.code(), Some(0));
        assert_eq!(get_bravo.stdout, binary_secret);
        assert!(get_bravo.stderr.is_empty());

        // 5. get with PIN_VAULT_KEY_FD menu (Down -> bravo)
        let get_menu = run_via_sh_fds(
            &vault,
            &wrap,
            &["get"],
            &format!("{pin1}\n"),
            Some(b"\x1b[B\n"),
            None,
            &[],
        );
        assert_eq!(get_menu.status.code(), Some(0));
        assert_eq!(get_menu.stdout, binary_secret);

        // Esc in menu cancels without consuming PIN
        let get_esc = run_via_sh_fds(
            &vault,
            &wrap,
            &["get"],
            &format!("{pin1}\n"),
            Some(b"\x1b"),
            None,
            &[],
        );
        assert_ne!(get_esc.status.code(), Some(0));
        assert!(get_esc.stdout.is_empty());

        // 5b. get with PIN_VAULT_INPUT_FD alone uses numbered list
        let get_numbered = run_via_sh_fds(
            &vault,
            &wrap,
            &["get"],
            &format!("2\n{pin1}\n"),
            None,
            None,
            &[],
        );
        assert_eq!(get_numbered.status.code(), Some(0));
        assert_eq!(get_numbered.stdout, binary_secret);

        // 5c. duplicate add fails before PIN naming update
        let dup_add = run_via_sh_fds(
            &vault,
            &wrap,
            &["add", "alpha"],
            "wrongpin\n",
            None,
            None,
            &[],
        );
        assert_eq!(dup_add.status.code(), Some(64));
        assert!(String::from_utf8_lossy(&dup_add.stderr).contains("update"));

        // 5d. add --stdin empty and >65536 bytes fail with 64
        let empty_stdin = run_via_sh_fds(
            &vault,
            &wrap,
            &["add", "empty-s", "--stdin", "--receiver", "", "--note", ""],
            &format!("{pin1}\n"),
            None,
            Some(b""),
            &[],
        );
        assert_eq!(empty_stdin.status.code(), Some(64));

        let big_over = vec![b'x'; 65_537];
        let big_stdin = run_via_sh_fds(
            &vault,
            &wrap,
            &["add", "big-s", "--stdin", "--receiver", "", "--note", ""],
            &format!("{pin1}\n"),
            None,
            Some(&big_over),
            &[],
        );
        assert_eq!(big_stdin.status.code(), Some(64));

        // 5e. update via PIN_VAULT_KEY_FD menu (Down twice -> note)
        let upd_menu = run_via_sh_fds(
            &vault,
            &wrap,
            &["update", "alpha"],
            &format!("{pin1}\nmenu-updated-note\n"),
            Some(b"\x1b[B\x1b[B\n"),
            None,
            &[],
        );
        assert_eq!(upd_menu.status.code(), Some(0));
        let get_after_menu = run_via_sh_fds(&vault, &wrap, &["get", "alpha"], &format!("{pin1}\n"), None, None, &[]);
        assert_eq!(get_after_menu.stderr, b"menu-updated-note\n");

        // 6. unlock --tag ci unlocks only alpha
        let unlock_ci = run_via_sh_fds(&vault, &wrap, &["unlock", "--tag", "ci"], &format!("{pin1}\n"), None, None, &[]);
        assert_eq!(unlock_ci.status.code(), Some(0));
        assert_eq!(fs::read(&got_alpha).unwrap(), b"tok-alpha-1");
        assert!(!got_arg.exists());

        // unlock --group ops unlocks bravo (with spaces in receiver path + arg)
        let unlock_ops = run_via_sh_fds(&vault, &wrap, &["unlock", "--group", "ops"], &format!("{pin1}\n"), None, None, &[]);
        assert_eq!(unlock_ops.status.code(), Some(0));
        let mut expected_arg_out = b"arg-one|".to_vec();
        expected_arg_out.extend_from_slice(binary_secret);
        assert_eq!(fs::read(&got_arg).unwrap(), expected_arg_out);

        // 7. unlock --gui via PIN_VAULT_GUI_BIN
        let _ = fs::remove_file(&got_alpha);
        let fake_gui = root.join("fake-gui.sh");
        write_exec(
            &fake_gui,
            &format!("#!/bin/sh\nif [ \"$1\" = \"--prompt-pin\" ]; then printf '%s\\n' \"{pin1}\"; exit 0; fi\nprintf '%s\\n' \"$*\" > \"{}\"\n", root.join("gui.args").display()),
        );
        let fake_gui_str = fake_gui.to_string_lossy().into_owned();
        let unlock_gui = run_via_sh_fds(
            &vault,
            &wrap,
            &["unlock", "alpha", "--gui"],
            "",
            None,
            None,
            &[("PIN_VAULT_GUI_BIN", &fake_gui_str)],
        );
        assert_eq!(unlock_gui.status.code(), Some(0));
        assert_eq!(fs::read(&got_alpha).unwrap(), b"tok-alpha-1");

        // gui cancel -> 77
        let cancel_gui = root.join("cancel-gui.sh");
        write_exec(&cancel_gui, "#!/bin/sh\nexit 77\n");
        let cancel_gui_str = cancel_gui.to_string_lossy().into_owned();
        let unlock_cancel = run_via_sh_fds(
            &vault,
            &wrap,
            &["unlock", "alpha", "--gui"],
            "",
            None,
            None,
            &[("PIN_VAULT_GUI_BIN", &cancel_gui_str)],
        );
        assert_eq!(unlock_cancel.status.code(), Some(77));

        // 8. pin-vault gui launches GUI with --vault
        let gui_cmd = run_via_sh_fds(
            &vault,
            &wrap,
            &["gui"],
            "",
            None,
            None,
            &[("PIN_VAULT_GUI_BIN", &fake_gui_str)],
        );
        assert_eq!(gui_cmd.status.code(), Some(0));
        let gui_args = fs::read_to_string(root.join("gui.args")).unwrap();
        assert!(gui_args.contains("--vault"));

        // 9. update metadata-only skips interactive menu and clears fields with ""
        let upd_meta = run_via_sh_fds(
            &vault,
            &wrap,
            &[
                "update",
                "alpha",
                "--kind",
                "",
                "--description",
                "Updated desc",
                "--clear-tags",
                "--expects",
                "",
                "--receiver-target",
                "",
            ],
            &format!("{pin1}\n"),
            None,
            None,
            &[],
        );
        assert_eq!(upd_meta.status.code(), Some(0));
        let st_after = run_cli(&vault, &["status", "--json"]);
        let st_val: Value = serde_json::from_slice(&st_after.stdout).unwrap();
        let alpha_meta = &st_val["entries"][0];
        assert_eq!(alpha_meta["name"], "alpha");
        assert!(alpha_meta["kind"].is_null());
        assert_eq!(alpha_meta["description"], "Updated desc");
        assert_eq!(alpha_meta["tags"], serde_json::json!([]));
        assert!(alpha_meta["expects"].is_null());
        assert!(alpha_meta["receiver_target"].is_null());

        // 10. Failing receiver continues remaining entries and exits 1
        let add4 = run_via_sh_fds(
            &vault,
            &wrap,
            &["add", "delta", "--receiver", &recv_fail_str, "--note", ""],
            &format!("{pin1}\ntok-delta\n"),
            None,
            None,
            &[],
        );
        assert_eq!(add4.status.code(), Some(0));
        let _ = fs::remove_file(&got_alpha);
        let unlock_all = run_via_sh_fds(&vault, &wrap, &["unlock"], &format!("{pin1}\n"), None, None, &[]);
        assert_eq!(unlock_all.status.code(), Some(1));
        assert_eq!(fs::read(&got_alpha).unwrap(), b"tok-alpha-1");
        assert!(String::from_utf8_lossy(&unlock_all.stderr).contains("delta"));

        // 11. Write a legacy pin-vault3 entry via core, verify migrate upgrades it and skips v4
        let legacy_blob = pin_vault_core::legacy::encode_legacy_v3(
            &pin_vault_core::PinBuffer::from_string(pin1.to_string()),
            &recv_ok_str,
            b"legacy-val",
            "legacy-note",
            1000,
        )
        .unwrap();
        let wrapped_legacy = {
            let mut child = Command::new(&wrap)
                .arg("wrap")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            child.stdin.take().unwrap().write_all(&legacy_blob).unwrap();
            child.wait_with_output().unwrap().stdout
        };
        fs::write(vault.join("legacy3.bin"), wrapped_legacy).unwrap();
        fs::write(
            vault.join("legacy3.meta"),
            b"receiver_present=1\nformat=pin-vault3\n",
        )
        .unwrap();

        let mig = run_via_sh_fds(
            &vault,
            &wrap,
            &["migrate", "legacy3", "legacy3"],
            &format!("{pin1}\n"),
            None,
            None,
            &[],
        );
        assert_eq!(mig.status.code(), Some(0));
        assert!(String::from_utf8_lossy(&mig.stdout).contains("1 entry/entries (0 skipped)"));
        let st_mig: Value = serde_json::from_slice(&run_cli(&vault, &["status", "--json"]).stdout).unwrap();
        assert_eq!(st_mig["legacy_count"], 0);

        let mig_all = run_via_sh_fds(&vault, &wrap, &["migrate"], &format!("{pin1}\n"), None, None, &[]);
        assert_eq!(mig_all.status.code(), Some(0));
        assert!(String::from_utf8_lossy(&mig_all.stdout).contains("0 entry/entries (5 skipped)"));

        // 12. repin transitions all entries to pin2
        let rep = run_via_sh_fds(
            &vault,
            &wrap,
            &["repin"],
            &format!("{pin1}\n{pin2}\n{pin2}\n"),
            None,
            None,
            &[],
        );
        assert_eq!(rep.status.code(), Some(0));
        let get_old = run_via_sh_fds(&vault, &wrap, &["get", "legacy3"], &format!("{pin1}\n"), None, None, &[]);
        assert_eq!(get_old.status.code(), Some(77));
        let get_new = run_via_sh_fds(&vault, &wrap, &["get", "legacy3"], &format!("{pin2}\n"), None, None, &[]);
        assert_eq!(get_new.status.code(), Some(0));
        assert_eq!(get_new.stdout, b"legacy-val");
        assert_eq!(get_new.stderr, b"legacy-note\n");

        // 13. remove deletes both .bin and .meta
        let rm = run_via_sh_fds(&vault, &wrap, &["remove", "delta"], &format!("{pin2}\n"), None, None, &[]);
        assert_eq!(rm.status.code(), Some(0));
        assert!(!vault.join("delta.bin").exists());
        assert!(!vault.join("delta.meta").exists());

        let _ = fs::remove_dir_all(root);
    }
}
