use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

const ZONE_B_FORBIDDEN_SNIPPETS: &[(&str, &str)] = &[
    ("egui::Button", "raw egui::Button is forbidden in Zone B; use kit::primitives"),
    ("ui.button(", "raw ui.button() is forbidden in Zone B; use kit::primitives"),
    ("ui.small_button(", "raw ui.small_button() is forbidden in Zone B; use kit::primitives"),
    ("egui::TextEdit", "raw egui::TextEdit is forbidden in Zone B; use kit::primitives"),
    ("ui.text_edit_singleline(", "raw text_edit_singleline() is forbidden in Zone B"),
    ("ui.text_edit_multiline(", "raw text_edit_multiline() is forbidden in Zone B"),
    ("egui::ComboBox", "raw egui::ComboBox is forbidden in Zone B"),
    ("egui::Window", "raw egui::Window is forbidden in Zone B; use kit::primitives::modal_sheet"),
    ("egui::SidePanel", "egui::SidePanel splitter is forbidden in Zone B; use modal_sheet"),
    ("egui::TopBottomPanel", "egui::TopBottomPanel is forbidden in Zone B; use kit layout"),
    ("ui.separator(", "1px ui.separator() is forbidden in Zone B; use tonal surface steps"),
    ("Color32::from_rgb", "raw Color32::from_rgb is forbidden outside Zone A0 tokens"),
    ("Color32::from_rgba", "raw Color32::from_rgba* is forbidden outside Zone A0 tokens"),
    ("Color32::from_hex", "raw Color32::from_hex is forbidden outside Zone A0 tokens"),
    ("Stroke::new(", "raw Stroke::new is forbidden in Zone B; use tonal surfaces"),
    ("crate::theme::", "legacy crate::theme is on the Kill List; use crate::kit::tokens"),
    ("crate::widgets::", "legacy crate::widgets is on the Kill List; use crate::kit::primitives"),
    ("crate::manager_ui::", "legacy crate::manager_ui is on the Kill List"),
    ("crate::dialogs_ui::", "legacy crate::dialogs_ui is on the Kill List"),
    ("crate::s3_dialogs::", "legacy crate::s3_dialogs is on the Kill List"),
    ("crate::prompts_ui::", "legacy crate::prompts_ui is on the Kill List"),
    ("section_card(", "legacy section_card is on the Kill List; use tonal_card"),
    ("receiver_builder_ui(", "legacy receiver_builder_ui is on the Kill List"),
    ("badge_pill(", "legacy badge_pill is on the Kill List; use status_badge"),
    ("\"DEMO\"", "placeholder slop DEMO is forbidden"),
    ("Encrypted on disk", "placeholder slop 'Encrypted on disk' is forbidden"),
    ("nonexistent", "placeholder /tmp/*nonexistent* path is forbidden"),
];

const ZONE_A1_FORBIDDEN_SNIPPETS: &[(&str, &str)] = &[
    ("Color32::from_rgb", "raw Color32::from_rgb is forbidden in Zone A1; use Palette tokens"),
    ("Color32::from_rgba", "raw Color32::from_rgba* is forbidden in Zone A1; use Palette tokens"),
    ("Color32::from_hex", "raw Color32::from_hex is forbidden in Zone A1; use Palette tokens"),
    ("egui::SidePanel", "egui::SidePanel splitter is forbidden in Zone A1"),
    ("egui::TopBottomPanel", "egui::TopBottomPanel is forbidden in Zone A1"),
    ("egui::Window", "raw egui::Window is forbidden in Zone A1; use Area + ModalSheet"),
];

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

fn find_forbidden_dingbats(line: &str) -> Vec<char> {
    let mut found = Vec::new();
    for ch in line.chars() {
        let code = ch as u32;
        if (0x2190..=0x2BFF).contains(&code) || code == 0x203A {
            found.push(ch);
        }
    }
    found
}

fn lint_source(path: &str, src: &str, rules: &[(&str, &str)]) -> Vec<String> {
    let mut violations = Vec::new();
    let mut in_cfg_test = false;
    for (idx, raw_line) in src.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed = raw_line.trim();
        if trimmed == "#[cfg(test)]" {
            in_cfg_test = true;
            continue;
        }
        if in_cfg_test {
            continue;
        }
        let code = strip_line_comment(raw_line);
        for (needle, reason) in rules {
            if code.contains(needle) {
                violations.push(format!("{path}:{line_no}: {reason} (matched `{needle}`)"));
            }
        }
        for ch in find_forbidden_dingbats(code) {
            violations.push(format!(
                "{path}:{line_no}: forbidden Unicode dingbat U+{:04X} ({ch:?}); use kit::icons",
                ch as u32
            ));
        }
    }
    violations
}

