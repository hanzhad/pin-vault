use crate::error::CoreError;

/// Result of a timed single-byte read from a file descriptor or console handle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FdByte {
    Byte(u8),
    Timeout,
    Eof,
}

/// RAII guard that disables terminal echo and restores it on drop.
#[cfg(unix)]
pub struct TerminalEchoGuard {
    fd: std::os::unix::io::RawFd,
    orig: libc::termios,
}

#[cfg(unix)]
impl TerminalEchoGuard {
    /// Disable `ECHO` on the given terminal file descriptor.
    pub fn disable(fd: std::os::unix::io::RawFd) -> Result<Self, CoreError> {
        let mut orig: libc::termios = unsafe { std::mem::zeroed() };
        if unsafe { libc::tcgetattr(fd, &mut orig) } != 0 {
            return Err(CoreError::Io("failed to read terminal attributes".into()));
        }
        let mut next = orig;
        next.c_lflag &= !libc::ECHO;
        if unsafe { libc::tcsetattr(fd, libc::TCSANOW, &next) } != 0 {
            return Err(CoreError::Io("failed to disable terminal echo".into()));
        }
        Ok(Self { fd, orig })
    }
}

#[cfg(unix)]
impl Drop for TerminalEchoGuard {
    fn drop(&mut self) {
        unsafe {
            libc::tcsetattr(self.fd, libc::TCSANOW, &self.orig);
        }
    }
}

/// RAII guard that enables raw terminal input mode and restores it on drop.
#[cfg(unix)]
pub struct TerminalRawGuard {
    fd: std::os::unix::io::RawFd,
    orig: libc::termios,
}

#[cfg(unix)]
impl TerminalRawGuard {
    /// Disable `ECHO | ICANON | ISIG` with `VMIN = 0, VTIME = 1` on `fd`.
    pub fn enable(fd: std::os::unix::io::RawFd) -> Result<Self, CoreError> {
        let mut orig: libc::termios = unsafe { std::mem::zeroed() };
        if unsafe { libc::tcgetattr(fd, &mut orig) } != 0 {
            return Err(CoreError::Io("failed to read terminal attributes".into()));
        }
        let mut next = orig;
        next.c_lflag &= !(libc::ECHO | libc::ICANON | libc::ISIG);
        next.c_cc[libc::VMIN] = 0;
        next.c_cc[libc::VTIME] = 1;
        if unsafe { libc::tcsetattr(fd, libc::TCSANOW, &next) } != 0 {
            return Err(CoreError::Io("failed to enable raw terminal mode".into()));
        }
        Ok(Self { fd, orig })
    }
}

#[cfg(unix)]
impl Drop for TerminalRawGuard {
    fn drop(&mut self) {
        unsafe {
            libc::tcsetattr(self.fd, libc::TCSANOW, &self.orig);
        }
    }
}

/// RAII guard for terminal VT output processing (no-op on Unix).
#[cfg(unix)]
pub struct ConsoleVtGuard;

#[cfg(unix)]
impl ConsoleVtGuard {
    /// Enable virtual terminal output mode (always succeeds on Unix).
    pub fn enable(_fd: std::os::unix::io::RawFd) -> Result<Self, CoreError> {
        Ok(Self)
    }
}

/// Read one byte from `fd` waiting up to `timeout_ms` milliseconds via `poll`.
#[cfg(unix)]
pub fn read_fd_byte_with_timeout(
    fd: std::os::unix::io::RawFd,
    timeout_ms: i32,
) -> Result<FdByte, CoreError> {
    let mut pfd = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    loop {
        let ready = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
        if ready < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(CoreError::Io(format!("poll failed: {err}")));
        }
        if ready == 0 {
            return Ok(FdByte::Timeout);
        }
        let mut byte = 0u8;
        let n = unsafe { libc::read(fd, (&mut byte as *mut u8).cast::<libc::c_void>(), 1) };
        if n < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(CoreError::Io(format!("read failed: {err}")));
        }
        if n == 0 {
            return Ok(FdByte::Eof);
        }
        return Ok(FdByte::Byte(byte));
    }
}

