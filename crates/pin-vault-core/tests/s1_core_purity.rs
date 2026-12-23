use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use pin_vault_core::crypto::{
    decrypt_v4, parse_inner_payload, AEAD_ID_XCHACHA20_POLY1305, ENVELOPE_MAGIC,
    ENVELOPE_VERSION_V4, HEADER_LEN, KDF_ID_ARGON2ID, MAX_ENVELOPE_LEN, PAYLOAD_VERSION_1,
};
use pin_vault_core::memory::MAX_SECRET_BYTES;
use pin_vault_core::process::{
    configure_no_window, format_receiver_argv, resolve_executable, tokenize_receiver,
    WINDOWS_CREATE_NO_WINDOW,
};
use pin_vault_core::terminal::{ConsoleVtGuard, FdByte, TerminalEchoGuard, TerminalRawGuard};
use pin_vault_core::{decrypt_entry, CoreError, CoreErrorKind, ExitCode, OuterLayer, PinBuffer};
use zeroize::Zeroizing;

const MAX_OUTER_BLOB_BYTES: u64 = 4 * 1024 * 1024;

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "pv-s1-test-{prefix}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct TrackingOuterLayer {
    unwrap_called: AtomicBool,
}

impl TrackingOuterLayer {
    fn new() -> Self {
        Self {
            unwrap_called: AtomicBool::new(false),
        }
    }
}

impl OuterLayer for TrackingOuterLayer {
    fn wrap(&self, data: &[u8]) -> Result<Vec<u8>, CoreError> {
        Ok(data.to_vec())
    }

    fn unwrap(&self, data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
        self.unwrap_called.store(true, Ordering::SeqCst);
        Ok(Zeroizing::new(data.to_vec()))
    }

    fn layer_name(&self) -> &'static str {
        "tracking-test-outer"
    }
}

fn encode_v1_payload(argv: &[&str], secret: &[u8], note: &str) -> Vec<u8> {
    let mut out = Vec::new();
    out.push(PAYLOAD_VERSION_1);
    out.extend_from_slice(&(argv.len() as u16).to_le_bytes());
    for arg in argv {
        out.extend_from_slice(&(arg.len() as u32).to_le_bytes());
        out.extend_from_slice(arg.as_bytes());
    }
    out.extend_from_slice(&(secret.len() as u32).to_le_bytes());
    out.extend_from_slice(secret);
    out.extend_from_slice(&(note.len() as u32).to_le_bytes());
    out.extend_from_slice(note.as_bytes());
    out
}

fn build_oversized_v4_envelope(total_len: usize) -> Vec<u8> {
    assert!(total_len >= HEADER_LEN);
    let mut buf = vec![0u8; total_len];
    buf[0..4].copy_from_slice(ENVELOPE_MAGIC);
    buf[4] = ENVELOPE_VERSION_V4;
    buf[5] = KDF_ID_ARGON2ID;
    // Set valid upper-bound Argon2id parameters so KDF execution would be expensive if reached.
    buf[6..10].copy_from_slice(&1_048_576u32.to_le_bytes());
    buf[10..14].copy_from_slice(&64u32.to_le_bytes());
    buf[14..18].copy_from_slice(&1u32.to_le_bytes());
    buf[34] = AEAD_ID_XCHACHA20_POLY1305;
    buf
}

