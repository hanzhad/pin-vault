use std::fs::{File, OpenOptions};
use std::io::{self, IsTerminal, Read, Write};

use pin_vault_core::memory::{
    read_pin_line_no_bufreader, read_secret_bounded, ConsoleVtGuard, FdByte, TerminalEchoGuard,
    TerminalRawGuard, MAX_PIN_BYTES, MAX_SECRET_BYTES,
};
#[cfg(unix)]
use pin_vault_core::memory::{read_fd_byte_blocking, read_fd_byte_with_timeout};
#[cfg(windows)]
use pin_vault_core::memory::read_console_byte_with_timeout;
use pin_vault_core::{CoreError, PinBuffer, SecretBytes};
use zeroize::Zeroizing;

use crate::cli::UpdatePart;

const MAX_TOKEN_LINE_BYTES: usize = MAX_SECRET_BYTES + 4096;
const MAX_VISIBLE_LINE_BYTES: usize = 65_536;
const ESC_FOLLOWUP_TIMEOUT_MS: i32 = 150;

#[cfg(unix)]
struct RawFdReader(std::os::unix::io::RawFd);

#[cfg(unix)]
impl Read for RawFdReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        match read_fd_byte_blocking(self.0) {
            Ok(Some(b)) => {
                buf[0] = b;
                Ok(1)
            }
            Ok(None) => Ok(0),
            Err(err) => Err(io::Error::other(err.to_string())),
        }
    }
}

/// Runtime I/O seams supporting `PIN_VAULT_INPUT_FD` and `PIN_VAULT_KEY_FD`.
pub struct IoContext {
    #[cfg(unix)]
    input_fd: Option<std::os::unix::io::RawFd>,
    #[cfg(unix)]
    key_fd: Option<std::os::unix::io::RawFd>,
}

impl IoContext {
    pub fn from_env() -> Result<Self, CoreError> {
        #[cfg(unix)]
        {
            let input_fd = parse_env_fd("PIN_VAULT_INPUT_FD")?;
            let key_fd = parse_env_fd("PIN_VAULT_KEY_FD")?;
            Ok(Self { input_fd, key_fd })
        }
        #[cfg(not(unix))]
        {
            reject_unix_only_fd_env("PIN_VAULT_INPUT_FD")?;
            reject_unix_only_fd_env("PIN_VAULT_KEY_FD")?;
            Ok(Self {})
        }
    }

    pub fn has_input_fd(&self) -> bool {
        #[cfg(unix)]
        {
            self.input_fd.is_some()
        }
        #[cfg(not(unix))]
        {
            false
        }
    }

    pub fn has_key_fd(&self) -> bool {
        #[cfg(unix)]
        {
            self.key_fd.is_some()
        }
        #[cfg(not(unix))]
        {
            false
        }
    }

    /// Read a PIN line without echoing or printing prompts when `PIN_VAULT_INPUT_FD` is set.
    pub fn ask_pin(&mut self, prompt: &str) -> Result<PinBuffer, CoreError> {
        #[cfg(unix)]
        if let Some(fd) = self.input_fd {
            let mut reader = RawFdReader(fd);
            return read_pin_line_no_bufreader(&mut reader, MAX_PIN_BYTES);
        }

        let mut tty = open_tty_rw().map_err(|_| {
            CoreError::AuthFailed(
                "needs a terminal: the PIN and the token are read from it".into(),
            )
        })?;
        tty.write_prompt(prompt)?;
        let _echo_guard = tty.disable_echo()?;
        let res = tty.read_pin_line(MAX_PIN_BYTES);
        drop(_echo_guard);
        let _ = tty.write_newline();
        res
    }

