use std::collections::BTreeSet;
use std::fmt;
use std::io::Read;

use base64::engine::general_purpose::STANDARD as B64_STANDARD;
use base64::Engine;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::error::CoreError;
use crate::meta::{normalize_tags, validate_tag, EntryFormat};
#[cfg(windows)]
pub use crate::terminal::read_console_byte_with_timeout;
#[cfg(unix)]
pub use crate::terminal::{read_fd_byte_blocking, read_fd_byte_with_timeout};
pub use crate::terminal::{ConsoleVtGuard, FdByte, TerminalEchoGuard, TerminalRawGuard};

/// Maximum secret payload size in bytes (64 KiB).
pub const MAX_SECRET_BYTES: usize = 65_536;

/// Maximum PIN byte length accepted by bounded readers.
pub const MAX_PIN_BYTES: usize = 4_096;

/// Maximum number of receivers allowed per entry.
pub const MAX_RECEIVERS: usize = 256;

/// Maximum byte length of a receiver target label.
pub const MAX_RECEIVER_TARGET_BYTES: usize = 128;

/// Zeroizing buffer for a user PIN.
#[derive(Clone)]
pub struct PinBuffer {
    inner: Zeroizing<Vec<u8>>,
}

impl PinBuffer {
    /// Wrap raw PIN bytes inside a zeroizing buffer.
    pub fn new(bytes: Vec<u8>) -> Self {
        Self {
            inner: Zeroizing::new(bytes),
        }
    }

    /// Convert a `String` into a zeroizing PIN buffer without keeping a copy.
    pub fn from_string(s: String) -> Self {
        Self {
            inner: Zeroizing::new(s.into_bytes()),
        }
    }

    /// Copy raw PIN bytes into a zeroizing buffer, validating `1..=MAX_PIN_BYTES`.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, CoreError> {
        if bytes.is_empty() || bytes.len() > MAX_PIN_BYTES {
            return Err(CoreError::InvalidInput(format!(
                "PIN length must be 1..={MAX_PIN_BYTES} bytes"
            )));
        }
        Ok(Self::new(bytes.to_vec()))
    }

    /// Allocate a zeroizing PIN buffer with pre-reserved capacity.
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            inner: Zeroizing::new(Vec::with_capacity(capacity)),
        }
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.inner
    }

    pub fn as_str(&self) -> Result<&str, CoreError> {
        std::str::from_utf8(&self.inner)
            .map_err(|_| CoreError::InvalidInput("PIN must be valid UTF-8".into()))
    }

    pub fn len(&self) -> usize {
        self.inner.len()
    }

    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }

    pub fn char_count(&self) -> Result<usize, CoreError> {
        Ok(self.as_str()?.chars().count())
    }
}

impl PartialEq for PinBuffer {
    fn eq(&self, other: &Self) -> bool {
        constant_time_eq(&self.inner, &other.inner)
    }
}

impl Eq for PinBuffer {}

impl fmt::Debug for PinBuffer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

/// Zeroizing 256-bit key derived from a PIN.
#[derive(Zeroize, ZeroizeOnDrop)]
pub struct DerivedKey([u8; 32]);

impl DerivedKey {
    pub fn zeroed() -> Self {
        Self([0u8; 32])
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub fn as_mut_bytes(&mut self) -> &mut [u8; 32] {
        &mut self.0
    }
}

impl fmt::Debug for DerivedKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

/// Zeroizing buffer holding a validated non-empty secret (`1..=65536` bytes).
#[derive(Clone)]
pub struct SecretBytes {
    inner: Zeroizing<Vec<u8>>,
}

impl SecretBytes {
    /// Validate secret length and wrap bytes in a zeroizing buffer.
    pub fn new(bytes: Vec<u8>) -> Result<Self, CoreError> {
        if bytes.is_empty() {
            return Err(CoreError::InvalidInput(
                "secret value must not be empty".into(),
            ));
        }
        if bytes.len() > MAX_SECRET_BYTES {
            return Err(CoreError::InvalidInput(format!(
                "secret value exceeds {MAX_SECRET_BYTES} bytes"
            )));
        }
        Ok(Self {
            inner: Zeroizing::new(bytes),
        })
    }