#[test]
fn process_module_exposes_helpers_and_decouples_paths_and_outer() {
    assert_eq!(WINDOWS_CREATE_NO_WINDOW, 0x0800_0000);

    let mut cmd = Command::new("echo");
    configure_no_window(&mut cmd);

    let argv = tokenize_receiver("env FOO=bar").unwrap();
    assert_eq!(argv, vec!["env", "FOO=bar"]);
    let formatted = format_receiver_argv(&argv);
    assert!(formatted.contains("env"));
    assert!(formatted.contains("FOO=bar"));

    let empty_err = resolve_executable("").unwrap_err();
    assert_eq!(empty_err.exit_code(), ExitCode::Usage);

    let core_src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    assert!(core_src.join("process.rs").is_file());

    let paths_rs = fs::read_to_string(core_src.join("paths.rs")).unwrap();
    assert!(
        !paths_rs.contains("delivery::"),
        "paths.rs must not depend on delivery.rs"
    );

    let outer_rs = fs::read_to_string(core_src.join("outer.rs")).unwrap();
    assert!(
        !outer_rs.contains("delivery::"),
        "outer.rs must not depend on delivery.rs"
    );
}

#[test]
fn terminal_module_isolates_tty_guards_from_memory() {
    let _ = std::any::type_name::<ConsoleVtGuard>();
    let _ = std::any::type_name::<TerminalEchoGuard>();
    let _ = std::any::type_name::<TerminalRawGuard>();
    let _ = std::any::type_name::<FdByte>();
    assert_eq!(FdByte::Byte(b'a'), FdByte::Byte(b'a'));

    let core_src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    assert!(core_src.join("terminal.rs").is_file());

    let memory_rs = fs::read_to_string(core_src.join("memory.rs")).unwrap();
    assert!(
        !memory_rs.contains("pub struct TerminalRawGuard"),
        "TerminalRawGuard must live in terminal.rs, not memory.rs"
    );
    assert!(
        !memory_rs.contains("pub struct TerminalEchoGuard"),
        "TerminalEchoGuard must live in terminal.rs, not memory.rs"
    );
    assert!(
        !memory_rs.contains("pub struct ConsoleVtGuard"),
        "ConsoleVtGuard must live in terminal.rs, not memory.rs"
    );
}

#[test]
fn parse_inner_payload_returns_auth_failed_on_malformed_decrypted_fields() {
    let zero_secret = encode_v1_payload(&[], &[], "ok");
    let err_zero = parse_inner_payload(&zero_secret).unwrap_err();
    assert!(
        matches!(err_zero, CoreError::AuthFailed(_)),
        "expected AuthFailed for zero secret_len, got {err_zero:?}"
    );
    assert_eq!(err_zero.exit_code(), ExitCode::AuthFailed);
    assert_eq!(err_zero.exit_code().as_i32(), 77);

    let oversized_secret = vec![b'x'; MAX_SECRET_BYTES + 1];
    let bad_len_payload = encode_v1_payload(&[], &oversized_secret, "ok");
    let err_len = parse_inner_payload(&bad_len_payload).unwrap_err();
    assert!(
        matches!(err_len, CoreError::AuthFailed(_)),
        "expected AuthFailed for oversized secret_len, got {err_len:?}"
    );
    assert_eq!(err_len.exit_code(), ExitCode::AuthFailed);

    let newline_note = encode_v1_payload(&[], b"secret", "line1\nline2");
    let err_note = parse_inner_payload(&newline_note).unwrap_err();
    assert!(
        matches!(err_note, CoreError::AuthFailed(_)),
        "expected AuthFailed for newline in note, got {err_note:?}"
    );
    assert_eq!(err_note.exit_code(), ExitCode::AuthFailed);
}

#[test]
fn pre_kdf_envelope_limit_is_1_mib_and_rejects_oversized_envelope() {
    assert_eq!(MAX_ENVELOPE_LEN, 1_048_576);

    let oversized = build_oversized_v4_envelope(MAX_ENVELOPE_LEN + 1);
    let pin = PinBuffer::from_bytes(b"123456").unwrap();
    let err = decrypt_v4(&oversized, "oversized-entry", &pin).unwrap_err();
    assert!(
        matches!(err, CoreError::AuthFailed(_)),
        "expected AuthFailed for oversized envelope, got {err:?}"
    );
    assert_eq!(err.exit_code(), ExitCode::AuthFailed);
}