    /// Read a hidden token line (whitespace stripped) without `PIN_VAULT_INPUT_FD` prompt noise.
    pub fn ask_hidden_token(&mut self, prompt: &str) -> Result<SecretBytes, CoreError> {
        #[cfg(unix)]
        let mut buf = if let Some(fd) = self.input_fd {
            let mut reader = RawFdReader(fd);
            read_line_zeroizing(&mut reader, MAX_TOKEN_LINE_BYTES)?
        } else {
            let mut tty = open_tty_rw()?;
            tty.write_prompt(prompt)?;
            let _echo_guard = tty.disable_echo()?;
            let res = tty.read_line_zeroizing(MAX_TOKEN_LINE_BYTES);
            drop(_echo_guard);
            let _ = tty.write_newline();
            res?
        };

        #[cfg(not(unix))]
        let mut buf = {
            let mut tty = open_tty_rw()?;
            tty.write_prompt(prompt)?;
            let _echo_guard = tty.disable_echo()?;
            let res = tty.read_line_zeroizing(MAX_TOKEN_LINE_BYTES);
            drop(_echo_guard);
            let _ = tty.write_newline();
            res?
        };

        buf.retain(|b| !b.is_ascii_whitespace());
        if buf.is_empty() {
            return Err(CoreError::InvalidInput(
                "no token entered: nothing stored".into(),
            ));
        }
        SecretBytes::from_zeroizing(buf)
    }

    /// Read one visible line from `PIN_VAULT_INPUT_FD` or the terminal.
    pub fn ask_visible_line(&mut self, prompt: &str) -> Result<String, CoreError> {
        #[cfg(unix)]
        if let Some(fd) = self.input_fd {
            let mut reader = RawFdReader(fd);
            return read_line_plain(&mut reader, MAX_VISIBLE_LINE_BYTES);
        }

        let mut tty = open_tty_rw()?;
        tty.write_prompt(prompt)?;
        tty.read_line_plain(MAX_VISIBLE_LINE_BYTES)
    }

    /// Read secret bytes from `stdin` (disabling echo when `stdin` is a terminal).
    pub fn read_stdin_secret(&self) -> Result<SecretBytes, CoreError> {
        let stdin = io::stdin();
        if stdin.is_terminal() {
            eprintln!(
                "paste the value, then press Ctrl-D (twice if the text does not end in a newline). Nothing shows."
            );
            let _echo_guard = disable_stdin_echo(&stdin)?;
            let mut locked = stdin.lock();
            let res = read_secret_bounded(&mut locked);
            drop(_echo_guard);
            eprintln!();
            res
        } else {
            let mut locked = stdin.lock();
            read_secret_bounded(&mut locked)
        }
    }

    /// Wait for Enter in `get` TTY alternate-screen mode.
    pub fn wait_for_enter(&mut self) {
        #[cfg(unix)]
        if let Some(fd) = self.input_fd {
            let mut reader = RawFdReader(fd);
            let _ = read_line_plain(&mut reader, 256);
            return;
        }
        if let Ok(mut tty) = open_tty_rw() {
            let _ = tty.read_line_plain(256);
        }
    }

    /// Pick an entry name via interactive menu or numbered list.
    pub fn pick_entry(&mut self, names: &[String]) -> Result<String, CoreError> {
        self.pick_from_list(
            names,
            "which: ",
            "nothing stored yet: pin-vault add <name>",
            "not on the list: pin-vault list shows the names",
        )
    }

    /// Pick a secret key via interactive menu or numbered list.
    #[allow(dead_code)]
    pub fn pick_secret(&mut self, keys: &[String]) -> Result<String, CoreError> {
        self.pick_from_list(
            keys,
            "which secret: ",
            "no secrets stored in entry",
            "not on the list: choose one of the listed secret keys",
        )
    }

    fn pick_from_list(
        &mut self,
        items: &[String],
        prompt: &str,
        empty_msg: &str,
        invalid_msg: &str,
    ) -> Result<String, CoreError> {
        if items.is_empty() {
            return Err(CoreError::NotFound(empty_msg.into()));
        }

        if self.menu_wanted() {
            let idx = self.run_arrow_menu(items)?;
            return Ok(items[idx].clone());
        }

        let mut stderr = io::stderr().lock();
        for (idx, item) in items.iter().enumerate() {
            let _ = writeln!(stderr, "  {}) {item}", idx + 1);
        }
        drop(stderr);

        let answer = self.ask_visible_line(prompt)?;
        if let Ok(num) = answer.parse::<usize>() {
            if num >= 1 && num <= items.len() {
                return Ok(items[num - 1].clone());
            }
        }
        if let Some(found) = items.iter().find(|n| n.as_str() == answer) {
            return Ok(found.clone());
        }
        Err(CoreError::InvalidInput(invalid_msg.into()))
    }