    /// Wrap an already zeroizing byte buffer after validating length bounds.
    pub fn from_zeroizing(bytes: Zeroizing<Vec<u8>>) -> Result<Self, CoreError> {
        if bytes.is_empty() {
            return Err(CoreError::InvalidInput(
                "secret value must not be empty".into(),
            ));
        }
        if bytes.len() > MAX_SECRET_BYTES {
            return Err(CoreError::InvalidInput(format!(
                "secret value exceeds {MAX_SECRET_BYTES} bytes"
            )));
        }
        Ok(Self { inner: bytes })
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.inner
    }

    pub fn len(&self) -> usize {
        self.inner.len()
    }

    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }
}

impl fmt::Debug for SecretBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

/// Authenticated receiver specification stored inside an encrypted entry.
#[derive(Clone, PartialEq, Eq)]
pub struct ReceiverSpec {
    pub target: String,
    pub argv: Vec<String>,
    pub tags: Vec<String>,
}

fn validate_receiver_fields(target: &str, argv: &[String]) -> Result<(), CoreError> {
    if argv.is_empty() || argv[0].is_empty() {
        return Err(CoreError::InvalidInput("receiver argv must contain a non-empty program".into()));
    }
    if target.contains('\n') || target.contains('\r') || target.len() > MAX_RECEIVER_TARGET_BYTES {
        return Err(CoreError::InvalidInput(format!(
            "receiver target must be a single line up to {MAX_RECEIVER_TARGET_BYTES} bytes"
        )));
    }
    Ok(())
}

impl ReceiverSpec {
    /// Validate and construct a receiver specification with normalized tags.
    pub fn new(target: String, argv: Vec<String>, tags: Vec<String>) -> Result<Self, CoreError> {
        validate_receiver_fields(&target, &argv)?;
        let tags = normalize_tags(tags)?;
        Ok(Self { target, argv, tags })
    }
}

impl Drop for ReceiverSpec {
    fn drop(&mut self) {
        self.target.zeroize();
        self.argv.iter_mut().for_each(Zeroize::zeroize);
        self.tags.iter_mut().for_each(Zeroize::zeroize);
    }
}

impl fmt::Debug for ReceiverSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

/// Validate a slice of receivers for count, per-item rules, and target uniqueness.
pub fn validate_receivers(receivers: &[ReceiverSpec]) -> Result<(), CoreError> {
    if receivers.len() > MAX_RECEIVERS {
        return Err(CoreError::InvalidInput(format!("receiver count exceeds {MAX_RECEIVERS}")));
    }
    let multi = receivers.len() > 1;
    let mut seen = BTreeSet::new();
    for recv in receivers {
        validate_receiver_fields(&recv.target, &recv.argv)?;
        for tag in &recv.tags {
            validate_tag(tag)?;
        }
        if multi && (recv.target.is_empty() || !seen.insert(recv.target.as_str())) {
            return Err(CoreError::InvalidInput(
                "multi-receiver entries require unique non-empty targets".into(),
            ));
        }
    }
    Ok(())
}

/// AEAD-verified entry payload held in memory.
pub struct DecryptedRecord {
    pub format: EntryFormat,
    pub receiver_argv: Vec<String>,
    pub receivers: Vec<ReceiverSpec>,
    pub secret: SecretBytes,
    pub note: Zeroizing<String>,
}

