use std::collections::BTreeMap;
#[cfg(test)]
use std::fs;
use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use std::{fmt, thread};

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine as _;
use zeroize::Zeroizing;

use crate::error::CoreError;
use crate::memory::{ReceiverSpec, SecretBytes};
use crate::meta::{DeliveryPayloadMode, SecretBinding};
use crate::model::DecryptedRecord;
#[cfg(all(test, unix))]
use crate::process::resolve_executable_unix_with_path;
#[cfg(test)]
use crate::process::resolve_executable_windows_with_env;
pub use crate::process::{
    configure_no_window, format_receiver_argv, resolve_executable, tokenize_receiver,
    tokenize_receiver_unix, tokenize_receiver_windows, WINDOWS_CREATE_NO_WINDOW,
};

/// Default maximum captured `stdout` + `stderr` bytes per receiver in GUI mode.
pub const DEFAULT_MAX_OUTPUT_BYTES: usize = 256 * 1024;
const DEFAULT_GUI_TIMEOUT: Duration = Duration::from_secs(60);
const POLL_SLICE: Duration = Duration::from_millis(20);
const DRAIN_GRACE: Duration = Duration::from_millis(100);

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
    pub no_window: bool,
    pub capture_output: bool,
    pub timeout: Option<Duration>,
    pub max_output_bytes: usize,
}

impl DeliveryOptions {
    /// Inherit terminal `stdout`/`stderr` without timeout (default CLI mode).
    pub const fn cli() -> Self {
        Self { no_window: false, capture_output: false, timeout: None, max_output_bytes: DEFAULT_MAX_OUTPUT_BYTES }
    }
    /// Suppress Windows console windows, stream bounded output, and enforce a 60s timeout.
    pub const fn gui() -> Self {
        Self { no_window: true, capture_output: true, timeout: Some(DEFAULT_GUI_TIMEOUT), max_output_bytes: DEFAULT_MAX_OUTPUT_BYTES }
    }
}

impl Default for DeliveryOptions {
    fn default() -> Self {
        Self::cli()
    }
}

/// Reason a delivery plan skips spawning child processes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    NoExecutableReceivers,
}

/// Filters used to select receivers for an entry delivery plan.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeliveryFilter {
    pub targets: Vec<String>,
    pub tags: Vec<String>,
    pub secrets: Vec<String>,
}

/// One resolved receiver target inside a [`DeliveryPlan`].
pub struct PlannedTarget {
    pub target: String,
    pub argv: Vec<String>,
    pub secret_keys: Vec<String>,
    pub payload_mode: DeliveryPayloadMode,
    secrets: Vec<(String, Zeroizing<Vec<u8>>)>,
}

impl PlannedTarget {
    /// Encode the bound secret payload using the resolved delivery payload mode.
    pub fn encode_payload(&self, entry: &str) -> Zeroizing<Vec<u8>> {
        match self.payload_mode {
            DeliveryPayloadMode::JsonBundleV1 => {
                encode_json_bundle_v1(entry, &self.target, &self.secrets)
            }
            DeliveryPayloadMode::Raw | DeliveryPayloadMode::Auto => self
                .secrets
                .first()
                .map(|(_, b)| Zeroizing::new(b.to_vec()))
                .unwrap_or_else(|| Zeroizing::new(Vec::new())),
        }
    }
}

impl fmt::Debug for PlannedTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PlannedTarget")
            .field("target", &self.target)
            .field("secret_keys", &self.secret_keys)
            .field("payload_mode", &self.payload_mode)
            .finish_non_exhaustive()
    }
}

/// Planned delivery for one decrypted vault entry.
#[derive(Debug)]
pub struct DeliveryPlan {
    pub entry: String,
    pub targets: Vec<PlannedTarget>,
    pub skip_reason: Option<SkipReason>,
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
        secret_count: usize,
        payload_mode: DeliveryPayloadMode,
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
    pub fn entry(&self) -> &str {
        match self {
            Self::Started { entry, .. } | Self::OutputTruncated { entry, .. } | Self::Finished { entry, .. } => entry,
            Self::Output(chunk) => &chunk.entry,
        }
    }
    pub fn target(&self) -> &str {
        match self {
            Self::Started { target, .. } | Self::OutputTruncated { target, .. } | Self::Finished { target, .. } => target,
            Self::Output(chunk) => &chunk.target,
        }
    }
    pub fn label(&self) -> String {
        format_delivery_label(self.entry(), self.target())
    }
}

