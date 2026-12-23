use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use pin_vault_core::meta::{ReceiverMetadata, VaultEntryInfo};
use pin_vault_gui::state::{
    validate_add_fields_inline, validate_update_fields_inline, AddEntryForm, DialogStep,
    FieldErrors, ReceiverDraft, ReceiverMode, ReceiverPreset, ReceiverProbeCache, UpdateEntryForm,
    MIN_NEW_PIN_CHARS,
};

static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempVaultDir {
    path: PathBuf,
}

impl TempVaultDir {
    fn new(label: &str) -> Self {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("pv-s5b-{label}-{pid}-{seq}"));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp vault dir");
        Self { path }
    }
}

impl Drop for TempVaultDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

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

fn non_test_code(src: &str) -> String {
    let mut lines = Vec::new();
    for raw_line in src.lines() {
        if raw_line.trim() == "#[cfg(test)]" {
            break;
        }
        lines.push(strip_line_comment(raw_line));
    }
    lines.join("\n")
}

#[test]
fn state_forms_submodule_exists_without_renaming_state_rs() {
    let src_dir = crate_dir().join("src");
    let state_rs_path = src_dir.join("state.rs");
    let forms_rs_path = src_dir.join("state").join("forms.rs");
    let state_mod_path = src_dir.join("state").join("mod.rs");

    assert!(
        state_rs_path.exists(),
        "state.rs must stay in place: {}",
        state_rs_path.display()
    );
    assert!(
        !state_mod_path.exists(),
        "do not rename state.rs to state/mod.rs: {}",
        state_mod_path.display()
    );
    assert!(
        forms_rs_path.exists(),
        "expected submodule file to exist: {}",
        forms_rs_path.display()
    );

    let state_src = fs::read_to_string(&state_rs_path).expect("read src/state.rs");
    let state_code = non_test_code(&state_src);
    let declares_forms = state_code.contains("mod forms;") || state_code.contains("pub mod forms;");
    assert!(
        declares_forms,
        "src/state.rs must declare the `forms` submodule"
    );
}

#[test]
fn state_forms_stays_under_diff_budget_line_cap() {
    let forms_rs_path = crate_dir().join("src").join("state").join("forms.rs");
    let forms_src = fs::read_to_string(&forms_rs_path).expect("read src/state/forms.rs");
    let line_count = forms_src.lines().count();
    assert!(
        line_count <= 550,
        "src/state/forms.rs must stay <= 550 lines for diff-budget, got {line_count}"
    );
}

#[test]
fn form_structs_validation_and_helpers_live_only_in_state_forms() {
    let src_dir = crate_dir().join("src");
    let state_src = fs::read_to_string(src_dir.join("state.rs")).expect("read src/state.rs");
    let forms_src =
        fs::read_to_string(src_dir.join("state").join("forms.rs")).expect("read src/state/forms.rs");

    let state_code = non_test_code(&state_src);
    let forms_code = non_test_code(&forms_src);

    let moved_defs = [
        "pub struct FieldErrors",
        "pub struct ReceiverDraft",
        "pub enum DialogStep",
        "pub struct AddEntryForm",
        "pub struct UpdateEntryForm",
        "pub fn validate_add_fields_inline",
        "pub fn validate_update_fields_inline",
    ];

    for def in moved_defs {
        assert!(
            forms_code.contains(def),
            "src/state/forms.rs must define `{def}`"
        );
        assert!(
            !state_code.contains(def),
            "src/state.rs must not duplicate `{def}` after extraction"
        );
    }

    for helper in [
        "pub fn reset_reveal_flags",
        "pub fn clear_pins",
        "pub fn zeroize_sensitive",
    ] {
        assert!(
            forms_code.contains(helper),
            "src/state/forms.rs must define reset helper `{helper}`"
        );
    }
}

