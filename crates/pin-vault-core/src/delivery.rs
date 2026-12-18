use std::env;
#[cfg(any(unix, test))]
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;

use zeroize::Zeroizing;

use crate::error::CoreError;
use crate::memory::{ReceiverSpec, SecretBytes};

/// Windows process creation flag `CREATE_NO_WINDOW` (`0x0800_0000`).
pub const WINDOWS_CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Default maximum captured `stdout` + `stderr` bytes per receiver in GUI mode.
pub const DEFAULT_MAX_OUTPUT_BYTES: usize = 256 * 1024;

/// Suppress console window creation on Windows; no-op on other platforms.
#[allow(unused_variables)]
pub fn configure_no_window(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(WINDOWS_CREATE_NO_WINDOW);
    }
}

/// Format an entry and optional receiver target for GUI progress and output logs.
pub fn format_delivery_label(entry: &str, target: &str) -> String {
    if target.is_empty() {
        entry.to_string()
    } else {
        format!("{entry} \u{00b7} {target}")
    }
}

/// Execution mode for receiver child processes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeliveryOptions {
    /// Suppress console window creation on Windows (`CREATE_NO_WINDOW`).
    pub no_window: bool,
    /// Pipe `stdout` and `stderr` to event callbacks instead of inheriting terminal I/O.
    pub capture_output: bool,
    /// Maximum combined `stdout` and `stderr` bytes retained per receiver.
    pub max_output_bytes: usize,
}

impl DeliveryOptions {
    /// Inherit terminal `stdout`/`stderr` without `CREATE_NO_WINDOW` (default CLI mode).
    pub const fn cli() -> Self {
        Self {
            no_window: false,
            capture_output: false,
            max_output_bytes: DEFAULT_MAX_OUTPUT_BYTES,
        }
    }

    /// Suppress Windows console windows and stream bounded `stdout`/`stderr` in RAM (GUI mode).
    pub const fn gui() -> Self {
        Self {
            no_window: true,
            capture_output: true,
            max_output_bytes: DEFAULT_MAX_OUTPUT_BYTES,
        }
    }
}

impl Default for DeliveryOptions {
    fn default() -> Self {
        Self::cli()
    }
}

/// Output stream source for captured receiver output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputStream {
    Stdout,
    Stderr,
}

/// One streamed chunk of captured receiver output stored in zeroized RAM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveryOutputChunk {
    pub entry: String,
    pub target: String,
    pub stream: OutputStream,
    pub data: Zeroizing<Vec<u8>>,
}

impl DeliveryOutputChunk {
    /// Return the `[entry · target]` (or `entry`) attribution label for this chunk.
    pub fn label(&self) -> String {
        format_delivery_label(&self.entry, &self.target)
    }
}

/// Live lifecycle and output events emitted during receiver delivery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeliveryEvent {
    Started {
        entry: String,
        target: String,
    },
    Output(DeliveryOutputChunk),
    OutputTruncated {
        entry: String,
        target: String,
    },
    Finished {
        entry: String,
        target: String,
        result: Result<(), CoreError>,
    },
}

impl DeliveryEvent {
    /// Return the vault entry name for this event.
    pub fn entry(&self) -> &str {
        match self {
            Self::Started { entry, .. }
            | Self::OutputTruncated { entry, .. }
            | Self::Finished { entry, .. } => entry,
            Self::Output(chunk) => &chunk.entry,
        }
    }

    /// Return the receiver target name (empty for unnamed receivers).
    pub fn target(&self) -> &str {
        match self {
            Self::Started { target, .. }
            | Self::OutputTruncated { target, .. }
            | Self::Finished { target, .. } => target,
            Self::Output(chunk) => &chunk.target,
        }
    }

    /// Return the formatted attribution label (`entry · target` or `entry`).
    pub fn label(&self) -> String {
        format_delivery_label(self.entry(), self.target())
    }
}