/// Validate receiver `argv` before prompting for a PIN.
pub fn validate_receiver_argv(argv: &[String]) -> Result<(), CoreError> {
    if let Some(program) = argv.first() {
        resolve_executable(program)?;
    }
    Ok(())
}

/// Build a delivery plan for one decrypted entry without spawning processes.
pub fn plan_entry_delivery(
    entry_name: &str,
    entry_tags: &[String],
    secret_tags_by_key: &BTreeMap<String, Vec<String>>,
    record: &DecryptedRecord,
    filter: &DeliveryFilter,
) -> Result<DeliveryPlan, CoreError> {
    let not_found = || CoreError::NotFound(format!("no executable receiver matched target filter for {entry_name}"));
    if record.receivers.is_empty() {
        return if filter.targets.is_empty() {
            Ok(DeliveryPlan { entry: entry_name.to_string(), targets: Vec::new(), skip_reason: Some(SkipReason::NoExecutableReceivers) })
        } else {
            Err(not_found())
        };
    }

    let mut targets = Vec::new();
    for recv in &record.receivers {
        let bound: BTreeMap<&str, &[u8]> = record.secrets.iter().filter(|item| match &recv.binding {
            SecretBinding::All => true,
            SecretBinding::Keys(keys) => keys.iter().any(|k| k == &item.key),
        }).map(|item| (item.key.as_str(), item.value.as_bytes())).collect();

        let target_ok = filter.targets.is_empty() || filter.targets.iter().any(|t| t == &recv.target);
        let secret_ok = filter.secrets.is_empty() || filter.secrets.iter().any(|sk| bound.contains_key(sk.as_str()));
        let tag_ok = filter.tags.is_empty() || filter.tags.iter().any(|tag| {
            entry_tags.iter().any(|et| et == tag)
                || recv.tags.iter().any(|rt| rt == tag)
                || bound.keys().any(|bk| secret_tags_by_key.get(*bk).is_some_and(|st| st.iter().any(|t| t == tag)))
        });
        if !(target_ok && secret_ok && tag_ok) {
            continue;
        }
        let payload_mode = match recv.payload_mode {
            DeliveryPayloadMode::Auto if bound.len() <= 1 => DeliveryPayloadMode::Raw,
            DeliveryPayloadMode::Auto => DeliveryPayloadMode::JsonBundleV1,
            DeliveryPayloadMode::Raw if bound.len() > 1 => {
                return Err(CoreError::InvalidInput(format!(
                    "raw payload mode supports at most 1 secret for {entry_name}"
                )));
            }
            explicit => explicit,
        };
        targets.push(PlannedTarget {
            target: recv.target.clone(),
            argv: recv.argv.clone(),
            secret_keys: bound.keys().map(|k| (*k).to_string()).collect(),
            payload_mode,
            secrets: bound.into_iter().map(|(k, v)| (k.to_string(), Zeroizing::new(v.to_vec()))).collect(),
        });
    }
    if !filter.targets.is_empty() && targets.is_empty() {
        return Err(not_found());
    }
    Ok(DeliveryPlan { entry: entry_name.to_string(), targets, skip_reason: None })
}

