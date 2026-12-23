use std::env;
#[cfg(any(unix, test))]
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::error::CoreError;

/// Windows process creation flag `CREATE_NO_WINDOW` (`0x0800_0000`).
pub const WINDOWS_CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Suppress console window creation on Windows; no-op on other platforms.
#[allow(unused_variables)]
pub fn configure_no_window(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(WINDOWS_CREATE_NO_WINDOW);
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
pub(crate) fn resolve_executable_unix_with_path(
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
pub(crate) fn resolve_executable_windows_with_env(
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