/// Tokenize a Unix `--receiver` command string using POSIX quote and escape rules.
pub fn tokenize_receiver_unix(cmd: &str) -> Result<Vec<String>, CoreError> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut in_token = false;
    let mut chars = cmd.chars().peekable();

    while let Some(c) = chars.next() {
        if c.is_ascii_whitespace() {
            if in_token {
                args.push(std::mem::take(&mut cur));
                in_token = false;
            }
            continue;
        }
        in_token = true;
        match c {
            '\'' => {
                let mut closed = false;
                for sc in chars.by_ref() {
                    if sc == '\'' {
                        closed = true;
                        break;
                    }
                    cur.push(sc);
                }
                if !closed {
                    return Err(CoreError::InvalidInput(
                        "unclosed single quote in receiver command".into(),
                    ));
                }
            }
            '"' => {
                let mut closed = false;
                while let Some(dc) = chars.next() {
                    if dc == '"' {
                        closed = true;
                        break;
                    }
                    if dc == '\\' {
                        match chars.peek().copied() {
                            Some('"') | Some('\\') | Some('$') | Some('`') => {
                                cur.push(chars.next().unwrap());
                            }
                            Some('\n') => {
                                chars.next();
                            }
                            Some(_) => {
                                cur.push('\\');
                                cur.push(chars.next().unwrap());
                            }
                            None => {
                                return Err(CoreError::InvalidInput(
                                    "unclosed double quote in receiver command".into(),
                                ));
                            }
                        }
                    } else {
                        cur.push(dc);
                    }
                }
                if !closed {
                    return Err(CoreError::InvalidInput(
                        "unclosed double quote in receiver command".into(),
                    ));
                }
            }
            '\\' => match chars.next() {
                Some('\n') => {}
                Some(escaped) => cur.push(escaped),
                None => {
                    return Err(CoreError::InvalidInput(
                        "trailing escape backslash in receiver command".into(),
                    ));
                }
            },
            other => cur.push(other),
        }
    }

    if in_token {
        args.push(cur);
    }
    Ok(args)
}

/// Tokenize a Windows `--receiver` command string using `CommandLineToArgvW`-style rules.
pub fn tokenize_receiver_windows(cmd: &str) -> Result<Vec<String>, CoreError> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut in_token = false;
    let mut in_quotes = false;
    let chars: Vec<char> = cmd.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        let c = chars[i];
        if !in_quotes && c.is_ascii_whitespace() {
            if in_token {
                args.push(std::mem::take(&mut cur));
                in_token = false;
            }
            i += 1;
            continue;
        }

        in_token = true;
        if c == '\\' {
            let mut slash_count = 0;
            while i < chars.len() && chars[i] == '\\' {
                slash_count += 1;
                i += 1;
            }
            if i < chars.len() && chars[i] == '"' {
                for _ in 0..(slash_count / 2) {
                    cur.push('\\');
                }
                if slash_count % 2 == 1 {
                    cur.push('"');
                    i += 1;
                } else {
                    // Even backslashes followed by quote: treat quote normally.
                    if in_quotes && i + 1 < chars.len() && chars[i + 1] == '"' {
                        cur.push('"');
                        i += 2;
                    } else {
                        in_quotes = !in_quotes;
                        i += 1;
                    }
                }
            } else {
                for _ in 0..slash_count {
                    cur.push('\\');
                }
            }
        } else if c == '"' {
            if in_quotes && i + 1 < chars.len() && chars[i + 1] == '"' {
                cur.push('"');
                i += 2;
            } else {
                in_quotes = !in_quotes;
                i += 1;
            }
        } else {
            cur.push(c);
            i += 1;
        }
    }

    if in_quotes {
        return Err(CoreError::InvalidInput(
            "unclosed double quote in receiver command".into(),
        ));
    }
    if in_token {
        args.push(cur);
    }
    Ok(args)
}

/// Tokenize `--receiver <cmd>` using the active platform's quoting rules.
pub fn tokenize_receiver(cmd: &str) -> Result<Vec<String>, CoreError> {
    #[cfg(windows)]
    {
        tokenize_receiver_windows(cmd)
    }
    #[cfg(not(windows))]
    {
        tokenize_receiver_unix(cmd)
    }
}