fn write_json_str(out: &mut Vec<u8>, s: &str) {
    out.push(b'"');
    for ch in s.chars() {
        match ch {
            '"' => out.extend_from_slice(br#"\""#),
            '\\' => out.extend_from_slice(br#"\\"#),
            '\x08' => out.extend_from_slice(br#"\b"#),
            '\x0c' => out.extend_from_slice(br#"\f"#),
            '\n' => out.extend_from_slice(br#"\n"#),
            '\r' => out.extend_from_slice(br#"\r"#),
            '\t' => out.extend_from_slice(br#"\t"#),
            c if (c as u32) < 0x20 => out.extend_from_slice(format!("\\u{:04x}", c as u32).as_bytes()),
            c => { let mut buf = [0u8; 4]; out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes()); }
        }
    }
    out.push(b'"');
}

fn encode_json_bundle_v1(entry: &str, target: &str, secrets: &[(String, Zeroizing<Vec<u8>>)]) -> Zeroizing<Vec<u8>> {
    let mut out = Zeroizing::new(Vec::with_capacity(128));
    out.extend_from_slice(br#"{"schema":1,"entry":"#);
    write_json_str(&mut out, entry);
    out.extend_from_slice(br#","target":"#);
    write_json_str(&mut out, target);
    out.extend_from_slice(br#","secrets":{"#);
    let mut b64 = Zeroizing::new(String::new());
    for (idx, (key, value)) in secrets.iter().enumerate() {
        if idx > 0 { out.push(b','); }
        write_json_str(&mut out, key);
        out.extend_from_slice(br#":{"encoding":"#);
        if let Ok(text) = std::str::from_utf8(value.as_slice()) {
            out.extend_from_slice(br#""utf8","value":"#);
            write_json_str(&mut out, text);
        } else {
            out.extend_from_slice(br#""base64","value":""#);
            b64.clear();
            BASE64_STANDARD.encode_string(value.as_slice(), &mut b64);
            out.extend_from_slice(b64.as_bytes());
            out.push(b'"');
        }
        out.push(b'}');
    }
    out.extend_from_slice(b"}}");
    out
}

enum PipeMsg { Chunk(OutputStream, Zeroizing<Vec<u8>>), Done }

fn spawn_pipe_reader<R: Read + Send + 'static>(mut reader: R, stream: OutputStream, tx: mpsc::Sender<PipeMsg>) {
    thread::spawn(move || {
        let mut buf = Zeroizing::new([0u8; 4096]);
        loop {
            match reader.read(&mut buf[..]) {
                Ok(0) => break,
                Ok(n) if tx.send(PipeMsg::Chunk(stream, Zeroizing::new(buf[..n].to_vec()))).is_err() => break,
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        let _ = tx.send(PipeMsg::Done);
    });
}

struct OutputBudget<'a, F> { callback: &'a mut F, entry: &'a str, target: &'a str, remaining: usize, truncated: bool }

impl<F: FnMut(DeliveryEvent)> OutputBudget<'_, F> {
    fn push(&mut self, stream: OutputStream, data: Zeroizing<Vec<u8>>) {
        let len = data.len();
        if self.remaining > 0 {
            let take = len.min(self.remaining);
            self.remaining -= take;
            let chunk = if take == len { data } else { Zeroizing::new(data[..take].to_vec()) };
            (self.callback)(DeliveryEvent::Output(DeliveryOutputChunk { entry: self.entry.to_string(), target: self.target.to_string(), stream, data: chunk }));
            if take < len { self.emit_truncated(); }
        } else {
            self.emit_truncated();
        }
    }
    fn emit_truncated(&mut self) {
        if !self.truncated {
            self.truncated = true;
            (self.callback)(DeliveryEvent::OutputTruncated { entry: self.entry.to_string(), target: self.target.to_string() });
        }
    }
}

#[cfg(unix)]
fn prepare_process_tree(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;
    cmd.process_group(0);
}
#[cfg(unix)]
fn kill_process_tree(child: &mut Child) {
    let pid = child.id() as i32;
    if pid > 0 { unsafe { let _ = libc::kill(-pid, libc::SIGKILL); } }
    let _ = child.kill();
}
#[cfg(not(unix))]
fn prepare_process_tree(_cmd: &mut Command) {}
#[cfg(not(unix))]
fn kill_process_tree(child: &mut Child) { let _ = child.kill(); }

#[cfg(windows)]
mod win_job {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;
    use std::process::Child;
    #[repr(C)]
    struct BasicLimitInfo { _t1: i64, _t2: i64, limit_flags: u32, _min: usize, _max: usize, _act: u32, _aff: usize, _pri: u32, _sch: u32 }
    #[repr(C)]
    struct IoCounters { _c: [u64; 6] }
    #[repr(C)]
    struct ExtendedLimitInfo { basic: BasicLimitInfo, _io: IoCounters, _pm: usize, _jm: usize, _ppm: usize, _pjm: usize }
    extern "system" {
        fn CreateJobObjectW(attrs: *const c_void, name: *const u16) -> *mut c_void;
        fn SetInformationJobObject(job: *mut c_void, class: u32, info: *const c_void, len: u32) -> i32;
        fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
        fn TerminateJobObject(job: *mut c_void, exit_code: u32) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }
    pub struct JobHandle(*mut c_void);
    impl JobHandle {
        pub fn attach(child: &Child) -> Option<Self> {
            unsafe {
                let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if job.is_null() { return None; }
                let mut info: ExtendedLimitInfo = std::mem::zeroed();
                info.basic.limit_flags = 0x2000; // JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
                if SetInformationJobObject(job, 9, (&info as *const ExtendedLimitInfo).cast(), std::mem::size_of::<ExtendedLimitInfo>() as u32) == 0
                    || AssignProcessToJobObject(job, child.as_raw_handle()) == 0
                {
                    CloseHandle(job);
                    return None;
                }
                Some(Self(job))
            }
        }
        pub fn terminate(&self) { unsafe { let _ = TerminateJobObject(self.0, 1); } }
    }
    impl Drop for JobHandle {
        fn drop(&mut self) { unsafe { let _ = CloseHandle(self.0); } }
    }
}

fn finish_status(status: std::io::Result<std::process::ExitStatus>, write_ok: bool, entry: String) -> Result<(), CoreError> {
    match status {
        Ok(st) if st.success() && write_ok => Ok(()),
        Ok(st) => Err(CoreError::ReceiverFailed { entry, code: st.code() }),
        Err(_) => Err(CoreError::ReceiverFailed { entry, code: None }),
    }
}

fn wait_for_pipe_or_sleep(
    rx: &mpsc::Receiver<PipeMsg>,
    readers: &mut usize,
    disconnected: &mut bool,
    wait: Duration,
) -> Option<PipeMsg> {
    if *disconnected {
        thread::sleep(wait);
        return None;
    }
    match rx.recv_timeout(wait) {
        Ok(PipeMsg::Done) => {
            *readers = readers.saturating_sub(1);
            if *readers == 0 { *disconnected = true; }
            None
        }
        Ok(msg) => Some(msg),
        Err(mpsc::RecvTimeoutError::Timeout) => None,
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            *readers = 0;
            *disconnected = true;
            thread::sleep(wait);
            None
        }
    }
}

#[allow(clippy::too_many_arguments)]
/// Deliver pre-encoded payload bytes to `argv[0]` over `stdin` with explicit options.
pub fn deliver_payload_with_options<F: FnMut(DeliveryEvent) + Send>(
    entry_name: &str,
    target: &str,
    argv: &[String],
    payload: Zeroizing<Vec<u8>>,
    secret_count: usize,
    payload_mode: DeliveryPayloadMode,
    options: DeliveryOptions,
    on_event: &mut F,
) -> Result<(), CoreError> {
    if argv.is_empty() { return Ok(()); }
    on_event(DeliveryEvent::Started { entry: entry_name.to_string(), target: target.to_string(), secret_count, payload_mode });
    let error_entry = if target.is_empty() { entry_name.to_string() } else { format!("{entry_name} ({target})") };

    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]).stdin(Stdio::piped());
    prepare_process_tree(&mut cmd);
    if options.no_window { configure_no_window(&mut cmd); }
    if options.capture_output { cmd.stdout(Stdio::piped()).stderr(Stdio::piped()); }

    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(_) => {
            drop(payload);
            let err = CoreError::ReceiverFailed { entry: error_entry, code: None };
            on_event(DeliveryEvent::Finished { entry: entry_name.to_string(), target: target.to_string(), result: Err(err.clone()) });
            return Err(err);
        }
    };
    #[cfg(windows)]
    let job = win_job::JobHandle::attach(&child);

    let result = if options.capture_output || options.timeout.is_some() {
        let (tx, rx) = mpsc::channel::<PipeMsg>();
        let mut readers = 0usize;
        if options.capture_output {
            if let Some(out) = child.stdout.take() { spawn_pipe_reader(out, OutputStream::Stdout, tx.clone()); readers += 1; }
            if let Some(err) = child.stderr.take() { spawn_pipe_reader(err, OutputStream::Stderr, tx.clone()); readers += 1; }
        }
        drop(tx);
        let writer_rx = child.stdin.take().map(|mut stdin| {
            let (wtx, wrx) = mpsc::channel::<std::io::Result<()>>();
            thread::spawn(move || {
                let res = stdin.write_all(&payload).and_then(|()| stdin.flush());
                drop(stdin);
                drop(payload);
                let _ = wtx.send(res);
            });
            wrx
        });
        let deadline = options.timeout.map(|d| Instant::now() + d);
        let mut budget = OutputBudget { callback: on_event, entry: entry_name, target, remaining: options.max_output_bytes, truncated: false };
        let mut timed_out = false;
        let mut disconnected = readers == 0;
        let exit_status = loop {
            match child.try_wait() {
                Ok(Some(st)) => break Ok(st),
                Ok(None) => {}
                Err(e) => break Err(e),
            }
            if deadline.is_some_and(|dl| Instant::now() >= dl) {
                timed_out = true;
                break Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "receiver timed out"));
            }
            let wait = deadline.map(|dl| dl.saturating_duration_since(Instant::now()).min(POLL_SLICE)).unwrap_or(POLL_SLICE);
            if let Some(PipeMsg::Chunk(s, d)) = wait_for_pipe_or_sleep(&rx, &mut readers, &mut disconnected, wait) {
                budget.push(s, d);
            }
        };
        if timed_out {
            #[cfg(windows)]
            if let Some(ref j) = job { j.terminate(); }
            kill_process_tree(&mut child);
            let _ = child.wait();
            while let Ok(PipeMsg::Chunk(s, d)) = rx.try_recv() { budget.push(s, d); }
            Err(CoreError::ReceiverTimedOut { entry: error_entry, timeout_secs: options.timeout.unwrap_or_default().as_secs() })
        } else {
            let drain_dl = options.timeout.map(|_| Instant::now() + DRAIN_GRACE);
            while readers > 0 {
                let wait = drain_dl.map(|dl| dl.saturating_duration_since(Instant::now())).unwrap_or(POLL_SLICE);
                if drain_dl.is_some() && wait.is_zero() { break; }
                match rx.recv_timeout(wait) {
                    Ok(PipeMsg::Chunk(s, d)) => budget.push(s, d),
                    Ok(PipeMsg::Done) => readers = readers.saturating_sub(1),
                    Err(mpsc::RecvTimeoutError::Timeout) if drain_dl.is_some() => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
            let write_ok = match writer_rx {
                Some(wrx) => matches!(wrx.recv_timeout(DRAIN_GRACE), Ok(Ok(()))),
                None => true,
            };
            finish_status(exit_status, write_ok, error_entry)
        }
    } else {
        let write_ok = child.stdin.take().map_or(true, |mut stdin| stdin.write_all(&payload).and_then(|()| stdin.flush()).is_ok());
        drop(payload);
        finish_status(child.wait(), write_ok, error_entry)
    };
    on_event(DeliveryEvent::Finished { entry: entry_name.to_string(), target: target.to_string(), result: result.clone() });
    result
}

/// Deliver every planned receiver in `plan`, continuing after individual failures.
pub fn deliver_plan<F: FnMut(DeliveryEvent) + Send>(
    plan: &DeliveryPlan,
    options: DeliveryOptions,
    on_event: &mut F,
) -> Vec<ReceiverDeliveryResult> {
    plan.targets.iter().map(|target| {
        let payload = target.encode_payload(&plan.entry);
        let result = deliver_payload_with_options(&plan.entry, &target.target, &target.argv, payload, target.secret_keys.len(), target.payload_mode, options, on_event);
        ReceiverDeliveryResult { target: target.target.clone(), result }
    }).collect()
}

/// Deliver secret bytes to `argv[0]` over `stdin` with explicit window and output options.
pub fn deliver_secret_with_options<F: FnMut(DeliveryEvent) + Send>(
    entry_name: &str, target: &str, argv: &[String], secret: &SecretBytes, options: DeliveryOptions, on_event: &mut F,
) -> Result<(), CoreError> {
    deliver_payload_with_options(entry_name, target, argv, Zeroizing::new(secret.as_bytes().to_vec()), 1, DeliveryPayloadMode::Raw, options, on_event)
}

/// Deliver secret bytes directly to `argv[0]` over `stdin` without a shell.
pub fn deliver_secret(entry_name: &str, argv: &[String], secret: &SecretBytes) -> Result<(), CoreError> {
    deliver_secret_with_options(entry_name, "", argv, secret, DeliveryOptions::cli(), &mut |_| {})
}

/// Delivery outcome for one receiver target.
#[derive(Debug)]
pub struct ReceiverDeliveryResult { pub target: String, pub result: Result<(), CoreError> }

/// Filter receivers by optional target names and tag names (entry tags union receiver tags).
pub fn filter_receivers<'a>(receivers: &'a [ReceiverSpec], entry_tags: &[String], targets: &[String], tags: &[String]) -> Vec<&'a ReceiverSpec> {
    receivers.iter().filter(|recv| {
        let target_ok = targets.is_empty() || targets.iter().any(|t| t == &recv.target);
        let tag_ok = tags.is_empty() || tags.iter().any(|tag| entry_tags.iter().any(|et| et == tag) || recv.tags.iter().any(|rt| rt == tag));
        target_ok && tag_ok
    }).collect()
}

/// Deliver `secret` to every receiver in `receivers` using `options`, continuing after failures.
pub fn deliver_to_receivers_with_options<F: FnMut(DeliveryEvent) + Send>(
    entry_name: &str, receivers: &[ReceiverSpec], secret: &SecretBytes, options: DeliveryOptions, on_event: &mut F,
) -> Vec<ReceiverDeliveryResult> {
    receivers.iter().map(|recv| {
        let result = deliver_secret_with_options(entry_name, &recv.target, &recv.argv, secret, options, on_event);
        ReceiverDeliveryResult { target: recv.target.clone(), result }
    }).collect()
}

/// Deliver `secret` to every receiver in `receivers`, continuing after failures.
pub fn deliver_to_receivers(entry_name: &str, receivers: &[ReceiverSpec], secret: &SecretBytes) -> Vec<ReceiverDeliveryResult> {
    deliver_to_receivers_with_options(entry_name, receivers, secret, DeliveryOptions::cli(), &mut |_| {})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ExitCode;

    #[test]
    fn unix_tokenizer_handles_quotes_escapes_and_errors() {
        assert!(tokenize_receiver_unix("").unwrap().is_empty());
        assert!(tokenize_receiver_unix("   \t ").unwrap().is_empty());
        assert_eq!(tokenize_receiver_unix("docker exec -i \"my container\" sh -c 'cat'").unwrap(), vec!["docker", "exec", "-i", "my container", "sh", "-c", "cat"]);
        assert_eq!(tokenize_receiver_unix(r#"/opt/my\ app/bin --flag="a\"b""#).unwrap(), vec!["/opt/my app/bin", r#"--flag=a"b"#]);
        assert_eq!(tokenize_receiver_unix("'unclosed").unwrap_err().exit_code(), ExitCode::Usage);
        assert_eq!(tokenize_receiver_unix("\"unclosed").unwrap_err().exit_code(), ExitCode::Usage);
        assert_eq!(tokenize_receiver_unix(r"trailing\").unwrap_err().exit_code(), ExitCode::Usage);
    }

    #[test]
    fn windows_tokenizer_preserves_backslashes_and_handles_quotes() {
        assert!(tokenize_receiver_windows("  \t ").unwrap().is_empty());
        assert_eq!(tokenize_receiver_windows(r#""C:\Program Files\Docker\docker.exe" exec -i "a\"b" C:\tools\run.exe"#).unwrap(), vec![r"C:\Program Files\Docker\docker.exe", "exec", "-i", r#"a"b"#, r"C:\tools\run.exe"]);
        assert_eq!(tokenize_receiver_windows(r#""C:\dir\\""#).unwrap(), vec![r"C:\dir\"]);
        assert_eq!(tokenize_receiver_windows(r#""unclosed"#).unwrap_err().exit_code(), ExitCode::Usage);
    }

    #[test]
    fn pathext_resolution_on_temp_files() {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("pv-deliv-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let tool_cmd = dir.join("mytool.CMD");
        fs::write(&tool_cmd, b"@echo off\r\n").unwrap();
        assert_eq!(resolve_executable_windows_with_env("mytool", Some(dir.to_str().unwrap()), Some(".EXE;.CMD")).unwrap(), tool_cmd);
        assert!(resolve_executable_windows_with_env("missingtool", Some(dir.to_str().unwrap()), Some(".EXE;.CMD")).is_err());
        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn unix_resolve_and_deliver_secret_via_stdin() {
        use std::os::unix::fs::PermissionsExt;
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("pv-deliv-u-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let out_file = dir.join("captured.bin");
        let script = dir.join("recv.sh");
        fs::write(&script, format!("#!/bin/sh\ncat > \"{}\"\n", out_file.display())).unwrap();
        let mut perms = fs::metadata(&script).unwrap().permissions();
        perms.set_mode(0o700);
        fs::set_permissions(&script, perms).unwrap();
        assert_eq!(resolve_executable_unix_with_path("recv.sh", Some(dir.to_str().unwrap())).unwrap(), script);
        let secret = SecretBytes::new(b"secret-payload\nline2".to_vec()).unwrap();
        deliver_secret("demo", &[script.to_string_lossy().into_owned()], &secret).unwrap();
        assert_eq!(fs::read(&out_file).unwrap(), b"secret-payload\nline2");
        let fail_script = dir.join("fail.sh");
        fs::write(&fail_script, "#!/bin/sh\nexit 42\n").unwrap();
        let mut fperms = fs::metadata(&fail_script).unwrap().permissions();
        fperms.set_mode(0o700);
        fs::set_permissions(&fail_script, fperms).unwrap();
        assert_eq!(deliver_secret("demo", &[fail_script.to_string_lossy().into_owned()], &secret).unwrap_err().exit_code(), ExitCode::ExecutionOrIo);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn plan_rejects_explicit_raw_on_multi_secret_binding() {
        let rec = DecryptedRecord {
            format: crate::meta::EntryFormat::PinVault4,
            secrets: vec![
                crate::model::SecretItem { key: "a".into(), value: SecretBytes::new(b"1".to_vec()).unwrap(), note: Zeroizing::new(String::new()) },
                crate::model::SecretItem { key: "b".into(), value: SecretBytes::new(b"2".to_vec()).unwrap(), note: Zeroizing::new(String::new()) },
            ],
            receivers: vec![crate::model::ReceiverSpec {
                target: "t".into(),
                argv: vec!["cat".into()],
                tags: vec![],
                binding: SecretBinding::All,
                payload_mode: DeliveryPayloadMode::Raw,
            }],
            note: Zeroizing::new(String::new()),
        };
        let err = plan_entry_delivery("e", &[], &BTreeMap::new(), &rec, &DeliveryFilter::default()).unwrap_err();
        assert_eq!(err.kind(), crate::error::CoreErrorKind::InvalidInput);
    }

    #[test]
    fn wait_for_pipe_or_sleep_blocks_after_disconnect_and_early_eof() {
        let wait = Duration::from_millis(40);
        let min_elapsed = Duration::from_millis(30);

        // readers == 0 (capture_output: false) sleeps instead of spinning.
        let (tx, rx) = mpsc::channel::<PipeMsg>();
        drop(tx);
        let (mut readers, mut disconnected) = (0usize, true);
        let start = Instant::now();
        assert!(wait_for_pipe_or_sleep(&rx, &mut readers, &mut disconnected, wait).is_none());
        assert!(start.elapsed() >= min_elapsed);

        // Early-EOF disconnect (capture_output: true) flips disconnected and sleeps.
        let (mut readers, mut disconnected) = (1usize, false);
        let start = Instant::now();
        assert!(wait_for_pipe_or_sleep(&rx, &mut readers, &mut disconnected, wait).is_none());
        assert!(disconnected);
        assert_eq!(readers, 0);
        assert!(start.elapsed() >= min_elapsed);
    }

    #[cfg(unix)]
    #[test]
    fn timeout_without_capture_output_completes_and_times_out_cleanly() {
        use std::os::unix::fs::PermissionsExt;
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("pv-deliv-nc-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let ok_script = dir.join("ok.sh");
        fs::write(&ok_script, "#!/bin/sh\ncat > /dev/null\n").unwrap();
        fs::set_permissions(&ok_script, fs::Permissions::from_mode(0o700)).unwrap();
        let slow_script = dir.join("slow.sh");
        fs::write(&slow_script, "#!/bin/sh\nsleep 10\n").unwrap();
        fs::set_permissions(&slow_script, fs::Permissions::from_mode(0o700)).unwrap();
        let secret = SecretBytes::new(b"val".to_vec()).unwrap();
        let opts = DeliveryOptions { no_window: true, capture_output: false, timeout: Some(Duration::from_millis(200)), max_output_bytes: DEFAULT_MAX_OUTPUT_BYTES };
        deliver_secret_with_options("e", "ok", &[ok_script.to_string_lossy().into_owned()], &secret, opts, &mut |_| {}).unwrap();
        let err = deliver_secret_with_options("e", "slow", &[slow_script.to_string_lossy().into_owned()], &secret, opts, &mut |_| {}).unwrap_err();
        assert!(matches!(err, CoreError::ReceiverTimedOut { .. }));
        let _ = fs::remove_dir_all(dir);
    }
}