    /// Pick which payload part to update (`token`, `receiver`, or `note`).
    pub fn pick_update_part(&mut self) -> Result<UpdatePart, CoreError> {
        if self.menu_wanted() {
            let items = [
                "token".to_string(),
                "receiver".to_string(),
                "note".to_string(),
            ];
            let idx = self.run_arrow_menu(&items)?;
            return Ok(match idx {
                0 => UpdatePart::Token,
                1 => UpdatePart::Receiver,
                _ => UpdatePart::Note,
            });
        }

        let answer = self.ask_visible_line("change token, receiver or note: ")?;
        match answer.as_str() {
            "token" => Ok(UpdatePart::Token),
            "receiver" => Ok(UpdatePart::Receiver),
            "note" => Ok(UpdatePart::Note),
            _ => Err(CoreError::InvalidInput("token, receiver or note".into())),
        }
    }

    fn menu_wanted(&self) -> bool {
        if self.has_key_fd() {
            return true;
        }
        if self.has_input_fd() {
            return false;
        }
        can_open_tty()
    }

    fn run_arrow_menu(&mut self, items: &[String]) -> Result<usize, CoreError> {
        #[cfg(unix)]
        if let Some(fd) = self.key_fd {
            let mut stderr = io::stderr().lock();
            let mut source = UnixFdSource(fd);
            return run_menu_loop(items, &mut source, &mut stderr);
        }

        let mut tty = open_tty_rw()?;
        tty.run_raw_menu(items)
    }
}

/// Alternate screen guard for `get` when stdout is a terminal.
pub struct AltScreenGuard {
    active: bool,
    _vt_guard: Option<ConsoleVtGuard>,
}

impl AltScreenGuard {
    pub fn enter() -> Self {
        let vt_guard = enable_stdout_vt().ok();
        let mut stdout = io::stdout().lock();
        let _ = stdout.write_all(b"\x1b[?1049h");
        let _ = stdout.flush();
        Self {
            active: true,
            _vt_guard: vt_guard,
        }
    }
}

impl Drop for AltScreenGuard {
    fn drop(&mut self) {
        if self.active {
            let mut stdout = io::stdout().lock();
            let _ = stdout.write_all(b"\x1b[?1049l");
            let _ = stdout.flush();
            self.active = false;
        }
    }
}

fn enable_stdout_vt() -> Result<ConsoleVtGuard, CoreError> {
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        ConsoleVtGuard::enable(io::stdout().as_raw_fd())
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsHandle;
        ConsoleVtGuard::enable(io::stdout().as_handle())
    }
}

#[cfg(unix)]
fn parse_env_fd(var_name: &str) -> Result<Option<std::os::unix::io::RawFd>, CoreError> {
    let Ok(raw) = std::env::var(var_name) else {
        return Ok(None);
    };
    if raw.is_empty() {
        return Ok(None);
    }
    let fd: std::os::unix::io::RawFd = raw.parse().map_err(|_| {
        CoreError::InvalidInput(format!("{var_name} must be a valid file descriptor"))
    })?;
    if fd < 0 {
        return Err(CoreError::InvalidInput(format!(
            "{var_name} must be a non-negative file descriptor"
        )));
    }
    Ok(Some(fd))
}

#[cfg(not(unix))]
fn reject_unix_only_fd_env(var_name: &str) -> Result<(), CoreError> {
    if std::env::var(var_name).is_ok_and(|v| !v.is_empty()) {
        return Err(CoreError::InvalidInput(format!(
            "{var_name} is only supported on Unix platforms"
        )));
    }
    Ok(())
}

fn disable_stdin_echo(stdin: &io::Stdin) -> Result<TerminalEchoGuard, CoreError> {
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        TerminalEchoGuard::disable(stdin.as_raw_fd())
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsHandle;
        TerminalEchoGuard::disable(stdin.as_handle())
    }
}

struct TtyDevice {
    #[cfg(unix)]
    file: File,
    #[cfg(windows)]
    input: File,
    #[cfg(windows)]
    output: File,
}

fn can_open_tty() -> bool {
    open_tty_rw().is_ok()
}

fn open_tty_rw() -> Result<TtyDevice, CoreError> {
    #[cfg(unix)]
    {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/tty")
            .map_err(|_| {
                CoreError::Io("needs a terminal: the PIN and the token are read from it".into())
            })?;
        Ok(TtyDevice { file })
    }
    #[cfg(windows)]
    {
        let input = OpenOptions::new()
            .read(true)
            .write(true)
            .open("CONIN$")
            .map_err(|_| {
                CoreError::Io("needs a terminal: the PIN and the token are read from it".into())
            })?;
        let output = OpenOptions::new()
            .read(true)
            .write(true)
            .open("CONOUT$")
            .map_err(|_| {
                CoreError::Io("needs a terminal: the PIN and the token are read from it".into())
            })?;
        Ok(TtyDevice { input, output })
    }
}