#[cfg(unix)]
fn is_executable_file_unix(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0
}

#[cfg(unix)]
fn resolve_executable_unix_with_path(
    program: &str,
    path_var: Option<&str>,
) -> Result<PathBuf, CoreError> {
    if program.is_empty() {
        return Err(CoreError::InvalidInput(
            "receiver executable must not be empty".into(),
        ));
    }
    if program.contains('/') {
        let p = PathBuf::from(program);
        if is_executable_file_unix(&p) {
            return Ok(p);
        }
        return Err(CoreError::InvalidInput(format!(
            "{program} does not exist or is not executable"
        )));
    }
    let path_str = path_var.unwrap_or("");
    for dir in path_str.split(':').filter(|s| !s.is_empty()) {
        let candidate = Path::new(dir).join(program);
        if is_executable_file_unix(&candidate) {
            return Ok(candidate);
        }
    }
    Err(CoreError::InvalidInput(format!(
        "{program} is not on PATH: give the receiver with its full path"
    )))
}

#[cfg(any(windows, test))]
fn windows_pathext_candidates(program: &str, pathext: &str) -> Vec<String> {
    let mut out = vec![program.to_string()];
    let has_ext = Path::new(program).extension().is_some();
    if !has_ext {
        for ext in pathext.split(';').filter(|s| !s.is_empty()) {
            out.push(format!("{program}{ext}"));
        }
    }
    out
}

#[cfg(any(windows, test))]
fn resolve_executable_windows_with_env(
    program: &str,
    path_var: Option<&str>,
    pathext_var: Option<&str>,
) -> Result<PathBuf, CoreError> {
    if program.is_empty() {
        return Err(CoreError::InvalidInput(
            "receiver executable must not be empty".into(),
        ));
    }
    let pathext = pathext_var
        .filter(|s| !s.is_empty())
        .unwrap_or(".COM;.EXE;.BAT;.CMD");

    if program.contains('\\') || program.contains('/') || program.contains(':') {
        for cand in windows_pathext_candidates(program, pathext) {
            let p = PathBuf::from(&cand);
            if p.is_file() {
                return Ok(p);
            }
        }
        return Err(CoreError::InvalidInput(format!(
            "{program} does not exist or is not a file"
        )));
    }

    let path_str = path_var.unwrap_or("");
    for dir in path_str.split(';').filter(|s| !s.is_empty()) {
        for cand in windows_pathext_candidates(program, pathext) {
            let p = Path::new(dir).join(&cand);
            if p.is_file() {
                return Ok(p);
            }
        }
    }

    Err(CoreError::InvalidInput(format!(
        "{program} is not on PATH: give the receiver with its full path"
    )))
}

/// Resolve `program` using the active platform's `PATH` (and `PATHEXT` on Windows).
pub fn resolve_executable(program: &str) -> Result<PathBuf, CoreError> {
    let path_var = env::var("PATH").ok();
    #[cfg(windows)]
    {
        let pathext_var = env::var("PATHEXT").ok();
        resolve_executable_windows_with_env(
            program,
            path_var.as_deref(),
            pathext_var.as_deref(),
        )
    }
    #[cfg(not(windows))]
    {
        resolve_executable_unix_with_path(program, path_var.as_deref())
    }
}

/// Format a receiver argument vector as a readable display command string.
pub fn format_receiver_argv(argv: &[String]) -> String {
    let mut out = String::new();
    for (idx, arg) in argv.iter().enumerate() {
        if idx > 0 {
            out.push(' ');
        }
        let needs_quotes = arg.is_empty()
            || arg
                .chars()
                .any(|c| c.is_whitespace() || c == '"' || c == '\'');
        if !needs_quotes {
            out.push_str(arg);
            continue;
        }
        out.push('"');
        let mut pending_slashes = 0usize;
        for ch in arg.chars() {
            match ch {
                '\\' => pending_slashes += 1,
                '"' => {
                    for _ in 0..(pending_slashes * 2 + 1) {
                        out.push('\\');
                    }
                    pending_slashes = 0;
                    out.push('"');
                }
                other => {
                    for _ in 0..pending_slashes {
                        out.push('\\');
                    }
                    pending_slashes = 0;
                    out.push(other);
                }
            }
        }
        for _ in 0..(pending_slashes * 2) {
            out.push('\\');
        }
        out.push('"');
    }
    out
}