fn lint_zone_b_source(path: &str, src: &str) -> Vec<String> {
    lint_source(path, src, ZONE_B_FORBIDDEN_SNIPPETS)
}

fn lint_zone_a1_source(path: &str, src: &str) -> Vec<String> {
    lint_source(path, src, ZONE_A1_FORBIDDEN_SNIPPETS)
}

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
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
fn lint_zone_b_accepts_clean_screen_fixture() {
    let clean = r#"
use crate::kit::icons::Icon;
use crate::kit::primitives::{primary_button, search_pill, modal_sheet, tonal_card};
use crate::kit::tokens::{Palette, SPACE_MD};

pub fn render_demo_clean(ui: &mut egui::Ui, p: &Palette, query: &mut String) {
    tonal_card(ui, p, |ui| {
        let _ = search_pill(ui, p, query, "Search entries");
        ui.add_space(SPACE_MD);
        let _ = primary_button(ui, p, "Unlock all", true);
    });
}
"#;
    let violations = lint_zone_b_source("screens/clean_fixture.rs", clean);
    assert!(violations.is_empty(), "unexpected violations: {violations:?}");
}

#[test]
fn lint_zone_b_rejects_raw_widgets_colors_dingbats_and_kill_list() {
    let fixtures = [
        ("raw button", "let _ = ui.button(\"Save\");"),
        ("raw egui::Button", "let _ = egui::Button::new(\"Save\");"),
        ("raw TextEdit", "let _ = egui::TextEdit::singleline(buf);"),
        ("raw SidePanel", "egui::SidePanel::right(\"p\").show(ctx, |_| {});"),
        ("raw separator", "ui.separator();"),
        ("raw Color32", "let c = Color32::from_rgb(1, 2, 3);"),
        ("raw Stroke", "let s = Stroke::new(1.0, p.outline);"),
        ("legacy theme import", "use crate::theme::ThemePalette;"),
        ("legacy widgets import", "use crate::widgets::section_card;"),
        ("dingbat arrow", "let label = \"\u{2190} Back\";"),
        ("dingbat chevron", "let label = \"\u{203A}\";"),
        ("dingbat triangle", "let label = \"\u{25BE} More\";"),
        ("placeholder slop", "let title = \"DEMO\";"),
    ];
    for (name, src) in fixtures {
        let violations = lint_zone_b_source(name, src);
        assert!(
            !violations.is_empty(),
            "expected Zone B linter to reject fixture `{name}`"
        );
    }
}

#[test]
fn lint_zone_a1_rejects_raw_colors_and_dingbats() {
    let fixtures = [
        ("raw rgb", "let c = Color32::from_rgb(10, 20, 30);"),
        ("raw rgba", "let c = Color32::from_rgba_unmultiplied(1, 2, 3, 4);"),
        ("raw SidePanel", "egui::SidePanel::right(\"x\");"),
        ("dingbat", "let s = \"\u{2192}\";"),
    ];
    for (name, src) in fixtures {
        let violations = lint_zone_a1_source(name, src);
        assert!(
            !violations.is_empty(),
            "expected Zone A1 linter to reject fixture `{name}`"
        );
    }
}

#[test]
fn workspace_zone_b_and_zone_a1_pass_arch_lint_under_50ms() {
    let start = Instant::now();
    let root = crate_dir();
    let mut violations = Vec::new();

    let screens_dir = root.join("src").join("screens");
    let mut screen_files = Vec::new();
    collect_rs_files(&screens_dir, &mut screen_files);
    screen_files.sort();
    for path in &screen_files {
        let rel = path.strip_prefix(&root).unwrap_or(path);
        let src = fs::read_to_string(path).expect("read screen file");
        violations.extend(lint_zone_b_source(&rel.display().to_string(), &src));
    }

    for kit_file in ["icons.rs", "primitives.rs"] {
        let path = root.join("src").join("kit").join(kit_file);
        if path.exists() {
            let rel = path.strip_prefix(&root).unwrap_or(&path);
            let src = fs::read_to_string(&path).expect("read kit file");
            violations.extend(lint_zone_a1_source(&rel.display().to_string(), &src));
        }
    }

    let elapsed = start.elapsed();
    assert!(
        violations.is_empty(),
        "UI architecture lint violations:\n{}",
        violations.join("\n")
    );
    assert!(
        elapsed.as_millis() < 50,
        "ui_arch_lint took {} ms (budget < 50 ms)",
        elapsed.as_millis()
    );
}