impl DecryptedRecord {
    pub fn new(
        format: EntryFormat,
        receiver_argv: Vec<String>,
        secret: SecretBytes,
        note: Zeroizing<String>,
    ) -> Self {
        let receivers = if receiver_argv.is_empty() {
            Vec::new()
        } else {
            vec![ReceiverSpec {
                target: String::new(),
                argv: receiver_argv.clone(),
                tags: Vec::new(),
            }]
        };
        Self {
            format,
            receiver_argv,
            receivers,
            secret,
            note,
        }
    }

    /// Build a decrypted record from validated multi-receiver specs.
    pub fn with_receivers(
        format: EntryFormat,
        receivers: Vec<ReceiverSpec>,
        secret: SecretBytes,
        note: Zeroizing<String>,
    ) -> Self {
        let receiver_argv = receivers
            .first()
            .map(|r| r.argv.clone())
            .unwrap_or_default();
        Self {
            format,
            receiver_argv,
            receivers,
            secret,
            note,
        }
    }
}

impl Drop for DecryptedRecord {
    fn drop(&mut self) {
        for arg in &mut self.receiver_argv {
            arg.zeroize();
        }
    }
}

impl fmt::Debug for DecryptedRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

/// Constant-time byte slice comparison.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    std::hint::black_box(diff) == 0
}