impl TtyDevice {
    fn write_prompt(&mut self, prompt: &str) -> Result<(), CoreError> {
        if prompt.is_empty() {
            return Ok(());
        }
        #[cfg(unix)]
        {
            self.file.write_all(prompt.as_bytes())?;
            self.file.flush()?;
        }
        #[cfg(windows)]
        {
            self.output.write_all(prompt.as_bytes())?;
            self.output.flush()?;
        }
        Ok(())
    }

    fn write_newline(&mut self) -> Result<(), CoreError> {
        #[cfg(unix)]
        {
            self.file.write_all(b"\n")?;
            self.file.flush()?;
        }
        #[cfg(windows)]
        {
            self.output.write_all(b"\n")?;
            self.output.flush()?;
        }
        Ok(())
    }

    fn disable_echo(&self) -> Result<TerminalEchoGuard, CoreError> {
        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            TerminalEchoGuard::disable(self.file.as_raw_fd())
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::AsHandle;
            TerminalEchoGuard::disable(self.input.as_handle())
        }
    }

    fn read_pin_line(&mut self, max_bytes: usize) -> Result<PinBuffer, CoreError> {
        #[cfg(unix)]
        {
            read_pin_line_no_bufreader(&mut self.file, max_bytes)
        }
        #[cfg(windows)]
        {
            read_pin_line_no_bufreader(&mut self.input, max_bytes)
        }
    }

    fn read_line_zeroizing(&mut self, max_bytes: usize) -> Result<Zeroizing<Vec<u8>>, CoreError> {
        #[cfg(unix)]
        {
            read_line_zeroizing(&mut self.file, max_bytes)
        }
        #[cfg(windows)]
        {
            read_line_zeroizing(&mut self.input, max_bytes)
        }
    }

    fn read_line_plain(&mut self, max_bytes: usize) -> Result<String, CoreError> {
        #[cfg(unix)]
        {
            read_line_plain(&mut self.file, max_bytes)
        }
        #[cfg(windows)]
        {
            read_line_plain(&mut self.input, max_bytes)
        }
    }

    fn run_raw_menu(&mut self, items: &[String]) -> Result<usize, CoreError> {
        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            let fd = self.file.as_raw_fd();
            let _raw_guard = TerminalRawGuard::enable(fd)?;
            let _vt_guard = ConsoleVtGuard::enable(fd)?;
            let mut source = UnixFdSource(fd);
            let mut writer = self.file.try_clone()?;
            run_menu_loop(items, &mut source, &mut writer)
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::AsHandle;
            let in_handle = self.input.as_handle();
            let out_handle = self.output.as_handle();
            let _raw_guard = TerminalRawGuard::enable(in_handle)?;
            let _vt_guard = ConsoleVtGuard::enable(out_handle)?;
            let mut source = WinConsoleSource(self.input.as_handle());
            let mut writer = self.output.try_clone()?;
            run_menu_loop(items, &mut source, &mut writer)
        }
    }
}

fn read_line_zeroizing(
    reader: &mut impl Read,
    max_bytes: usize,
) -> Result<Zeroizing<Vec<u8>>, CoreError> {
    let cap = max_bytes.max(1);
    let mut buf = Zeroizing::new(Vec::with_capacity(256));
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
                        "input exceeds maximum length of {cap} bytes"
                    )));
                }
                buf.push(byte[0]);
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(CoreError::Io(err.to_string())),
        }
    }
    if !saw_any {
        return Err(CoreError::AuthFailed("unexpected end of input".into()));
    }
    if buf.last() == Some(&b'\r') {
        buf.pop();
    }
    Ok(buf)
}

fn read_line_plain(reader: &mut impl Read, max_bytes: usize) -> Result<String, CoreError> {
    let raw = read_line_zeroizing(reader, max_bytes)?;
    let s = std::str::from_utf8(&raw)
        .map_err(|_| CoreError::InvalidInput("input must be valid UTF-8".into()))?;
    Ok(s.to_string())
}