#[test]
fn add_entry_form_resets_sensitive_fields_and_receiver_mode() {
    let mut form = AddEntryForm::new();
    form.secret.push_str("super-secret");
    form.note.push_str("private note");
    form.pin.push_str("123456");
    form.confirm_pin.push_str("123456");
    form.secret_revealed = true;
    form.pin_revealed = true;

    form.reset_reveal_flags();
    assert!(!form.secret_revealed);
    assert!(!form.pin_revealed);

    form.pin_revealed = true;
    form.clear_pins();
    assert!(form.pin.is_empty());
    assert!(form.confirm_pin.is_empty());
    assert!(!form.pin_revealed);

    form.pin.push_str("654321");
    form.confirm_pin.push_str("654321");
    form.secret_revealed = true;
    form.pin_revealed = true;
    form.zeroize_sensitive();
    assert!(form.secret.is_empty());
    assert!(form.note.is_empty());
    assert!(form.pin.is_empty());
    assert!(form.confirm_pin.is_empty());
    assert!(!form.secret_revealed);
    assert!(!form.pin_revealed);

    assert_eq!(form.effective_receiver_mode(), ReceiverMode::None);
    form.apply_receiver_preset(ReceiverPreset::SystemToolStdin);
    assert_eq!(form.effective_receiver_mode(), ReceiverMode::Command);
    assert!(!form.receiver.is_empty());

    form.receivers.push(ReceiverDraft {
        target: "eu".to_string(),
        command: "cat".to_string(),
        tags_csv: "prod".to_string(),
    });
    form.receiver_mode = ReceiverMode::None;
    form.sync_receiver_mode();
    assert_eq!(form.receiver_mode, ReceiverMode::Command);

    form.set_receiver_mode(ReceiverMode::None);
    assert!(form.receiver.is_empty());
    assert!(form.receivers.is_empty());
}

#[test]
fn update_entry_form_populates_and_wipes_sensitive_fields() {
    let info = VaultEntryInfo {
        name: "api-token".to_string(),
        format: Some("pin-vault4".to_string()),
        receiver_present: Some(true),
        receiver_command: Some("cat".to_string()),
        kind: Some("token".to_string()),
        description: Some("Service token".to_string()),
        tags: vec!["prod".to_string(), "api".to_string()],
        expects: Some("stdin".to_string()),
        receiver_target: Some("eu".to_string()),
        receivers: vec![ReceiverMetadata {
            target: "eu".to_string(),
            command: "cat".to_string(),
            tags: vec!["edge".to_string()],
            binding: Default::default(),
            payload_mode: Default::default(),
        }],
    };

    let mut form = UpdateEntryForm::from_entry(&info);
    assert_eq!(form.entry_name, "api-token");
    assert_eq!(form.kind, "token");
    assert_eq!(form.description, "Service token");
    assert_eq!(form.tags_csv, "prod, api");
    assert_eq!(form.expects, "stdin");
    assert_eq!(form.receiver_target, "eu");
    assert_eq!(form.receivers.len(), 1);
    assert_eq!(form.effective_receiver_mode(), ReceiverMode::Command);

    form.secret.push_str("replacement");
    form.note.push_str("updated note");
    form.pin.push_str("123456");
    form.secret_revealed = true;
    form.pin_revealed = true;

    form.reset_reveal_flags();
    assert!(!form.secret_revealed);
    assert!(!form.pin_revealed);

    form.pin_revealed = true;
    form.clear_pins();
    assert!(form.pin.is_empty());
    assert!(!form.pin_revealed);

    form.pin.push_str("654321");
    form.secret_revealed = true;
    form.zeroize_sensitive();
    assert!(form.secret.is_empty());
    assert!(form.note.is_empty());
    assert!(form.pin.is_empty());
    assert!(!form.secret_revealed);
    assert!(!form.pin_revealed);

    form.apply_receiver_preset(ReceiverPreset::CustomPath);
    assert!(form.replace_receiver);
    assert_eq!(form.receiver_mode, ReceiverMode::Command);
    form.set_receiver_mode(ReceiverMode::None);
    assert!(form.receiver.is_empty());
    assert!(form.receivers.is_empty());
}

