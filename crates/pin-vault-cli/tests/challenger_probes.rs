#[cfg(unix)]
use std::fs;
#[cfg(unix)]
use std::path::PathBuf;
#[cfg(unix)]
use std::process::Command;
#[cfg(unix)]
use std::time::{SystemTime, UNIX_EPOCH};

use pin_vault_core::crypto::{
    encode_inner_payload, parse_inner_payload, validate_envelope_header, AEAD_ID_XCHACHA20_POLY1305,
    ENVELOPE_MAGIC, ENVELOPE_VERSION_V4, KDF_ID_ARGON2ID, MIN_ENVELOPE_LEN,
};
use pin_vault_core::{ExitCode, SecretBytes};

#[cfg(unix)]
fn bin_path() -> &'static str {
    env!("CARGO_BIN_EXE_pin-vault")
}

#[cfg(unix)]
fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir =
        std::env::temp_dir().join(format!("pv-probe-{label}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn inner_payload_and_header_bounds_reject_adversarial_inputs() {
    let secret = SecretBytes::new(b"probe-secret".to_vec()).unwrap();
    let mut raw = encode_inner_payload(&["/bin/cat".into()], &secret, "ok").unwrap();
    raw.push(0xAA);
    assert_eq!(
        parse_inner_payload(&raw).unwrap_err().exit_code(),
        ExitCode::AuthFailed
    );

    let mut hdr = vec![0u8; MIN_ENVELOPE_LEN];
    hdr[0..4].copy_from_slice(ENVELOPE_MAGIC);
    hdr[4] = ENVELOPE_VERSION_V4;
    hdr[5] = KDF_ID_ARGON2ID;
    hdr[6..10].copy_from_slice(&u32::MAX.to_le_bytes());
    hdr[10..14].copy_from_slice(&3u32.to_le_bytes());
    hdr[14..18].copy_from_slice(&1u32.to_le_bytes());
    hdr[34] = AEAD_ID_XCHACHA20_POLY1305;
    assert_eq!(
        validate_envelope_header(&hdr).unwrap_err().exit_code(),
        ExitCode::AuthFailed
    );

    hdr[6..10].copy_from_slice(&1_024u32.to_le_bytes());
    #[cfg(not(feature = "test-seams"))]
    assert_eq!(
        validate_envelope_header(&hdr).unwrap_err().exit_code(),
        ExitCode::AuthFailed
    );
    #[cfg(feature = "test-seams")]
    assert!(validate_envelope_header(&hdr).is_ok());
}

#[cfg(unix)]
#[test]
fn pre_kdf_malicious_headers_fail_fast_via_cli() {
    use std::os::unix::fs::PermissionsExt;

    let root = temp_dir("hdr-cli");
    let vault = root.join("vault");
    let wrap = root.join("wrap.sh");
    let in_file = root.join("pin.txt");
    fs::create_dir_all(&vault).unwrap();
    fs::write(
        &wrap,
        "#!/bin/sh\ncase \"$1\" in\nwrap) cat ;;\nunwrap) cat ;;\n*) exit 64 ;;\nesac\n",
    )
    .unwrap();
    let mut perms = fs::metadata(&wrap).unwrap().permissions();
    perms.set_mode(0o700);
    fs::set_permissions(&wrap, perms).unwrap();
    fs::write(&in_file, "probe-pin-99\n").unwrap();

    let mut hdr = vec![0u8; MIN_ENVELOPE_LEN];
    hdr[0..4].copy_from_slice(ENVELOPE_MAGIC);
    hdr[4] = ENVELOPE_VERSION_V4;
    hdr[5] = KDF_ID_ARGON2ID;
    hdr[6..10].copy_from_slice(&u32::MAX.to_le_bytes());
    hdr[10..14].copy_from_slice(&3u32.to_le_bytes());
    hdr[14..18].copy_from_slice(&1u32.to_le_bytes());
    hdr[34] = AEAD_ID_XCHACHA20_POLY1305;
    fs::write(vault.join("oom.bin"), &hdr).unwrap();

    #[cfg(not(feature = "test-seams"))]
    {
        let mut fast_hdr = hdr.clone();
        fast_hdr[6..10].copy_from_slice(&1_024u32.to_le_bytes());
        fs::write(vault.join("fastkdf.bin"), &fast_hdr).unwrap();
    }

    let script = format!("exec 7<\"{}\"\nexport PIN_VAULT_INPUT_FD=7\nexec \"$@\" </dev/null\n", in_file.display());
    let out_oom = Command::new("sh")
        .arg("-c")
        .arg(&script)
        .arg("sh")
        .arg(bin_path())
        .args(["get", "oom"])
        .env("PIN_VAULT_HOME", &vault)
        .env("PIN_VAULT_WRAP", &wrap)
        .output()
        .unwrap();
    assert_eq!(out_oom.status.code(), Some(77));

    #[cfg(not(feature = "test-seams"))]
    {
        let out_fast = Command::new("sh")
            .arg("-c")
            .arg(&script)
            .arg("sh")
            .arg(bin_path())
            .args(["get", "fastkdf"])
            .env("PIN_VAULT_HOME", &vault)
            .env("PIN_VAULT_WRAP", &wrap)
            .output()
            .unwrap();
        assert_eq!(out_fast.status.code(), Some(77));
    }

    let _ = fs::remove_dir_all(root);
}

#[cfg(all(unix, feature = "test-seams"))]
mod unix_seams_probes {
    use super::*;
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::process::{Output, Stdio};

    fn run_cli(home: &Path, args: &[&str]) -> Output {
        Command::new(bin_path())
            .args(args)
            .env("PIN_VAULT_HOME", home)
            .stdin(Stdio::null())
            .output()
            .unwrap()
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
            "#!/bin/sh\ncase \"$1\" in\nwrap) LC_ALL=C tr '\\000-\\377' '\\001-\\377\\000' ;;\nunwrap) LC_ALL=C tr '\\001-\\377\\000' '\\000-\\377' ;;\n*) exit 64 ;;\nesac\n",
        );
    }

    fn run_fds(
        vault: &Path,
        wrap: &Path,
        args: &[&str],
        input_lines: &str,
        stdin_bytes: Option<&[u8]>,
    ) -> Output {
        let scratch = temp_dir("fd");
        let in_path = scratch.join("in.txt");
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
        let out = Command::new("sh")
            .arg("-c")
            .arg(&script)
            .arg("sh")
            .arg(bin_path())
            .args(args)
            .env("PIN_VAULT_HOME", vault)
            .env("PIN_VAULT_WRAP", wrap)
            .env("PIN_VAULT_TEST_KDF", "fast")
            .env("PIN_VAULT_TEST_ITER", "1000")
            .env_remove("PIN_VAULT_KEY_FD")
            .env_remove("PIN_VAULT_TEST_FAULT")
            .output()
            .unwrap();
        let _ = fs::remove_dir_all(scratch);
        out
    }

    #[test]
    fn aad_rename_and_corrupt_meta_and_stale_bak_probes() {
        let root = temp_dir("aad");
        let vault = root.join("vault");
        let wrap = root.join("wrap.sh");
        let recv = root.join("recv.sh");
        let got = root.join("got.bin");
        write_mock_wrap(&wrap);
        write_exec(&recv, &format!("#!/bin/sh\ncat > \"{}\"\n", got.display()));

        let pin = "probe-pin-42";
        let recv_str = recv.to_string_lossy().into_owned();
        let add = run_fds(
            &vault,
            &wrap,
            &["add", "orig", "--stdin", "--receiver", &recv_str, "--note", ""],
            &format!("{pin}\n{pin}\n"),
            Some(b"secret\x00value\n"),
        );
        assert_eq!(add.status.code(), Some(0));

        // Copying .bin under a different entry name must fail AAD check.
        fs::copy(vault.join("orig.bin"), vault.join("renamed.bin")).unwrap();
        fs::copy(vault.join("orig.meta"), vault.join("renamed.meta")).unwrap();
        let renamed_unlock = run_fds(&vault, &wrap, &["unlock", "renamed"], &format!("{pin}\n"), None);
        assert_eq!(renamed_unlock.status.code(), Some(77));
        assert!(!got.exists());

        // Appending trailing garbage outside ciphertext fails AEAD check.
        let mut ext = fs::read(vault.join("orig.bin")).unwrap();
        ext.push(0x42);
        fs::write(vault.join("trailing.bin"), ext).unwrap();
        let trail_unlock = run_fds(&vault, &wrap, &["unlock", "trailing"], &format!("{pin}\n"), None);
        assert_eq!(trail_unlock.status.code(), Some(77));
        assert!(!got.exists());
        fs::remove_file(vault.join("renamed.bin")).unwrap();
        fs::remove_file(vault.join("renamed.meta")).unwrap();
        fs::remove_file(vault.join("trailing.bin")).unwrap();

        // Corrupt JSON in .meta must not prevent unlock via AEAD receiver.
        fs::write(vault.join("orig.meta"), b"{{{corrupt").unwrap();
        let corrupt_unlock = run_fds(&vault, &wrap, &["unlock", "orig"], &format!("{pin}\n"), None);
        assert_eq!(corrupt_unlock.status.code(), Some(0));
        assert_eq!(fs::read(&got).unwrap(), b"secret\x00value\n");

        // Stale .*.bak file aborts repin and migrate with exit 1.
        fs::write(vault.join(".orig.999.bin.bak"), b"stale").unwrap();
        let rep = run_fds(
            &vault,
            &wrap,
            &["repin"],
            &format!("{pin}\nnew-pin-99\nnew-pin-99\n"),
            None,
        );
        assert_eq!(rep.status.code(), Some(1));
        let mig = run_fds(&vault, &wrap, &["migrate"], &format!("{pin}\n"), None);
        assert_eq!(mig.status.code(), Some(1));
        assert_eq!(
            run_cli(&vault, &["list", "--detailed", "--json"]).status.code(),
            Some(0)
        );

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn binary_64k_and_nul_secret_delivery_with_metacharacters() {
        let root = temp_dir("bin64k");
        let vault = root.join("vault");
        let wrap = root.join("wrap.sh");
        let recv = root.join("my recv.sh");
        let sentinel = root.join("pwned");
        let got_bin = root.join("got.bin");
        let got_arg = root.join("got.arg");
        write_mock_wrap(&wrap);
        write_exec(
            &recv,
            &format!(
                "#!/bin/sh\nprintf '%s' \"$1\" > \"{}\"\ncat > \"{}\"\n",
                got_arg.display(),
                got_bin.display()
            ),
        );

        let pin = "probe-pin-64k";
        let recv_str = recv.to_string_lossy().into_owned();
        let tricky_arg = format!("$(touch {}); echo $HOME `id`", sentinel.display());
        let mut payload = Vec::with_capacity(65_536);
        for i in 0..65_536 {
            payload.push((i % 256) as u8);
        }

        let add = run_fds(
            &vault,
            &wrap,
            &[
                "add",
                "bigbin",
                "--stdin",
                "--receiver-arg",
                &recv_str,
                "--receiver-arg",
                &tricky_arg,
                "--note",
                "",
            ],
            &format!("{pin}\n{pin}\n"),
            Some(&payload),
        );
        assert_eq!(add.status.code(), Some(0));

        let unl = run_fds(&vault, &wrap, &["unlock", "bigbin"], &format!("{pin}\n"), None);
        assert_eq!(unl.status.code(), Some(0));
        assert!(!sentinel.exists());
        assert_eq!(fs::read_to_string(&got_arg).unwrap(), tricky_arg);
        assert_eq!(fs::read(&got_bin).unwrap(), payload);

        // Also verify legacy v3 empty-note and non-ASCII note roundtrip via migrate.
        let pin_buf = pin_vault_core::PinBuffer::from_string(pin.to_string());
        let leg = pin_vault_core::legacy::encode_legacy_v3(
            &pin_buf,
            &recv_str,
            b"\x00bin\nline2\n",
            "note utf8",
            1000,
        )
        .unwrap();
        let wrapped_leg = {
            let mut c = Command::new(&wrap)
                .arg("wrap")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            c.stdin.take().unwrap().write_all(&leg).unwrap();
            c.wait_with_output().unwrap().stdout
        };
        fs::write(vault.join("leg3.bin"), wrapped_leg).unwrap();
        let mig = run_fds(&vault, &wrap, &["migrate", "leg3"], &format!("{pin}\n"), None);
        assert_eq!(mig.status.code(), Some(0));
        let got_leg = run_fds(&vault, &wrap, &["get", "leg3"], &format!("{pin}\n"), None);
        assert_eq!(got_leg.status.code(), Some(0));
        assert_eq!(got_leg.stdout, b"\x00bin\nline2\n");
        assert_eq!(got_leg.stderr, b"note utf8\n");

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn migrate_duplicate_positional_names_deduplicates_cleanly() {
        let root = temp_dir("migdup");
        let vault = root.join("vault");
        let wrap = root.join("wrap.sh");
        let recv = root.join("recv.sh");
        let got_bin = root.join("got.bin");
        write_mock_wrap(&wrap);
        write_exec(
            &recv,
            &format!("#!/bin/sh\ncat > \"{}\"\n", got_bin.display()),
        );
        fs::create_dir_all(&vault).unwrap();

        let pin = "dup-mig-pin";
        let recv_str = recv.to_string_lossy().into_owned();
        let secret_bytes = b"\x00legacy-dup\nline2\n";
        let note_text = "dup note utf8";

        let pin_buf = pin_vault_core::PinBuffer::from_string(pin.to_string());
        let leg = pin_vault_core::legacy::encode_legacy_v3(
            &pin_buf,
            &recv_str,
            secret_bytes,
            note_text,
            1000,
        )
        .unwrap();
        let wrapped_leg = {
            let mut c = Command::new(&wrap)
                .arg("wrap")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            c.stdin.take().unwrap().write_all(&leg).unwrap();
            c.wait_with_output().unwrap().stdout
        };
        fs::write(vault.join("leg-mig.bin"), wrapped_leg).unwrap();
        fs::write(
            vault.join("leg-mig.meta"),
            b"receiver_present=1\nformat=pin-vault3\n",
        )
        .unwrap();

        let mig = run_fds(
            &vault,
            &wrap,
            &["migrate", "leg-mig", "leg-mig"],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(
            mig.status.code(),
            Some(0),
            "stderr={}",
            String::from_utf8_lossy(&mig.stderr)
        );
        assert!(String::from_utf8_lossy(&mig.stdout).contains("migrated 1 entry/entries"));

        let st = run_cli(&vault, &["list", "--detailed", "--json"]);
        assert_eq!(st.status.code(), Some(0));
        let st_json: serde_json::Value = serde_json::from_slice(&st.stdout).unwrap();
        assert_eq!(st_json["entries"][0]["format"], "pin-vault4");

        let got_get = run_fds(&vault, &wrap, &["get", "leg-mig"], &format!("{pin}\n"), None);
        assert_eq!(got_get.status.code(), Some(0));
        assert_eq!(got_get.stdout, secret_bytes);
        assert_eq!(got_get.stderr, format!("{note_text}\n").as_bytes());

        let unl = run_fds(
            &vault,
            &wrap,
            &["unlock", "leg-mig"],
            &format!("{pin}\n"),
            None,
        );
        assert_eq!(unl.status.code(), Some(0));
        assert_eq!(fs::read(&got_bin).unwrap(), secret_bytes);

        let _ = fs::remove_dir_all(root);
    }
}