#[test]
fn zero_legacy_ui_files_and_zero_kill_list_references_remain_in_src() {
    let root = crate_dir();
    let src_dir = root.join("src");

    const LEGACY_FILES: &[&str] = &[
        "manager_ui.rs",
        "dialogs_ui.rs",
        "s3_dialogs.rs",
        "prompts_ui.rs",
        "widgets.rs",
        "theme.rs",
    ];
    for legacy in LEGACY_FILES {
        let p = src_dir.join(legacy);
        assert!(
            !p.exists(),
            "superseded legacy UI file must be deleted: {}",
            p.display()
        );
    }

    const KILL_LIST_IMPORTS: &[&str] = &[
        "crate::theme",
        "crate::widgets",
        "crate::manager_ui",
        "crate::dialogs_ui",
        "crate::s3_dialogs",
        "crate::prompts_ui",
        "mod theme;",
        "mod widgets;",
        "mod manager_ui;",
        "mod dialogs_ui;",
        "mod s3_dialogs;",
        "mod prompts_ui;",
    ];
    let mut all_src = Vec::new();
    collect_rs_files(&src_dir, &mut all_src);
    all_src.sort();
    let mut violations = Vec::new();
    for path in all_src {
        let rel = path.strip_prefix(&root).unwrap_or(&path);
        let src = fs::read_to_string(&path).expect("read src file");
        for (idx, line) in src.lines().enumerate() {
            let code = strip_line_comment(line);
            for needle in KILL_LIST_IMPORTS {
                if code.contains(needle) {
                    violations.push(format!(
                        "{}:{}: Kill List reference `{needle}`",
                        rel.display(),
                        idx + 1
                    ));
                }
            }
        }
    }
    assert!(
        violations.is_empty(),
        "Kill List references found in src/:\n{}",
        violations.join("\n")
    );
}

#[test]
fn kit_and_screen_sources_are_utf8_no_bom_and_lf_only() {
    let root = crate_dir();
    let mut files = vec![root.join("tests").join("ui_arch_lint.rs")];
    collect_rs_files(&root.join("src").join("kit"), &mut files);
    collect_rs_files(&root.join("src").join("screens"), &mut files);
    let snap = root.join("tests").join("snapshot_harness.rs");
    if snap.exists() {
        files.push(snap);
    }

    for path in files {
        let bytes = fs::read(&path).expect("read source file");
        assert!(
            !bytes.starts_with(&[0xEF, 0xBB, 0xBF]),
            "{} must not contain a UTF-8 BOM",
            path.display()
        );
        assert!(
            std::str::from_utf8(&bytes).is_ok(),
            "{} must be valid UTF-8",
            path.display()
        );
        assert!(
            !bytes.contains(&b'\r'),
            "{} must use LF line endings only",
            path.display()
        );
    }
}

#[test]
fn worker_and_screens_respect_layer_boundaries() {
    let root = crate_dir();
    let mut violations = Vec::new();

    let worker_path = root.join("src").join("worker.rs");
    let worker_src = fs::read_to_string(&worker_path).expect("read src/worker.rs");
    for (idx, raw_line) in worker_src.lines().enumerate() {
        if raw_line.trim() == "#[cfg(test)]" {
            break;
        }
        let code = strip_line_comment(raw_line);
        if code.contains("crate::kit::") {
            violations.push(format!(
                "src/worker.rs:{}: forbidden `crate::kit::` import",
                idx + 1
            ));
        }
    }

    let mut screen_files = Vec::new();
    collect_rs_files(&root.join("src").join("screens"), &mut screen_files);
    screen_files.sort();
    for path in screen_files {
        let rel = path.strip_prefix(&root).unwrap_or(&path);
        let src = fs::read_to_string(&path).expect("read screen file");
        for (idx, raw_line) in src.lines().enumerate() {
            if raw_line.trim() == "#[cfg(test)]" {
                break;
            }
            let code = strip_line_comment(raw_line);
            if code.contains("crate::app::") {
                violations.push(format!(
                    "{}:{}: forbidden `crate::app::` import",
                    rel.display(),
                    idx + 1
                ));
            }
        }
    }

    assert!(
        violations.is_empty(),
        "GUI layer boundary violations:\n{}",
        violations.join("\n")
    );
}