/// Read one byte from `fd` without closing it, returning `None` on EOF.
#[cfg(unix)]
pub fn read_fd_byte_blocking(fd: std::os::unix::io::RawFd) -> Result<Option<u8>, CoreError> {
    let mut byte = 0u8;
    loop {
        let n = unsafe { libc::read(fd, (&mut byte as *mut u8).cast::<libc::c_void>(), 1) };
        if n < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(CoreError::Io(format!("read failed: {err}")));
        }
        if n == 0 {
            return Ok(None);
        }
        return Ok(Some(byte));
    }
}

/// RAII guard that disables terminal echo on Windows and restores it on drop.
#[cfg(windows)]
pub struct TerminalEchoGuard {
    handle: std::os::windows::io::RawHandle,
    orig_mode: u32,
}

#[cfg(windows)]
impl TerminalEchoGuard {
    /// Disable `ENABLE_ECHO_INPUT` on the given console handle.
    pub fn disable(handle: std::os::windows::io::BorrowedHandle<'_>) -> Result<Self, CoreError> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Console::{
            GetConsoleMode, SetConsoleMode, ENABLE_ECHO_INPUT,
        };
        let raw = handle.as_raw_handle();
        let mut orig_mode: u32 = 0;
        if unsafe { GetConsoleMode(raw, &mut orig_mode) } == 0 {
            return Err(CoreError::Io("failed to read console mode".into()));
        }
        let next_mode = orig_mode & !ENABLE_ECHO_INPUT;
        if unsafe { SetConsoleMode(raw, next_mode) } == 0 {
            return Err(CoreError::Io("failed to disable console echo".into()));
        }
        Ok(Self {
            handle: raw,
            orig_mode,
        })
    }
}

#[cfg(windows)]
impl Drop for TerminalEchoGuard {
    fn drop(&mut self) {
        use windows_sys::Win32::System::Console::SetConsoleMode;
        unsafe {
            SetConsoleMode(self.handle, self.orig_mode);
        }
    }
}

/// RAII guard that enables raw virtual-terminal input mode on Windows console handles.
#[cfg(windows)]
pub struct TerminalRawGuard {
    handle: std::os::windows::io::RawHandle,
    orig_mode: u32,
}

#[cfg(windows)]
impl TerminalRawGuard {
    /// Disable line/echo/processed input and enable virtual terminal input on `handle`.
    pub fn enable(handle: std::os::windows::io::BorrowedHandle<'_>) -> Result<Self, CoreError> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Console::{
            GetConsoleMode, SetConsoleMode, ENABLE_ECHO_INPUT, ENABLE_LINE_INPUT,
            ENABLE_PROCESSED_INPUT, ENABLE_VIRTUAL_TERMINAL_INPUT,
        };
        let raw = handle.as_raw_handle();
        let mut orig_mode: u32 = 0;
        if unsafe { GetConsoleMode(raw, &mut orig_mode) } == 0 {
            return Err(CoreError::Io("failed to read console mode".into()));
        }
        let next_mode = (orig_mode
            & !(ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_PROCESSED_INPUT))
            | ENABLE_VIRTUAL_TERMINAL_INPUT;
        if unsafe { SetConsoleMode(raw, next_mode) } == 0 {
            return Err(CoreError::Io("failed to enable raw console mode".into()));
        }
        Ok(Self {
            handle: raw,
            orig_mode,
        })
    }
}

#[cfg(windows)]
impl Drop for TerminalRawGuard {
    fn drop(&mut self) {
        use windows_sys::Win32::System::Console::SetConsoleMode;
        unsafe {
            SetConsoleMode(self.handle, self.orig_mode);
        }
    }
}

/// RAII guard that enables virtual-terminal output processing on Windows console handles.
#[cfg(windows)]
pub struct ConsoleVtGuard {
    handle: std::os::windows::io::RawHandle,
    orig_mode: u32,
}