/// Validate receiver `argv` before prompting for a PIN.
pub fn validate_receiver_argv(argv: &[String]) -> Result<(), CoreError> {
    if let Some(program) = argv.first() {
        resolve_executable(program)?;
    }
    Ok(())
}

struct StreamSink<'a, F> {
    callback: &'a mut F,
    remaining_bytes: usize,
    truncated_emitted: bool,
}

fn drain_pipe_stream<R, F>(
    mut reader: R,
    entry: &str,
    target: &str,
    stream: OutputStream,
    sink: &Mutex<StreamSink<'_, F>>,
) where
    R: Read,
    F: FnMut(DeliveryEvent),
{
    let mut buf = Zeroizing::new([0u8; 4096]);
    loop {
        match reader.read(&mut buf[..]) {
            Ok(0) => break,
            Ok(n) => {
                let mut guard = sink.lock().unwrap_or_else(|e| e.into_inner());
                if guard.remaining_bytes > 0 {
                    let take = n.min(guard.remaining_bytes);
                    guard.remaining_bytes -= take;
                    let data = Zeroizing::new(buf[..take].to_vec());
                    (guard.callback)(DeliveryEvent::Output(DeliveryOutputChunk {
                        entry: entry.to_string(),
                        target: target.to_string(),
                        stream,
                        data,
                    }));
                    if take < n && !guard.truncated_emitted {
                        guard.truncated_emitted = true;
                        (guard.callback)(DeliveryEvent::OutputTruncated {
                            entry: entry.to_string(),
                            target: target.to_string(),
                        });
                    }
                } else if !guard.truncated_emitted {
                    guard.truncated_emitted = true;
                    (guard.callback)(DeliveryEvent::OutputTruncated {
                        entry: entry.to_string(),
                        target: target.to_string(),
                    });
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
}

/// Deliver secret bytes to `argv[0]` over `stdin` with explicit window and output options.
pub fn deliver_secret_with_options<F>(
    entry_name: &str,
    target: &str,
    argv: &[String],
    secret: &SecretBytes,
    options: DeliveryOptions,
    on_event: &mut F,
) -> Result<(), CoreError>
where
    F: FnMut(DeliveryEvent) + Send,
{
    if argv.is_empty() {
        return Ok(());
    }

    on_event(DeliveryEvent::Started {
        entry: entry_name.to_string(),
        target: target.to_string(),
    });

    let error_entry = if target.is_empty() {
        entry_name.to_string()
    } else {
        format!("{entry_name} ({target})")
    };

    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]).stdin(Stdio::piped());
    if options.no_window {
        configure_no_window(&mut cmd);
    }
    if options.capture_output {
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    }

    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(_) => {
            let err = CoreError::ReceiverFailed {
                entry: error_entry,
                code: None,
            };
            on_event(DeliveryEvent::Finished {
                entry: entry_name.to_string(),
                target: target.to_string(),
                result: Err(err.clone()),
            });
            return Err(err);
        }
    };

    let write_res = if options.capture_output {
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let stdin = child.stdin.take();
        let sink = Mutex::new(StreamSink {
            callback: on_event,
            remaining_bytes: options.max_output_bytes,
            truncated_emitted: false,
        });
        std::thread::scope(|scope| {
            let stdout_handle = stdout.map(|out| {
                scope.spawn(|| {
                    drain_pipe_stream(out, entry_name, target, OutputStream::Stdout, &sink);
                })
            });
            let stderr_handle = stderr.map(|err| {
                scope.spawn(|| {
                    drain_pipe_stream(err, entry_name, target, OutputStream::Stderr, &sink);
                })
            });
            let res = if let Some(mut stdin_pipe) = stdin {
                let r = stdin_pipe.write_all(secret.as_bytes());
                let _ = stdin_pipe.flush();
                drop(stdin_pipe);
                r
            } else {
                Ok(())
            };
            if let Some(h) = stdout_handle {
                let _ = h.join();
            }
            if let Some(h) = stderr_handle {
                let _ = h.join();
            }
            res
        })
    } else if let Some(mut stdin) = child.stdin.take() {
        let r = stdin.write_all(secret.as_bytes());
        let _ = stdin.flush();
        r
    } else {
        Ok(())
    };

    let result = match child.wait() {
        Ok(status) if status.success() && write_res.is_ok() => Ok(()),
        Ok(status) => Err(CoreError::ReceiverFailed {
            entry: error_entry,
            code: status.code(),
        }),
        Err(_) => Err(CoreError::ReceiverFailed {
            entry: error_entry,
            code: None,
        }),
    };

    on_event(DeliveryEvent::Finished {
        entry: entry_name.to_string(),
        target: target.to_string(),
        result: result.clone(),
    });
    result
}

/// Deliver secret bytes directly to `argv[0]` over `stdin` without a shell.
pub fn deliver_secret(
    entry_name: &str,
    argv: &[String],
    secret: &SecretBytes,
) -> Result<(), CoreError> {
    deliver_secret_with_options(
        entry_name,
        "",
        argv,
        secret,
        DeliveryOptions::cli(),
        &mut |_| {},
    )
}

/// Delivery outcome for one receiver target.
#[derive(Debug)]
pub struct ReceiverDeliveryResult {
    pub target: String,
    pub result: Result<(), CoreError>,
}

/// Filter receivers by optional target names and tag names (entry tags union receiver tags).
pub fn filter_receivers<'a>(
    receivers: &'a [ReceiverSpec],
    entry_tags: &[String],
    targets: &[String],
    tags: &[String],
) -> Vec<&'a ReceiverSpec> {
    receivers
        .iter()
        .filter(|recv| {
            let target_ok = targets.is_empty() || targets.iter().any(|t| t == &recv.target);
            let tag_ok = tags.is_empty()
                || tags.iter().any(|tag| {
                    entry_tags.iter().any(|et| et == tag)
                        || recv.tags.iter().any(|rt| rt == tag)
                });
            target_ok && tag_ok
        })
        .collect()
}

