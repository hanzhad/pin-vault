use std::fs;
use std::path::PathBuf;

use pin_vault_core::terminal::{ConsoleVtGuard, FdByte, TerminalEchoGuard, TerminalRawGuard};
#[cfg(unix)]
use pin_vault_core::terminal::{read_fd_byte_blocking, read_fd_byte_with_timeout};
#[cfg(windows)]
use pin_vault_core::terminal::read_console_byte_with_timeout;
use pin_vault_core::{PinBuffer, SecretBytes};

#[test]
fn terminal_module_exports_tty_guard_apis_and_reader_functions() {
    let _ = std::any::type_name::<ConsoleVtGuard>();
    let _ = std::any::type_name::<TerminalEchoGuard>();
    let _ = std::any::type_name::<TerminalRawGuard>();
    let _ = std::any::type_name::<FdByte>();
    assert_eq!(FdByte::Byte(b'x'), FdByte::Byte(b'x'));
    assert_eq!(FdByte::Timeout, FdByte::Timeout);
    assert_eq!(FdByte::Eof, FdByte::Eof);

    #[cfg(unix)]
    {
        let _: fn(std::os::unix::io::RawFd, i32) -> Result<FdByte, pin_vault_core::CoreError> =
            read_fd_byte_with_timeout;
        let _: fn(std::os::unix::io::RawFd) -> Result<Option<u8>, pin_vault_core::CoreError> =
            read_fd_byte_blocking;
    }

    #[cfg(windows)]
    {
        let _: fn(
            std::os::windows::io::BorrowedHandle<'_>,
            u32,
        ) -> Result<FdByte, pin_vault_core::CoreError> = read_console_byte_with_timeout;
    }
}

#[test]
fn memory_rs_no_longer_contains_raw_tty_ffi_guard_implementations() {
    let core_src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    assert!(
        core_src.join("terminal.rs").is_file(),
        "crates/pin-vault-core/src/terminal.rs must exist"
    );

    let memory_rs = fs::read_to_string(core_src.join("memory.rs")).unwrap();
    let forbidden_tokens = [
        "pub struct TerminalEchoGuard",
        "pub struct TerminalRawGuard",
        "pub struct ConsoleVtGuard",
        "termios",
        "tcgetattr",
        "tcsetattr",
        "GetConsoleMode",
        "SetConsoleMode",
        "isatty",
    ];
    for token in forbidden_tokens {
        assert!(
            !memory_rs.contains(token),
            "memory.rs must not contain TTY FFI token `{token}` after extraction to terminal.rs"
        );
    }

    let terminal_rs = fs::read_to_string(core_src.join("terminal.rs")).unwrap();
    for expected in [
        "pub struct TerminalEchoGuard",
        "pub struct TerminalRawGuard",
        "pub struct ConsoleVtGuard",
    ] {
        assert!(
            terminal_rs.contains(expected),
            "terminal.rs must define `{expected}`"
        );
    }
}

#[test]
fn memory_pin_buffer_and_secret_bytes_remain_accessible_and_functional() {
    let pin = PinBuffer::new(b"123456".to_vec());
    assert_eq!(pin.as_bytes(), b"123456");
    assert_eq!(pin.len(), 6);
    assert!(!pin.is_empty());
    assert_eq!(format!("{pin:?}"), "[REDACTED]");

    let secret = SecretBytes::new(b"s3cr3t".to_vec()).unwrap();
    assert_eq!(secret.as_bytes(), b"s3cr3t");
    assert_eq!(format!("{secret:?}"), "[REDACTED]");
}