/// Read secret bytes from a stream using a pre-allocated bounded buffer.
pub fn read_secret_bounded(reader: &mut impl Read) -> Result<SecretBytes, CoreError> {
    let mut out = Zeroizing::new(Vec::with_capacity(MAX_SECRET_BYTES + 1));
    let mut chunk = Zeroizing::new([0u8; 4096]);
    loop {
        let remaining = (MAX_SECRET_BYTES + 1).saturating_sub(out.len());
        if remaining == 0 {
            break;
        }
        let to_read = remaining.min(chunk.len());
        match reader.read(&mut chunk[..to_read]) {
            Ok(0) => break,
            Ok(n) => {
                out.extend_from_slice(&chunk[..n]);
                if out.len() > MAX_SECRET_BYTES {
                    return Err(CoreError::InvalidInput(format!(
                        "secret value exceeds {MAX_SECRET_BYTES} bytes"
                    )));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(CoreError::Io(err.to_string())),
        }
    }
    SecretBytes::from_zeroizing(out)
}

/// Read one line from a pipe without `BufReader` into a pre-allocated buffer.
pub fn read_pin_line_no_bufreader(
    reader: &mut impl Read,
    max_bytes: usize,
) -> Result<PinBuffer, CoreError> {
    let cap = max_bytes.max(1);
    let mut buf = Zeroizing::new(Vec::with_capacity(cap));
    let mut byte = Zeroizing::new([0u8; 1]);
    let mut saw_any = false;
    loop {
        match reader.read(&mut byte[..]) {
            Ok(0) => break,
            Ok(_) => {
                saw_any = true;
                if byte[0] == b'\n' {
                    break;
                }
                if buf.len() >= cap {
                    return Err(CoreError::InvalidInput(format!(
                        "PIN exceeds maximum length of {cap} bytes"
                    )));
                }
                buf.push(byte[0]);
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(CoreError::Io(err.to_string())),
        }
    }
    if !saw_any {
        return Err(CoreError::AuthFailed("no PIN given".into()));
    }
    if buf.last() == Some(&b'\r') {
        buf.pop();
    }
    Ok(PinBuffer { inner: buf })
}

/// Decode base64 bytes into a pre-sized zeroizing buffer without reallocation.
pub fn decode_base64_zeroizing(b64: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
    let exact_cap = (b64.len() / 4) * 3 + 3;
    let mut out = Zeroizing::new(vec![0u8; exact_cap]);
    let written = B64_STANDARD
        .decode_slice(b64, &mut out)
        .map_err(|_| CoreError::AuthFailed("invalid base64 payload".into()))?;
    out.truncate(written);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn debug_output_is_redacted() {
        let pin = PinBuffer::from_string("secret-pin".to_string());
        let key = DerivedKey([0xAA; 32]);
        let secret = SecretBytes::new(b"top-secret-token".to_vec()).unwrap();
        let rec = DecryptedRecord::new(
            EntryFormat::PinVault4,
            vec!["/bin/cat".to_string()],
            secret.clone(),
            Zeroizing::new("private note".to_string()),
        );

        assert_eq!(format!("{pin:?}"), "[REDACTED]");
        assert_eq!(format!("{key:?}"), "[REDACTED]");
        assert_eq!(format!("{secret:?}"), "[REDACTED]");
        assert_eq!(format!("{rec:?}"), "[REDACTED]");
    }

    #[test]
    fn read_secret_bounded_rejects_empty_and_oversize() {
        let mut empty = Cursor::new(Vec::<u8>::new());
        assert_eq!(
            read_secret_bounded(&mut empty).unwrap_err().exit_code(),
            crate::error::ExitCode::Usage
        );

        let exact = vec![b'x'; MAX_SECRET_BYTES];
        let mut exact_cursor = Cursor::new(exact.clone());
        let ok = read_secret_bounded(&mut exact_cursor).unwrap();
        assert_eq!(ok.as_bytes(), &exact);

        let oversize = vec![b'x'; MAX_SECRET_BYTES + 1];
        let mut over_cursor = Cursor::new(oversize);
        assert_eq!(
            read_secret_bounded(&mut over_cursor).unwrap_err().exit_code(),
            crate::error::ExitCode::Usage
        );
    }

    #[test]
    fn read_pin_line_without_bufreader() {
        let mut cur = Cursor::new(b"my-pin-123\r\nsecond-line\n".to_vec());
        let pin = read_pin_line_no_bufreader(&mut cur, MAX_PIN_BYTES).unwrap();
        assert_eq!(pin.as_bytes(), b"my-pin-123");

        let mut empty = Cursor::new(Vec::<u8>::new());
        assert_eq!(
            read_pin_line_no_bufreader(&mut empty, MAX_PIN_BYTES)
                .unwrap_err()
                .exit_code(),
            crate::error::ExitCode::AuthFailed
        );
    }

    #[test]
    fn decode_base64_zeroizing_exact_capacity() {
        let decoded = decode_base64_zeroizing(b"aGVsbG8td29ybGQ=").unwrap();
        assert_eq!(decoded.as_slice(), b"hello-world");
    }

    #[cfg(unix)]
    #[test]
    fn terminal_echo_guard_rejects_non_tty_cleanly() {
        let file = std::fs::File::open("/dev/null").unwrap();
        use std::os::unix::io::AsRawFd;
        assert!(TerminalEchoGuard::disable(file.as_raw_fd()).is_err());
        assert!(TerminalRawGuard::enable(file.as_raw_fd()).is_err());
        assert!(ConsoleVtGuard::enable(file.as_raw_fd()).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn fd_byte_readers_handle_data_timeout_and_eof() {
        let mut fds = [0i32; 2];
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        let rfd = fds[0];
        let wfd = fds[1];

        // Timeout when pipe is empty.
        assert_eq!(read_fd_byte_with_timeout(rfd, 10).unwrap(), FdByte::Timeout);

        // Write two bytes and read via both timed and blocking readers.
        let payload = b"ab";
        assert_eq!(
            unsafe { libc::write(wfd, payload.as_ptr().cast::<libc::c_void>(), payload.len()) },
            2
        );
        assert_eq!(
            read_fd_byte_with_timeout(rfd, 50).unwrap(),
            FdByte::Byte(b'a')
        );
        assert_eq!(read_fd_byte_blocking(rfd).unwrap(), Some(b'b'));

        // Closing writer yields EOF without closing rfd.
        unsafe { libc::close(wfd) };
        assert_eq!(read_fd_byte_with_timeout(rfd, 50).unwrap(), FdByte::Eof);
        assert_eq!(read_fd_byte_blocking(rfd).unwrap(), None);
        unsafe { libc::close(rfd) };
    }
}
