use std::fs;
use std::path::{Path, PathBuf};

use pin_vault_core::{CoreError, CoreErrorKind};
use pin_vault_gui::errors::friendly_error_message;

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn strip_line_comment(line: &str) -> &str {
    let mut in_str = false;
    let mut escaped = false;
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_str = false;
            }
        } else if b == b'"' {
            in_str = true;
        } else if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            return &line[..i];
        }
        i += 1;
    }
    line
}

fn non_test_code_lines(src: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    for (idx, raw_line) in src.lines().enumerate() {
        if raw_line.trim() == "#[cfg(test)]" {
            break;
        }
        out.push((idx + 1, strip_line_comment(raw_line)));
    }
    out
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_rs_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

#[test]
fn output_model_is_leaf_module_with_output_line_and_filter() {
    let root = crate_dir();
    let path = root.join("src").join("output_model.rs");
    assert!(
        path.exists(),
        "expected leaf module to exist: {}",
        path.display()
    );

    let src = fs::read_to_string(&path).expect("read src/output_model.rs");
    assert!(
        src.contains("pub struct OutputLine"),
        "src/output_model.rs must define `pub struct OutputLine`"
    );
    assert!(
        src.contains("pub enum OutputFilter"),
        "src/output_model.rs must define `pub enum OutputFilter`"
    );

    let forbidden = ["crate::kit::", "crate::screens::", "crate::app::"];
    let mut violations = Vec::new();
    for (line_no, code) in non_test_code_lines(&src) {
        for needle in forbidden {
            if code.contains(needle) {
                violations.push(format!("src/output_model.rs:{line_no}: forbidden `{needle}`"));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "output_model.rs must remain a leaf module:\n{}",
        violations.join("\n")
    );

    let lib_src = fs::read_to_string(root.join("src").join("lib.rs")).expect("read src/lib.rs");
    assert!(
        lib_src.contains("pub mod output_model;"),
        "src/lib.rs must export `pub mod output_model;`"
    );
}

#[test]
fn layout_report_is_leaf_module_with_frame_layout_report() {
    let root = crate_dir();
    let path = root.join("src").join("layout_report.rs");
    assert!(
        path.exists(),
        "expected leaf module to exist: {}",
        path.display()
    );

    let src = fs::read_to_string(&path).expect("read src/layout_report.rs");
    assert!(
        src.contains("pub struct FrameLayoutReport"),
        "src/layout_report.rs must define `pub struct FrameLayoutReport`"
    );

    let forbidden = ["crate::screens::", "crate::app::"];
    let mut violations = Vec::new();
    for (line_no, code) in non_test_code_lines(&src) {
        for needle in forbidden {
            if code.contains(needle) {
                violations.push(format!(
                    "src/layout_report.rs:{line_no}: forbidden `{needle}`"
                ));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "layout_report.rs must remain a leaf module:\n{}",
        violations.join("\n")
    );

    let lib_src = fs::read_to_string(root.join("src").join("lib.rs")).expect("read src/lib.rs");
    assert!(
        lib_src.contains("pub mod layout_report;"),
        "src/lib.rs must export `pub mod layout_report;`"
    );
}

#[test]
fn worker_does_not_import_kit() {
    let path = crate_dir().join("src").join("worker.rs");
    let src = fs::read_to_string(&path).expect("read src/worker.rs");
    let mut violations = Vec::new();
    for (line_no, code) in non_test_code_lines(&src) {
        if code.contains("crate::kit::") {
            violations.push(format!(
                "src/worker.rs:{line_no}: worker must not import `crate::kit::`"
            ));
        }
    }
    assert!(
        violations.is_empty(),
        "worker.rs layer violation:\n{}",
        violations.join("\n")
    );
}

#[test]
fn screens_do_not_import_app_or_call_launch_updater() {
    let root = crate_dir();
    let screens_dir = root.join("src").join("screens");
    let mut screen_files = Vec::new();
    collect_rs_files(&screens_dir, &mut screen_files);
    screen_files.sort();
    assert!(
        !screen_files.is_empty(),
        "expected screen files under {}",
        screens_dir.display()
    );

    let forbidden = [
        ("crate::app::", "screens must not import `crate::app::`"),
        (
            "update_check::launch_updater",
            "screens must not call `update_check::launch_updater` directly",
        ),
        (
            "launch_updater",
            "screens must not reference or call `launch_updater` directly",
        ),
    ];

    let mut violations = Vec::new();
    for path in screen_files {
        let rel = path.strip_prefix(&root).unwrap_or(&path);
        let src = fs::read_to_string(&path).expect("read screen file");
        for (line_no, code) in non_test_code_lines(&src) {
            for (needle, reason) in forbidden {
                if code.contains(needle) {
                    violations.push(format!("{}:{line_no}: {reason}", rel.display()));
                }
            }
        }
    }
    assert!(
        violations.is_empty(),
        "screen boundary violations:\n{}",
        violations.join("\n")
    );
}

#[test]
fn update_check_uses_core_configure_no_window_without_duplicate_const() {
    let path = crate_dir().join("src").join("update_check.rs");
    let src = fs::read_to_string(&path).expect("read src/update_check.rs");

    let mut has_core_process = false;
    let mut has_configure_no_window = false;
    let mut duplicate_const_lines = Vec::new();

    for (line_no, code) in non_test_code_lines(&src) {
        if code.contains("pin_vault_core::process") {
            has_core_process = true;
        }
        if code.contains("configure_no_window") {
            has_configure_no_window = true;
        }
        if code.contains("CREATE_NO_WINDOW") {
            duplicate_const_lines.push(line_no);
        }
    }

    assert!(
        has_core_process && has_configure_no_window,
        "src/update_check.rs must use `pin_vault_core::process::configure_no_window`"
    );
    assert!(
        duplicate_const_lines.is_empty(),
        "src/update_check.rs must not duplicate `CREATE_NO_WINDOW` (lines: {duplicate_const_lines:?})"
    );
}

#[test]
fn errors_maps_via_core_error_kind_without_substring_matching() {
    let path = crate_dir().join("src").join("errors.rs");
    let src = fs::read_to_string(&path).expect("read src/errors.rs");

    let mut has_kind_call = false;
    let mut has_core_error_kind = false;
    let mut substring_violations = Vec::new();

    for (line_no, code) in non_test_code_lines(&src) {
        if code.contains(".kind()") {
            has_kind_call = true;
        }
        if code.contains("CoreErrorKind") {
            has_core_error_kind = true;
        }
        if code.contains(".contains(") {
            substring_violations.push(format!(
                "src/errors.rs:{line_no}: forbidden `.contains(` substring matching"
            ));
        }
        if code.contains("err.to_string()") {
            substring_violations.push(format!(
                "src/errors.rs:{line_no}: forbidden `err.to_string()` inspection"
            ));
        }
    }

    assert!(
        has_kind_call,
        "src/errors.rs must dispatch on `CoreError::kind()`"
    );
    assert!(
        has_core_error_kind,
        "src/errors.rs must match on `CoreErrorKind`"
    );
    assert!(
        substring_violations.is_empty(),
        "src/errors.rs must not use substring matching:\n{}",
        substring_violations.join("\n")
    );
}

#[test]
fn friendly_error_message_handles_all_core_error_kinds() {
    let samples = [
        (
            CoreErrorKind::InvalidInput,
            CoreError::InvalidInput("bad input".into()),
        ),
        (
            CoreErrorKind::NotFound,
            CoreError::NotFound("entry missing".into()),
        ),
        (
            CoreErrorKind::OuterLayer,
            CoreError::OuterLayer("outer layer failed".into()),
        ),
        (
            CoreErrorKind::AuthFailed,
            CoreError::AuthFailed("bad tag".into()),
        ),
        (CoreErrorKind::Io, CoreError::Io("disk full".into())),
        (
            CoreErrorKind::ReceiverFailed,
            CoreError::ReceiverFailed {
                entry: "api-key".into(),
                code: Some(127),
            },
        ),
        (
            CoreErrorKind::ReferentialIntegrity,
            CoreError::ReferentialIntegrity {
                secret_key: "token".into(),
                affected_receivers: vec!["deploy".into()],
            },
        ),
        (
            CoreErrorKind::ReceiverTimedOut,
            CoreError::ReceiverTimedOut {
                entry: "api-key".into(),
                timeout_secs: 60,
            },
        ),
    ];

    for (expected_kind, err) in samples {
        assert_eq!(err.kind(), expected_kind);
        let msg = friendly_error_message(&err);
        assert!(
            !msg.trim().is_empty(),
            "friendly_error_message returned empty text for {expected_kind:?}"
        );
    }

    let ref_msg = friendly_error_message(&CoreError::ReferentialIntegrity {
        secret_key: "token".into(),
        affected_receivers: vec!["deploy".into()],
    });
    assert!(
        ref_msg.contains("token"),
        "referential integrity message should name the secret key: {ref_msg}"
    );

    let timeout_msg = friendly_error_message(&CoreError::ReceiverTimedOut {
        entry: "api-key".into(),
        timeout_secs: 60,
    });
    assert!(
        timeout_msg.contains("60"),
        "timeout message should include timeout seconds: {timeout_msg}"
    );
}