trait MenuByteSource {
    fn read_blocking(&mut self) -> Result<Option<u8>, CoreError>;
    fn read_followup(&mut self, timeout_ms: i32) -> Result<Option<u8>, CoreError>;
}

#[cfg(unix)]
struct UnixFdSource(std::os::unix::io::RawFd);

#[cfg(unix)]
impl MenuByteSource for UnixFdSource {
    fn read_blocking(&mut self) -> Result<Option<u8>, CoreError> {
        loop {
            match read_fd_byte_with_timeout(self.0, 500)? {
                FdByte::Byte(b) => return Ok(Some(b)),
                FdByte::Timeout => continue,
                FdByte::Eof => return Ok(None),
            }
        }
    }

    fn read_followup(&mut self, timeout_ms: i32) -> Result<Option<u8>, CoreError> {
        match read_fd_byte_with_timeout(self.0, timeout_ms)? {
            FdByte::Byte(b) => Ok(Some(b)),
            FdByte::Timeout | FdByte::Eof => Ok(None),
        }
    }
}

#[cfg(windows)]
struct WinConsoleSource<'a>(std::os::windows::io::BorrowedHandle<'a>);

#[cfg(windows)]
impl MenuByteSource for WinConsoleSource<'_> {
    fn read_blocking(&mut self) -> Result<Option<u8>, CoreError> {
        loop {
            match read_console_byte_with_timeout(self.0, 500)? {
                FdByte::Byte(b) => return Ok(Some(b)),
                FdByte::Timeout => continue,
                FdByte::Eof => return Ok(None),
            }
        }
    }

    fn read_followup(&mut self, timeout_ms: i32) -> Result<Option<u8>, CoreError> {
        match read_console_byte_with_timeout(self.0, timeout_ms.max(0) as u32)? {
            FdByte::Byte(b) => Ok(Some(b)),
            FdByte::Timeout | FdByte::Eof => Ok(None),
        }
    }
}

struct MenuCleanup<'a, W: Write> {
    writer: &'a mut W,
    lines: usize,
}

impl<W: Write> Drop for MenuCleanup<'_, W> {
    fn drop(&mut self) {
        let _ = write!(self.writer, "\x1b[{}A\x1b[J\x1b[?25h", self.lines);
        let _ = self.writer.flush();
    }
}

fn draw_menu(writer: &mut impl Write, items: &[String], sel: usize) -> Result<(), CoreError> {
    writer.write_all(b"\r\x1b[Kchoose with up and down, enter to pick, esc to cancel\n")?;
    for (idx, item) in items.iter().enumerate() {
        if idx == sel {
            write!(writer, "\r\x1b[K\x1b[7m  > {item}\x1b[0m\n")?;
        } else {
            write!(writer, "\r\x1b[K    {item}\n")?;
        }
    }
    writer.flush()?;
    Ok(())
}

fn run_menu_loop<S: MenuByteSource, W: Write>(
    items: &[String],
    source: &mut S,
    writer: &mut W,
) -> Result<usize, CoreError> {
    writer.write_all(b"\x1b[?25l")?;
    draw_menu(writer, items, 0)?;

    let mut sel = 0usize;
    let total_lines = items.len() + 1;
    let result = {
        let cleanup = MenuCleanup {
            writer,
            lines: total_lines,
        };
        loop {
            let Some(k) = source.read_blocking()? else {
                break Err(CoreError::Io("menu cancelled".into()));
            };
            match k {
                b'\r' | b'\n' => break Ok(sel),
                b'q' | 0x03 => break Err(CoreError::Io("menu cancelled".into())),
                0x1b => {
                    let Some(k2) = source.read_followup(ESC_FOLLOWUP_TIMEOUT_MS)? else {
                        break Err(CoreError::Io("menu cancelled".into()));
                    };
                    if k2 != b'[' && k2 != b'O' {
                        continue;
                    }
                    let Some(k3) = source.read_followup(ESC_FOLLOWUP_TIMEOUT_MS)? else {
                        continue;
                    };
                    match k3 {
                        b'A' => sel = (sel + items.len() - 1) % items.len(),
                        b'B' => sel = (sel + 1) % items.len(),
                        _ => continue,
                    }
                    write!(cleanup.writer, "\x1b[{total_lines}A")?;
                    draw_menu(cleanup.writer, items, sel)?;
                }
                _ => continue,
            }
        }
    };
    result
}
