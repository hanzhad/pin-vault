use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use pin_vault_core::delivery::{
    configure_no_window, deliver_secret_with_options, deliver_to_receivers_with_options,
    format_delivery_label, DeliveryEvent, DeliveryOptions, OutputStream, DEFAULT_MAX_OUTPUT_BYTES,
    WINDOWS_CREATE_NO_WINDOW,
};
use pin_vault_core::{CoreError, ExitCode, ReceiverSpec, SecretBytes};

fn unique_temp_dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("pv-{tag}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(unix)]
fn write_receiver_script(dir: &Path, name: &str, body: &str) -> Vec<String> {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(format!("{name}.sh"));
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    let mut perms = fs::metadata(&path).unwrap().permissions();
    perms.set_mode(0o700);
    fs::set_permissions(&path, perms).unwrap();
    vec!["/bin/sh".to_string(), path.to_string_lossy().into_owned()]
}

#[cfg(windows)]
fn write_receiver_script(dir: &Path, name: &str, body: &str) -> Vec<String> {
    let path = dir.join(format!("{name}.cmd"));
    let crlf_body = body.replace('\n', "\r\n");
    fs::write(&path, format!("@echo off\r\n{crlf_body}\r\n")).unwrap();
    vec![
        "cmd.exe".to_string(),
        "/C".to_string(),
        path.to_string_lossy().into_owned(),
    ]
}

fn collect_stream(events: &[DeliveryEvent], target: &str, stream: OutputStream) -> String {
    let mut bytes = Vec::new();
    for event in events {
        if let DeliveryEvent::Output(chunk) = event {
            if chunk.target == target && chunk.stream == stream {
                bytes.extend_from_slice(&chunk.data);
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

#[test]
fn delivery_options_cli_and_gui_defaults() {
    let cli = DeliveryOptions::cli();
    assert_eq!(cli, DeliveryOptions::default());
    assert!(!cli.no_window);
    assert!(!cli.capture_output);
    assert_eq!(cli.max_output_bytes, DEFAULT_MAX_OUTPUT_BYTES);

    let gui = DeliveryOptions::gui();
    assert!(gui.no_window);
    assert!(gui.capture_output);
    assert_eq!(gui.max_output_bytes, DEFAULT_MAX_OUTPUT_BYTES);

    assert_eq!(WINDOWS_CREATE_NO_WINDOW, 0x0800_0000);
    assert_eq!(
        format_delivery_label("github-pat", "ci-runners"),
        "github-pat \u{00b7} ci-runners"
    );
    assert_eq!(format_delivery_label("github-pat", ""), "github-pat");
}

#[test]
fn configure_no_window_accepts_command() {
    let mut cmd = Command::new("pin-vault-nonexistent-probe");
    configure_no_window(&mut cmd);
    assert_eq!(cmd.get_program(), "pin-vault-nonexistent-probe");
}

#[test]
fn empty_argv_returns_ok_without_events() {
    let secret = SecretBytes::new(b"secret-val".to_vec()).unwrap();
    let mut events = Vec::new();
    deliver_secret_with_options(
        "empty",
        "primary",
        &[],
        &secret,
        DeliveryOptions::gui(),
        &mut |ev| events.push(ev),
    )
    .unwrap();
    assert!(events.is_empty());
}

#[test]
fn gui_delivery_streams_stdout_and_stderr_and_delivers_secret() {
    let dir = unique_temp_dir("stream-single");
    let captured_secret = dir.join("secret.txt");

    #[cfg(unix)]
    let argv = write_receiver_script(
        &dir,
        "echo_both",
        &format!(
            "cat > \"{}\"\nprintf 'out-line-1\\n'\nprintf 'err-line-1\\n' >&2",
            captured_secret.display()
        ),
    );

    #[cfg(windows)]
    let argv = write_receiver_script(
        &dir,
        "echo_both",
        &format!(
            "findstr \"^\" > \"{}\"\necho out-line-1\necho err-line-1 1>&2",
            captured_secret.display()
        ),
    );

    let secret = SecretBytes::new(b"top-secret-token".to_vec()).unwrap();
    let mut events = Vec::new();
    deliver_secret_with_options(
        "github-pat",
        "ci-runners",
        &argv,
        &secret,
        DeliveryOptions::gui(),
        &mut |ev| events.push(ev),
    )
    .unwrap();

    assert!(matches!(
        events.first(),
        Some(DeliveryEvent::Started { entry, target, .. })
            if entry == "github-pat" && target == "ci-runners"
    ));
    assert!(matches!(
        events.last(),
        Some(DeliveryEvent::Finished { entry, target, result: Ok(()) })
            if entry == "github-pat" && target == "ci-runners"
    ));

    for ev in &events {
        assert_eq!(ev.entry(), "github-pat");
        assert_eq!(ev.target(), "ci-runners");
        assert_eq!(ev.label(), "github-pat \u{00b7} ci-runners");
    }

    let stdout_text = collect_stream(&events, "ci-runners", OutputStream::Stdout);
    let stderr_text = collect_stream(&events, "ci-runners", OutputStream::Stderr);
    assert!(
        stdout_text.contains("out-line-1"),
        "expected stdout marker, got: {stdout_text:?}"
    );
    assert!(
        stderr_text.contains("err-line-1"),
        "expected stderr marker, got: {stderr_text:?}"
    );

    let disk_secret = fs::read_to_string(&captured_secret).unwrap();
    assert_eq!(disk_secret.trim_end(), "top-secret-token");

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn gui_multi_receiver_continues_on_failure_and_attributes_events() {
    let dir = unique_temp_dir("stream-multi");
    let out1 = dir.join("out1.txt");
    let out3 = dir.join("out3.txt");

    #[cfg(unix)]
    let (argv1, argv2, argv3) = (
        write_receiver_script(
            &dir,
            "r1",
            &format!("cat > \"{}\"\nprintf 'r1-ok\\n'", out1.display()),
        ),
        write_receiver_script(&dir, "r2", "cat > /dev/null\nprintf 'r2-boom\\n' >&2\nexit 17"),
        write_receiver_script(
            &dir,
            "r3",
            &format!("cat > \"{}\"\nprintf 'r3-ok\\n'", out3.display()),
        ),
    );

    #[cfg(windows)]
    let (argv1, argv2, argv3) = (
        write_receiver_script(
            &dir,
            "r1",
            &format!("findstr \"^\" > \"{}\"\necho r1-ok", out1.display()),
        ),
        write_receiver_script(&dir, "r2", "findstr \"^\" > nul\necho r2-boom 1>&2\nexit /b 17"),
        write_receiver_script(
            &dir,
            "r3",
            &format!("findstr \"^\" > \"{}\"\necho r3-ok", out3.display()),
        ),
    );

    let specs = vec![
        ReceiverSpec::new("ci-runners".into(), argv1, vec![]).unwrap(),
        ReceiverSpec::new("pr-auto-review".into(), argv2, vec![]).unwrap(),
        ReceiverSpec::new("gh-cli".into(), argv3, vec![]).unwrap(),
    ];
    let secret = SecretBytes::new(b"multi-secret-value".to_vec()).unwrap();
    let mut events = Vec::new();
    let results = deliver_to_receivers_with_options(
        "pat",
        &specs,
        &secret,
        DeliveryOptions::gui(),
        &mut |ev| events.push(ev),
    );

    assert_eq!(results.len(), 3);
    assert_eq!(results[0].target, "ci-runners");
    assert!(results[0].result.is_ok());
    assert_eq!(results[1].target, "pr-auto-review");
    assert!(matches!(
        &results[1].result,
        Err(CoreError::ReceiverFailed { entry, code: Some(17) }) if entry == "pat (pr-auto-review)"
    ));
    assert_eq!(results[2].target, "gh-cli");
    assert!(results[2].result.is_ok());

    assert!(collect_stream(&events, "ci-runners", OutputStream::Stdout).contains("r1-ok"));
    assert!(collect_stream(&events, "pr-auto-review", OutputStream::Stderr).contains("r2-boom"));
    assert!(collect_stream(&events, "gh-cli", OutputStream::Stdout).contains("r3-ok"));

    let finished_labels: Vec<(String, bool)> = events
        .iter()
        .filter_map(|ev| match ev {
            DeliveryEvent::Finished { result, .. } => Some((ev.label(), result.is_ok())),
            _ => None,
        })
        .collect();
    assert_eq!(
        finished_labels,
        vec![
            ("pat \u{00b7} ci-runners".to_string(), true),
            ("pat \u{00b7} pr-auto-review".to_string(), false),
            ("pat \u{00b7} gh-cli".to_string(), true),
        ]
    );

    assert_eq!(fs::read_to_string(&out1).unwrap().trim_end(), "multi-secret-value");
    assert_eq!(fs::read_to_string(&out3).unwrap().trim_end(), "multi-secret-value");

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn gui_delivery_truncates_large_output_without_deadlock() {
    let dir = unique_temp_dir("stream-limit");

    #[cfg(unix)]
    let argv = write_receiver_script(
        &dir,
        "noisy",
        "cat > /dev/null\ni=0\nwhile [ $i -lt 200 ]; do\n  printf '0123456789abcdef0123456789abcdef\\n'\n  printf 'ERR0123456789abcdef0123456789abc\\n' >&2\n  i=$((i + 1))\ndone",
    );

    #[cfg(windows)]
    let argv = write_receiver_script(
        &dir,
        "noisy",
        "findstr \"^\" > nul\nfor /L %%i in (1,1,120) do (\n  echo 0123456789abcdef0123456789abcdef\n  echo ERR0123456789abcdef0123456789abc 1>&2\n)",
    );

    let secret = SecretBytes::new(b"bounded-secret".to_vec()).unwrap();
    let mut options = DeliveryOptions::gui();
    options.max_output_bytes = 64;

    let mut events = Vec::new();
    deliver_secret_with_options("noisy", "worker", &argv, &secret, options, &mut |ev| {
        events.push(ev)
    })
    .unwrap();

    let total_captured: usize = events
        .iter()
        .filter_map(|ev| match ev {
            DeliveryEvent::Output(chunk) => Some(chunk.data.len()),
            _ => None,
        })
        .sum();
    assert!(
        total_captured <= 64,
        "captured {total_captured} bytes, expected <= 64"
    );
    assert!(total_captured > 0);

    let truncated_count = events
        .iter()
        .filter(|ev| matches!(ev, DeliveryEvent::OutputTruncated { .. }))
        .count();
    assert_eq!(truncated_count, 1);

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn gui_delivery_reports_spawn_failure_in_events() {
    let secret = SecretBytes::new(b"secret".to_vec()).unwrap();
    let argv = vec!["/nonexistent/pin-vault-missing-receiver-bin".to_string()];
    let mut events = Vec::new();

    let err = deliver_secret_with_options(
        "broken",
        "missing",
        &argv,
        &secret,
        DeliveryOptions::gui(),
        &mut |ev| events.push(ev),
    )
    .unwrap_err();

    assert_eq!(err.exit_code(), ExitCode::ExecutionOrIo);
    assert!(matches!(
        err,
        CoreError::ReceiverFailed { ref entry, code: None } if entry == "broken (missing)"
    ));
    assert_eq!(events.len(), 2);
    assert!(matches!(&events[0], DeliveryEvent::Started { entry, target, .. } if entry == "broken" && target == "missing"));
    assert!(matches!(&events[1], DeliveryEvent::Finished { result: Err(_), .. }));
}

#[test]
fn cli_delivery_options_preserve_inherited_stdio_without_output_events() {
    let dir = unique_temp_dir("cli-mode");
    let out_file = dir.join("cli.txt");

    #[cfg(unix)]
    let argv = write_receiver_script(
        &dir,
        "cli_ok",
        &format!("cat > \"{}\"", out_file.display()),
    );

    #[cfg(windows)]
    let argv = write_receiver_script(
        &dir,
        "cli_ok",
        &format!("findstr \"^\" > \"{}\"", out_file.display()),
    );

    let secret = SecretBytes::new(b"cli-secret".to_vec()).unwrap();
    let mut events = Vec::new();
    deliver_secret_with_options(
        "cli-entry",
        "",
        &argv,
        &secret,
        DeliveryOptions::cli(),
        &mut |ev| events.push(ev),
    )
    .unwrap();

    assert_eq!(events.len(), 2);
    assert!(matches!(&events[0], DeliveryEvent::Started { .. }));
    assert!(matches!(&events[1], DeliveryEvent::Finished { result: Ok(()), .. }));
    assert_eq!(fs::read_to_string(&out_file).unwrap().trim_end(), "cli-secret");

    let _ = fs::remove_dir_all(dir);
}