#[test]
fn decrypt_entry_rejects_oversized_bin_before_reading_full_file() {
    let dir = TempDirGuard::new("outer-cap");
    let bin_path = dir.0.join("big-entry.bin");
    let file = fs::File::create(&bin_path).unwrap();
    file.set_len(MAX_OUTER_BLOB_BYTES + 1).unwrap();
    drop(file);

    let outer = TrackingOuterLayer::new();
    let pin = PinBuffer::from_bytes(b"123456").unwrap();
    let err = decrypt_entry(&dir.0, "big-entry", &pin, &outer).unwrap_err();
    assert!(
        !outer.unwrap_called.load(Ordering::SeqCst),
        "decrypt_entry must reject oversized .bin before invoking OuterLayer::unwrap"
    );
    assert_eq!(err.exit_code(), ExitCode::AuthFailed);
}

#[test]
fn core_error_kind_maps_variants_without_substring_matching() {
    let cases = vec![
        (
            CoreError::InvalidInput("auth failed not found outer layer".into()),
            CoreErrorKind::InvalidInput,
            ExitCode::Usage,
        ),
        (
            CoreError::NotFound("auth failed invalid input".into()),
            CoreErrorKind::NotFound,
            ExitCode::NotFound,
        ),
        (
            CoreError::OuterLayer("not found invalid input".into()),
            CoreErrorKind::OuterLayer,
            ExitCode::OuterLayer,
        ),
        (
            CoreError::AuthFailed("not found outer layer".into()),
            CoreErrorKind::AuthFailed,
            ExitCode::AuthFailed,
        ),
        (
            CoreError::Io("auth failed not found".into()),
            CoreErrorKind::Io,
            ExitCode::ExecutionOrIo,
        ),
        (
            CoreError::ReceiverFailed {
                entry: "auth-failed-entry".into(),
                code: Some(2),
            },
            CoreErrorKind::ReceiverFailed,
            ExitCode::ExecutionOrIo,
        ),
        (
            CoreError::ReferentialIntegrity {
                secret_key: "api-key".into(),
                affected_receivers: vec!["host-eu".into(), "host-us".into()],
            },
            CoreErrorKind::ReferentialIntegrity,
            ExitCode::Usage,
        ),
        (
            CoreError::ReceiverTimedOut {
                entry: "ci-runners".into(),
                timeout_secs: 60,
            },
            CoreErrorKind::ReceiverTimedOut,
            ExitCode::ExecutionOrIo,
        ),
    ];

    for (err, expected_kind, expected_exit) in cases {
        assert_eq!(err.kind(), expected_kind, "wrong kind for {err:?}");
        assert_eq!(err.exit_code(), expected_exit, "wrong exit code for {err:?}");
    }
}

#[test]
fn referential_integrity_and_receiver_timed_out_variants_have_expected_codes_and_display() {
    let ref_err = CoreError::ReferentialIntegrity {
        secret_key: "token".into(),
        affected_receivers: vec!["prod-eu".into()],
    };
    assert_eq!(ref_err.exit_code(), ExitCode::Usage);
    assert_eq!(ref_err.exit_code().as_i32(), 64);
    assert_eq!(ref_err.kind(), CoreErrorKind::ReferentialIntegrity);
    let ref_msg = ref_err.to_string();
    assert!(ref_msg.contains("token"));
    assert!(ref_msg.contains("prod-eu"));

    let timeout_err = CoreError::ReceiverTimedOut {
        entry: "ci-runners".into(),
        timeout_secs: 60,
    };
    assert_eq!(timeout_err.exit_code(), ExitCode::ExecutionOrIo);
    assert_eq!(timeout_err.exit_code().as_i32(), 1);
    assert_eq!(timeout_err.kind(), CoreErrorKind::ReceiverTimedOut);
    let timeout_msg = timeout_err.to_string();
    assert!(timeout_msg.contains("ci-runners"));
    assert!(timeout_msg.contains("60"));
}