#[cfg(windows)]
impl ConsoleVtGuard {
    /// Enable `ENABLE_VIRTUAL_TERMINAL_PROCESSING` on `handle`.
    pub fn enable(handle: std::os::windows::io::BorrowedHandle<'_>) -> Result<Self, CoreError> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Console::{
            GetConsoleMode, SetConsoleMode, ENABLE_VIRTUAL_TERMINAL_PROCESSING,
        };
        let raw = handle.as_raw_handle();
        let mut orig_mode: u32 = 0;
        if unsafe { GetConsoleMode(raw, &mut orig_mode) } == 0 {
            return Err(CoreError::Io("failed to read console output mode".into()));
        }
        let next_mode = orig_mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING;
        if unsafe { SetConsoleMode(raw, next_mode) } == 0 {
            return Err(CoreError::Io(
                "failed to enable virtual terminal processing".into(),
            ));
        }
        Ok(Self {
            handle: raw,
            orig_mode,
        })
    }
}

#[cfg(windows)]
impl Drop for ConsoleVtGuard {
    fn drop(&mut self) {
        use windows_sys::Win32::System::Console::SetConsoleMode;
        unsafe {
            SetConsoleMode(self.handle, self.orig_mode);
        }
    }
}

#[cfg(windows)]
thread_local! {
    static WIN_VT_PENDING: std::cell::RefCell<std::collections::VecDeque<u8>> =
        const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
}

/// Read one console input byte with timeout, mapping arrow keys to VT sequences.
#[cfg(windows)]
pub fn read_console_byte_with_timeout(
    handle: std::os::windows::io::BorrowedHandle<'_>,
    timeout_ms: u32,
) -> Result<FdByte, CoreError> {
    use std::os::windows::io::AsRawHandle;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::System::Console::{
        GetNumberOfConsoleInputEvents, ReadConsoleInputW, INPUT_RECORD, KEY_EVENT,
    };

    if let Some(pending) = WIN_VT_PENDING.with(|q| q.borrow_mut().pop_front()) {
        return Ok(FdByte::Byte(pending));
    }

    let raw = handle.as_raw_handle();
    let deadline = Instant::now() + Duration::from_millis(u64::from(timeout_ms));
    loop {
        let mut count: u32 = 0;
        if unsafe { GetNumberOfConsoleInputEvents(raw, &mut count) } == 0 {
            return Err(CoreError::Io("failed to query console input events".into()));
        }
        if count == 0 {
            if Instant::now() >= deadline {
                return Ok(FdByte::Timeout);
            }
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }

        let mut rec: INPUT_RECORD = unsafe { std::mem::zeroed() };
        let mut read_count: u32 = 0;
        if unsafe { ReadConsoleInputW(raw, &mut rec, 1, &mut read_count) } == 0 {
            return Err(CoreError::Io("failed to read console input".into()));
        }
        if read_count == 0 {
            return Ok(FdByte::Eof);
        }
        if u32::from(rec.EventType) != KEY_EVENT {
            continue;
        }
        let key = unsafe { rec.Event.KeyEvent };
        if key.bKeyDown == 0 {
            continue;
        }
        let ch = unsafe { key.uChar.UnicodeChar };
        if ch != 0 && ch <= 0x7f {
            return Ok(FdByte::Byte(ch as u8));
        }
        let seq: Option<[u8; 2]> = match key.wVirtualKeyCode {
            0x26 => Some(*b"[A"), // VK_UP
            0x28 => Some(*b"[B"), // VK_DOWN
            0x27 => Some(*b"[C"), // VK_RIGHT
            0x25 => Some(*b"[D"), // VK_LEFT
            _ => None,
        };
        if let Some([b1, b2]) = seq {
            WIN_VT_PENDING.with(|q| {
                let mut q = q.borrow_mut();
                q.push_back(b1);
                q.push_back(b2);
            });
            return Ok(FdByte::Byte(0x1B));
        }
    }
}