/// Deliver `secret` to every receiver in `receivers` using `options`, continuing after failures.
pub fn deliver_to_receivers_with_options<F>(
    entry_name: &str,
    receivers: &[ReceiverSpec],
    secret: &SecretBytes,
    options: DeliveryOptions,
    on_event: &mut F,
) -> Vec<ReceiverDeliveryResult>
where
    F: FnMut(DeliveryEvent) + Send,
{
    receivers
        .iter()
        .map(|recv| {
            let result = deliver_secret_with_options(
                entry_name,
                &recv.target,
                &recv.argv,
                secret,
                options,
                on_event,
            );
            ReceiverDeliveryResult {
                target: recv.target.clone(),
                result,
            }
        })
        .collect()
}

/// Deliver `secret` to every receiver in `receivers`, continuing after failures.
pub fn deliver_to_receivers(
    entry_name: &str,
    receivers: &[ReceiverSpec],
    secret: &SecretBytes,
) -> Vec<ReceiverDeliveryResult> {
    deliver_to_receivers_with_options(
        entry_name,
        receivers,
        secret,
        DeliveryOptions::cli(),
        &mut |_| {},
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ExitCode;

    #[test]
    fn unix_tokenizer_handles_quotes_escapes_and_errors() {
        assert!(tokenize_receiver_unix("").unwrap().is_empty());
        assert!(tokenize_receiver_unix("   \t ").unwrap().is_empty());
        assert_eq!(
            tokenize_receiver_unix("docker exec -i \"my container\" sh -c 'cat'")
                .unwrap(),
            vec!["docker", "exec", "-i", "my container", "sh", "-c", "cat"]
        );
        assert_eq!(
            tokenize_receiver_unix(r#"/opt/my\ app/bin --flag="a\"b""#).unwrap(),
            vec!["/opt/my app/bin", r#"--flag=a"b"#]
        );
        assert_eq!(
            tokenize_receiver_unix("'unclosed").unwrap_err().exit_code(),
            ExitCode::Usage
        );
        assert_eq!(
            tokenize_receiver_unix("\"unclosed").unwrap_err().exit_code(),
            ExitCode::Usage
        );
        assert_eq!(
            tokenize_receiver_unix(r"trailing\").unwrap_err().exit_code(),
            ExitCode::Usage
        );
    }

    #[test]
    fn windows_tokenizer_preserves_backslashes_and_handles_quotes() {
        assert!(tokenize_receiver_windows("  \t ").unwrap().is_empty());
        assert_eq!(
            tokenize_receiver_windows(
                r#""C:\Program Files\Docker\docker.exe" exec -i "a\"b" C:\tools\run.exe"#
            )
            .unwrap(),
            vec![
                r"C:\Program Files\Docker\docker.exe",
                "exec",
                "-i",
                r#"a"b"#,
                r"C:\tools\run.exe",
            ]
        );
        assert_eq!(
            tokenize_receiver_windows(r#""C:\dir\\""#).unwrap(),
            vec![r"C:\dir\"]
        );
        assert_eq!(
            tokenize_receiver_windows(r#""unclosed"#)
                .unwrap_err()
                .exit_code(),
            ExitCode::Usage
        );
    }

    #[test]
    fn pathext_resolution_on_temp_files() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("pv-deliv-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let tool_cmd = dir.join("mytool.CMD");
        fs::write(&tool_cmd, b"@echo off\r\n").unwrap();

        let resolved = resolve_executable_windows_with_env(
            "mytool",
            Some(dir.to_str().unwrap()),
            Some(".EXE;.CMD"),
        )
        .unwrap();
        assert_eq!(resolved, tool_cmd);

        assert!(resolve_executable_windows_with_env(
            "missingtool",
            Some(dir.to_str().unwrap()),
            Some(".EXE;.CMD"),
        )
        .is_err());

        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn unix_resolve_and_deliver_secret_via_stdin() {
        use std::os::unix::fs::PermissionsExt;
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("pv-deliv-u-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let out_file = dir.join("captured.bin");
        let script = dir.join("recv.sh");
        fs::write(
            &script,
            format!("#!/bin/sh\ncat > \"{}\"\n", out_file.display()),
        )
        .unwrap();
        let mut perms = fs::metadata(&script).unwrap().permissions();
        perms.set_mode(0o700);
        fs::set_permissions(&script, perms).unwrap();

        let resolved = resolve_executable_unix_with_path("recv.sh", Some(dir.to_str().unwrap())).unwrap();
        assert_eq!(resolved, script);

        let secret = SecretBytes::new(b"secret-payload\nline2".to_vec()).unwrap();
        deliver_secret("demo", &[script.to_string_lossy().into_owned()], &secret).unwrap();
        assert_eq!(fs::read(&out_file).unwrap(), b"secret-payload\nline2");

        // Failing receiver exits non-zero -> ReceiverFailed (exit 1).
        let fail_script = dir.join("fail.sh");
        fs::write(&fail_script, "#!/bin/sh\nexit 42\n").unwrap();
        let mut fperms = fs::metadata(&fail_script).unwrap().permissions();
        fperms.set_mode(0o700);
        fs::set_permissions(&fail_script, fperms).unwrap();

        let err = deliver_secret(
            "demo",
            &[fail_script.to_string_lossy().into_owned()],
            &secret,
        )
        .unwrap_err();
        assert_eq!(err.exit_code(), ExitCode::ExecutionOrIo);

        let _ = fs::remove_dir_all(dir);
    }
}