#[test]
fn field_errors_reports_empty_and_first_message() {
    let mut errors = FieldErrors::default();
    assert!(errors.is_empty());
    assert_eq!(errors.first_message(), None);

    errors.pin = Some("Enter a vault PIN.".to_string());
    assert!(!errors.is_empty());
    assert_eq!(errors.first_message(), Some("Enter a vault PIN."));

    errors.name = Some("Invalid name.".to_string());
    assert_eq!(errors.first_message(), Some("Invalid name."));
}

#[test]
fn validate_add_fields_inline_preserves_error_contract() {
    let vault = TempVaultDir::new("add-validate");
    let mut cache = ReceiverProbeCache::new();

    let mut form = AddEntryForm::new();
    let errs = validate_add_fields_inline(&vault.path, &form, true, &mut cache);
    assert!(errs.name.is_some());
    assert!(errs.secret.is_some());
    assert!(errs.pin.is_none());

    form.name = "existing-entry".to_string();
    form.secret.push_str("top-secret");
    fs::write(vault.path.join("existing-entry.bin"), b"stub").expect("write stub .bin");
    let dup_errs = validate_add_fields_inline(&vault.path, &form, false, &mut cache);
    assert!(dup_errs.name.as_deref().is_some_and(|m| m.contains("already exists")));
    assert!(dup_errs.secret.is_none());

    form.name = "new-entry".to_string();
    form.note.push_str("line1\nline2");
    form.tags_csv = "bad tag!".to_string();
    let meta_errs = validate_add_fields_inline(&vault.path, &form, true, &mut cache);
    assert!(meta_errs.note.is_some());
    assert!(meta_errs.tags.is_some());

    form.note.clear();
    form.tags_csv = "prod".to_string();
    form.step = DialogStep::Pin;
    let empty_pin_errs = validate_add_fields_inline(&vault.path, &form, true, &mut cache);
    assert!(empty_pin_errs.pin.is_some());

    form.pin.push_str(&"1".repeat(MIN_NEW_PIN_CHARS.saturating_sub(1)));
    form.confirm_pin.push_str("different");
    let bad_pin_errs = validate_add_fields_inline(&vault.path, &form, true, &mut cache);
    assert!(bad_pin_errs.pin.is_some());
    assert!(bad_pin_errs.confirm_pin.is_some());

    form.pin.clear();
    form.confirm_pin.clear();
    let valid_pin = "1".repeat(MIN_NEW_PIN_CHARS);
    form.pin.push_str(&valid_pin);
    form.confirm_pin.push_str(&valid_pin);
    let ok_errs = validate_add_fields_inline(&vault.path, &form, true, &mut cache);
    assert!(ok_errs.is_empty(), "expected no errors, got {ok_errs:?}");
}

#[test]
fn validate_update_fields_inline_preserves_error_contract() {
    let info = VaultEntryInfo {
        name: "service-key".to_string(),
        format: Some("pin-vault4".to_string()),
        receiver_present: Some(false),
        receiver_command: None,
        kind: None,
        description: None,
        tags: Vec::new(),
        expects: None,
        receiver_target: None,
        receivers: Vec::new(),
    };
    let mut form = UpdateEntryForm::from_entry(&info);
    let mut cache = ReceiverProbeCache::new();

    let ok_no_replace = validate_update_fields_inline(&form, &mut cache);
    assert!(ok_no_replace.is_empty());

    form.replace_secret = true;
    let empty_secret = validate_update_fields_inline(&form, &mut cache);
    assert!(empty_secret.secret.is_some());

    form.secret.push_str("new-secret");
    form.step = DialogStep::Pin;
    let missing_pin = validate_update_fields_inline(&form, &mut cache);
    assert!(missing_pin.pin.is_some());
    assert!(missing_pin.secret.is_none());

    form.pin.push_str("123456");
    let ok_pin = validate_update_fields_inline(&form, &mut cache);
    assert!(ok_pin.is_empty(), "expected no errors, got {ok_pin:?}");
}
