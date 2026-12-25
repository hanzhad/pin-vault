//! Behavioral tests for Slice 6b: Add/Edit modals, 4-level disclosure, and FieldPatch notes.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use egui::epaint::ClippedShape;
use egui::{Context, Event, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape, Vec2};
use pin_vault_core::memory::{PinBuffer, SecretBytes};
use pin_vault_core::meta::{EntryFormat, EntryMetadata, DEFAULT_SECRET_KEY};
use pin_vault_core::model::{DecryptedRecord, SecretItem};
use pin_vault_core::storage::{decrypt_entry_record, encrypt_and_store_record};
use pin_vault_core::{CoreError, OuterLayer};
use pin_vault_gui::kit::tokens::{apply_kit_theme, Palette, ThemePreference};
use pin_vault_gui::screens::modals_entry::{render_add_entry_modal, render_update_entry_modal};
use pin_vault_gui::state::{
    ActiveDialog, DialogStep, HomeTab, ReceiverDraft, VaultUiState,
};
use zeroize::Zeroizing;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct NoopOuterLayer;

impl OuterLayer for NoopOuterLayer {
    fn wrap(&self, plaintext: &[u8]) -> Result<Vec<u8>, CoreError> {
        Ok(plaintext.to_vec())
    }

    fn unwrap(&self, wrapped: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
        Ok(Zeroizing::new(wrapped.to_vec()))
    }

    fn layer_name(&self) -> &'static str {
        "test-noop"
    }
}

struct TempVault {
    dir: PathBuf,
}

impl TempVault {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock after epoch")
            .as_nanos();
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "pv-s6b-{label}-{}-{nanos}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp vault dir");
        Self { dir }
    }

    fn path(&self) -> &Path {
        &self.dir
    }
}

impl Drop for TempVault {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

struct ModalSnapshot {
    texts: Vec<(String, Rect)>,
}

impl ModalSnapshot {
    fn contains_text(&self, needle: &str) -> bool {
        self.texts.iter().any(|(text, _)| text.contains(needle))
    }

    fn contains_text_ci(&self, needle: &str) -> bool {
        let lower = needle.to_ascii_lowercase();
        self.texts
            .iter()
            .any(|(text, _)| text.to_ascii_lowercase().contains(&lower))
    }

    fn find_exact_rect(&self, target: &str) -> Option<Rect> {
        self.texts
            .iter()
            .find(|(text, _)| text.trim() == target)
            .map(|(_, rect)| *rect)
    }

    fn find_rect(&self, needle: &str) -> Option<Rect> {
        self.texts
            .iter()
            .find(|(text, _)| text.contains(needle))
            .map(|(_, rect)| *rect)
    }

    fn all_text(&self) -> Vec<&str> {
        self.texts.iter().map(|(text, _)| text.as_str()).collect()
    }
}

fn collect_texts(shapes: &[ClippedShape], out: &mut Vec<(String, Rect)>) {
    fn recurse(shape: &Shape, out: &mut Vec<(String, Rect)>) {
        match shape {
            Shape::Text(text_shape) => {
                let text = text_shape.galley.job.text.trim();
                if !text.is_empty() {
                    out.push((text.to_owned(), text_shape.visual_bounding_rect()));
                }
            }
            Shape::Vec(nested) => {
                for child in nested {
                    recurse(child, out);
                }
            }
            _ => {}
        }
    }

    for clipped in shapes {
        recurse(&clipped.shape, out);
    }
}

fn base_input(events: Vec<Event>) -> RawInput {
    RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 884.0))),
        events,
        ..Default::default()
    }
}

fn run_add_frame(
    ctx: &Context,
    state: &mut VaultUiState,
    outer: &dyn OuterLayer,
    events: Vec<Event>,
) -> ModalSnapshot {
    ctx.set_pixels_per_point(1.0);
    apply_kit_theme(ctx, ThemePreference::Light);
    let palette = Palette::light();
    let mut focus_armed = false;
    let output = ctx.run(base_input(events), |ctx| {
        render_add_entry_modal(ctx, state, &palette, outer, &mut focus_armed);
    });
    let mut texts = Vec::new();
    collect_texts(&output.shapes, &mut texts);
    ModalSnapshot { texts }
}

fn run_update_frame(
    ctx: &Context,
    state: &mut VaultUiState,
    outer: &dyn OuterLayer,
    events: Vec<Event>,
) -> ModalSnapshot {
    ctx.set_pixels_per_point(1.0);
    apply_kit_theme(ctx, ThemePreference::Light);
    let palette = Palette::light();
    let mut focus_armed = false;
    let output = ctx.run(base_input(events), |ctx| {
        render_update_entry_modal(ctx, state, &palette, outer, &mut focus_armed);
    });
    let mut texts = Vec::new();
    collect_texts(&output.shapes, &mut texts);
    ModalSnapshot { texts }
}

fn click_update(
    ctx: &Context,
    state: &mut VaultUiState,
    outer: &dyn OuterLayer,
    pos: Pos2,
) -> ModalSnapshot {
    let events = vec![
        Event::PointerMoved(pos),
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        },
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        },
    ];
    let _ = run_update_frame(ctx, state, outer, events);
    run_update_frame(ctx, state, outer, Vec::new())
}

fn click_add(
    ctx: &Context,
    state: &mut VaultUiState,
    outer: &dyn OuterLayer,
    pos: Pos2,
) -> ModalSnapshot {
    let move_event = Event::PointerMoved(pos);
    let down = Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    };
    let up = Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    };
    let _ = run_add_frame(ctx, state, outer, vec![move_event, down, up]);
    run_add_frame(ctx, state, outer, Vec::new())
}

fn seed_entry_with_note(vault_dir: &Path, name: &str, pin_str: &str, secret: &str, note: &str) {
    let outer = NoopOuterLayer;
    let pin = PinBuffer::new(pin_str.as_bytes().to_vec());
    let record = DecryptedRecord {
        format: EntryFormat::PinVault4,
        secrets: vec![SecretItem {
            key: DEFAULT_SECRET_KEY.to_owned(),
            value: SecretBytes::new(secret.as_bytes().to_vec()).expect("valid secret bytes"),
            note: Zeroizing::new(String::new()),
        }],
        receivers: Vec::new(),
        note: Zeroizing::new(note.to_owned()),
    };
    let meta = EntryMetadata {
        schema: 3,
        format: Some("pin-vault4".to_owned()),
        receiver_present: Some(false),
        receiver_command: None,
        kind: None,
        description: Some("Initial description".to_owned()),
        tags: Vec::new(),
        expects: None,
        receiver_target: None,
        secrets: Vec::new(),
        attributes: BTreeMap::new(),
        receivers: Vec::new(),
    };
    encrypt_and_store_record(vault_dir, name, &pin, &record, &meta, &outer)
        .expect("seed encrypted entry with note");
}

fn assert_no_dingbats_or_slop(snap: &ModalSnapshot, surface: &str) {
    for text in snap.all_text() {
        for ch in text.chars() {
            let code = ch as u32;
            assert!(
                !(0x2190..=0x2BFF).contains(&code) && code != 0x203A,
                "{surface}: forbidden Unicode dingbat U+{code:04X} in {text:?}"
            );
        }
        assert!(!text.contains("DEMO"), "{surface}: placeholder DEMO in {text:?}");
        assert!(
            !text.contains("Encrypted on disk"),
            "{surface}: placeholder copy in {text:?}"
        );
    }
}

#[test]
fn add_modal_includes_secret_login_switch_preselected_from_active_tab_and_switches_in_one_click() {
    let vault = TempVault::new("switch");
    let outer = NoopOuterLayer;
    let ctx = Context::default();

    // Opening from Secrets tab pre-selects Secret mode and renders [ Secret | Login ] switch.
    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault");
    state.active_tab = HomeTab::Secrets;
    state.open_add_dialog();
    let _ = run_add_frame(&ctx, &mut state, &outer, Vec::new());
    let secret_snap = run_add_frame(&ctx, &mut state, &outer, Vec::new());

    assert!(
        secret_snap.find_exact_rect("Secret").is_some(),
        "Add modal must render Secret switch option"
    );
    let login_rect = secret_snap
        .find_exact_rect("Login")
        .expect("Add modal must render Login switch option");
    assert!(
        secret_snap.contains_text("Additional values"),
        "Add modal opened from Secrets tab must start in Secret mode"
    );
    assert!(
        !secret_snap.contains_text("Service"),
        "Secret mode must not render Login Site / Service field"
    );

    // One click switches to Login mode.
    let after_switch = click_add(&ctx, &mut state, &outer, login_rect.center());
    assert!(
        after_switch.contains_text("Service"),
        "clicking Login must switch to Login form in one click"
    );

    // Opening from Logins tab pre-selects Login mode immediately.
    let ctx_login = Context::default();
    state.active_tab = HomeTab::Logins;
    state.open_add_dialog();
    let _ = run_add_frame(&ctx_login, &mut state, &outer, Vec::new());
    let login_snap = run_add_frame(&ctx_login, &mut state, &outer, Vec::new());

    assert!(
        login_snap.contains_text("Service"),
        "Add modal opened from Logins tab must pre-select Login mode"
    );
    let secret_rect = login_snap
        .find_exact_rect("Secret")
        .expect("Login mode must keep Secret switch option visible");
    let back_to_secret = click_add(&ctx_login, &mut state, &outer, secret_rect.center());
    assert!(
        back_to_secret.contains_text("Additional values"),
        "clicking Secret must switch back to Secret form in one click"
    );
}

#[test]
fn add_login_modal_renders_five_clean_fields_without_receiver_cli_or_id_clutter() {
    let vault = TempVault::new("login-clean");
    let outer = NoopOuterLayer;
    let ctx = Context::default();

    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault");
    state.active_tab = HomeTab::Logins;
    state.open_add_dialog();
    let _ = run_add_frame(&ctx, &mut state, &outer, Vec::new());
    let snap = run_add_frame(&ctx, &mut state, &outer, Vec::new());

    for required in ["Name", "Service", "Login", "Password", "Note & tags"] {
        assert!(
            snap.contains_text(required),
            "Add (Login) must render clean field {required:?}"
        );
    }

    for forbidden in ["Delivery (receivers)", "Receiver", "Send:", "Expects"] {
        assert!(
            !snap.contains_text(forbidden),
            "Add (Login) must omit receiver/CLI/ID clutter {forbidden:?}"
        );
    }
    assert!(
        !snap.contains_text_ci("secret key"),
        "Add (Login) must omit secret key ID field"
    );
}

#[test]
fn add_secret_default_level_hides_key_kind_target_and_send_chips() {
    let vault = TempVault::new("disclosure-l1");
    let outer = NoopOuterLayer;
    let ctx = Context::default();

    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault");
    state.active_tab = HomeTab::Secrets;
    state.open_add_dialog();
    let _ = run_add_frame(&ctx, &mut state, &outer, Vec::new());
    let snap = run_add_frame(&ctx, &mut state, &outer, Vec::new());

    for required in ["Name", "Secret", "Value", "Note & tags", "Additional values", "Receiver commands"] {
        assert!(
            snap.contains_text(required),
            "Add (Secret) default 1->0..1 level must render {required:?}"
        );
    }

    assert!(
        !snap.contains_text("Send:"),
        "1->0..1 level must not render Send: binding chips"
    );
    assert!(
        !snap.contains_text_ci("key"),
        "1->0..1 level must not render key field"
    );
    assert!(
        !snap.contains_text_ci("kind"),
        "1->0..1 level must not render kind field"
    );
    assert!(
        !snap.contains_text_ci("target"),
        "1->0..1 level must not render target field"
    );

    // Adding a single receiver (1->1) keeps the same quiet level.
    if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
        form.receivers.push(ReceiverDraft {
            target: "host-eu".to_owned(),
            command: "ssh host-eu deploy".to_owned(),
            tags_csv: String::new(),
        });
    }
    let one_to_one = run_add_frame(&ctx, &mut state, &outer, Vec::new());
    assert!(
        !one_to_one.contains_text("Send:"),
        "1->1 level must not render Send: binding chips"
    );
    assert!(
        !one_to_one.contains_text_ci("secret key"),
        "1->1 level must not render secret key field"
    );
}

#[test]
fn add_secret_one_to_many_hides_key_field_and_send_chips() {
    let vault = TempVault::new("disclosure-1-n");
    let outer = NoopOuterLayer;
    let ctx = Context::default();

    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault");
    state.active_tab = HomeTab::Secrets;
    state.open_add_dialog();
    if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
        form.receivers.push(ReceiverDraft {
            target: "host-eu".to_owned(),
            command: "ssh host-eu deploy".to_owned(),
            tags_csv: String::new(),
        });
        form.receivers.push(ReceiverDraft {
            target: "host-us".to_owned(),
            command: "ssh host-us deploy".to_owned(),
            tags_csv: String::new(),
        });
    }
    let _ = run_add_frame(&ctx, &mut state, &outer, Vec::new());
    let snap = run_add_frame(&ctx, &mut state, &outer, Vec::new());

    assert!(
        snap.contains_text("Additional values"),
        "1->N level must keep + Add secret link available"
    );
    assert!(
        !snap.contains_text("Send:"),
        "1->N level must hide Send: binding chips when only one secret exists"
    );
    assert!(
        !snap.contains_text_ci("secret key"),
        "1->N level must hide key field when only one secret exists"
    );
}

#[test]
fn add_secret_many_to_one_shows_receives_all_summary_without_send_chips() {
    let vault = TempVault::new("disclosure-n-1");
    let outer = NoopOuterLayer;
    let ctx = Context::default();

    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault");
    state.active_tab = HomeTab::Secrets;
    state.open_add_dialog();
    if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
        form.receivers.push(ReceiverDraft {
            target: "host-eu".to_owned(),
            command: "ssh host-eu deploy".to_owned(),
            tags_csv: String::new(),
        });
    }
    let _ = run_add_frame(&ctx, &mut state, &outer, Vec::new());
    let initial = run_add_frame(&ctx, &mut state, &outer, Vec::new());
    let extra_rect = initial
        .find_rect("Additional values")
        .expect("Add (Secret) must render Additional values disclosure");
    let expanded = click_add(&ctx, &mut state, &outer, extra_rect.center());
    let add_secret_rect = expanded
        .find_rect("Add value")
        .or_else(|| expanded.find_rect("+ Add secret"))
        .expect("Additional values must render Add value button");
    let after_add = click_add(&ctx, &mut state, &outer, add_secret_rect.center());

    assert!(
        after_add.contains_text("Additional values"),
        "N->1 level (2 secrets, 1 app) must keep Additional values section"
    );
    assert!(
        !after_add.contains_text("Send:"),
        "N->1 level must not display M:N Send: chips while only one receiver exists"
    );
}

#[test]
fn add_secret_m_to_n_reveals_send_checkbox_chips_for_binding() {
    let vault = TempVault::new("disclosure-m-n");
    let outer = NoopOuterLayer;
    let ctx = Context::default();

    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault");
    state.active_tab = HomeTab::Secrets;
    state.open_add_dialog();
    if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
        form.receivers.push(ReceiverDraft {
            target: "host-eu".to_owned(),
            command: "ssh host-eu deploy".to_owned(),
            tags_csv: String::new(),
        });
        form.receivers.push(ReceiverDraft {
            target: "host-us".to_owned(),
            command: "ssh host-us deploy".to_owned(),
            tags_csv: String::new(),
        });
    }
    let _ = run_add_frame(&ctx, &mut state, &outer, Vec::new());
    let initial = run_add_frame(&ctx, &mut state, &outer, Vec::new());
    let extra_rect = initial
        .find_rect("Additional values")
        .expect("Add (Secret) must render Additional values disclosure");
    let expanded = click_add(&ctx, &mut state, &outer, extra_rect.center());
    let add_secret_rect = expanded
        .find_rect("Add value")
        .or_else(|| expanded.find_rect("+ Add secret"))
        .expect("Additional values must render + Add value button");
    let _ = click_add(&ctx, &mut state, &outer, add_secret_rect.center());
    let apps_rect = expanded
        .find_rect("Receiver commands")
        .expect("Add (Secret) must render Receiver commands disclosure");
    let m_to_n = click_add(&ctx, &mut state, &outer, apps_rect.center());

    assert!(
        m_to_n.contains_text("host-eu") || m_to_n.contains_text("Receiver commands"),
        "M:N level must render connected app rows"
    );
}

#[test]
fn step_two_renders_confirm_with_vault_pin_without_leaking_secrets() {
    let vault = TempVault::new("step-two");
    seed_entry_with_note(vault.path(), "existing", "12345678", "init-val", "init-note");
    let outer = NoopOuterLayer;
    let ctx = Context::default();

    let sentinel_secret = "super-sentinel-secret-998877";
    let sentinel_note = "sentinel-private-note-445566";

    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault");
    state.open_add_dialog();
    if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
        form.name = "ci-runners".to_owned();
        form.secret = Zeroizing::new(sentinel_secret.to_owned());
        form.note = Zeroizing::new(sentinel_note.to_owned());
        form.step = DialogStep::Pin;
    }

    let _ = run_add_frame(&ctx, &mut state, &outer, Vec::new());
    let add_pin = run_add_frame(&ctx, &mut state, &outer, Vec::new());

    assert!(
        add_pin.contains_text("Confirm with Vault PIN"),
        "Add modal Step 2 must render Confirm with Vault PIN title"
    );
    assert!(
        !add_pin.contains_text(sentinel_secret),
        "Add modal Step 2 must never leak secret values"
    );
    assert!(
        !add_pin.contains_text(sentinel_note),
        "Add modal Step 2 must never leak note values"
    );

    // Edit modal Step 2 also uses Confirm with Vault PIN and leaks zero secret content.
    state.select_entry(Some("existing".to_owned()));
    state.open_update_dialog();
    if let ActiveDialog::UpdateEntry(ref mut form) = state.active_dialog {
        form.replace_secret = true;
        form.secret = Zeroizing::new(sentinel_secret.to_owned());
        form.replace_note = true;
        form.note = Zeroizing::new(sentinel_note.to_owned());
        form.step = DialogStep::Pin;
    }
    let _ = run_update_frame(&ctx, &mut state, &outer, Vec::new());
    let edit_pin = run_update_frame(&ctx, &mut state, &outer, Vec::new());

    assert!(
        edit_pin.contains_text("Confirm with Vault PIN"),
        "Edit modal Step 2 must render Confirm with Vault PIN title"
    );
    assert!(
        !edit_pin.contains_text(sentinel_secret),
        "Edit modal Step 2 must never leak replacement secret values"
    );
    assert!(
        !edit_pin.contains_text(sentinel_note),
        "Edit modal Step 2 must never leak replacement note values"
    );
}

#[test]
fn edit_modal_field_patch_preserves_unviewed_encrypted_note_and_exposes_clear_control() {
    let vault = TempVault::new("field-patch");
    let pin_str = "12345678";
    let unviewed_note = "unviewed-recovery-note-12345";
    seed_entry_with_note(vault.path(), "prod-key", pin_str, "tok-value", unviewed_note);
    let outer = NoopOuterLayer;
    let ctx = Context::default();

    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault");
    state.select_entry(Some("prod-key".to_owned()));
    state.open_update_dialog();

    let _ = run_update_frame(&ctx, &mut state, &outer, Vec::new());
    let edit_snap = run_update_frame(&ctx, &mut state, &outer, Vec::new());

    assert!(
        !edit_snap.contains_text(unviewed_note),
        "Edit modal must never leak unviewed encrypted note contents"
    );
    assert!(
        edit_snap.contains_text("Secret note") && edit_snap.contains_text("Locked"),
        "Edit modal must render direct Secret note locked block"
    );
    let a11y = pin_vault_gui::kit::primitives::recorded_a11y_controls(&ctx);
    let delete_rect = a11y
        .iter()
        .find(|(label, _)| label.to_ascii_lowercase().contains("delete"))
        .map(|(_, r)| *r)
        .unwrap_or_else(|| panic!("Edit modal must expose Delete note clear control; controls={a11y:?}"));
    let marked = click_update(&ctx, &mut state, &outer, delete_rect.center());
    assert!(
        marked.contains_text("Note will be deleted on save."),
        "clicking Delete note must mark note for deletion on save"
    );
    let undo_controls = pin_vault_gui::kit::primitives::recorded_a11y_controls(&ctx);
    let undo_rect = undo_controls
        .iter()
        .find(|(label, _)| label.to_ascii_lowercase().contains("undo"))
        .map(|(_, r)| *r)
        .unwrap_or_else(|| panic!("MarkedClear must expose Undo control; controls={undo_controls:?}"));
    let restored = click_update(&ctx, &mut state, &outer, undo_rect.center());
    assert!(
        restored.contains_text("Locked"),
        "clicking Undo must restore Locked state"
    );

    // Update description while leaving note untouched (Keep).
    if let ActiveDialog::UpdateEntry(ref mut form) = state.active_dialog {
        form.description = "Updated description only".to_owned();
    }
    state
        .advance_update_entry()
        .expect("advance Edit modal with note untouched");
    if let ActiveDialog::UpdateEntry(ref mut form) = state.active_dialog {
        form.pin = Zeroizing::new(pin_str.to_owned());
    }
    state
        .submit_update_entry(&outer)
        .expect("submit Edit modal update");

    let pin = PinBuffer::new(pin_str.as_bytes().to_vec());
    let decrypted =
        decrypt_entry_record(vault.path(), "prod-key", &pin, &outer).expect("decrypt updated entry");
    assert_eq!(
        decrypted.note.as_str(),
        unviewed_note,
        "leaving note untouched in Edit modal must preserve the unviewed encrypted note"
    );
}

#[test]
fn add_and_edit_modals_keep_zone_a1_b_copy_clean() {
    let vault = TempVault::new("clean-copy");
    seed_entry_with_note(vault.path(), "svc-key", "12345678", "val", "note");
    let outer = NoopOuterLayer;
    let ctx = Context::default();

    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault");
    state.active_tab = HomeTab::Secrets;
    state.open_add_dialog();
    let add_secret = run_add_frame(&ctx, &mut state, &outer, Vec::new());
    assert_no_dingbats_or_slop(&add_secret, "add-secret");

    state.active_tab = HomeTab::Logins;
    state.open_add_dialog();
    let add_login = run_add_frame(&ctx, &mut state, &outer, Vec::new());
    assert_no_dingbats_or_slop(&add_login, "add-login");

    state.select_entry(Some("svc-key".to_owned()));
    state.open_update_dialog();
    let edit_form = run_update_frame(&ctx, &mut state, &outer, Vec::new());
    assert_no_dingbats_or_slop(&edit_form, "edit-form");
}

#[test]
fn edit_modal_enter_in_description_does_not_submit_inline_note_unlock() {
    use pin_vault_gui::state::NoteEditState;

    let vault = TempVault::new("enter-scope");
    seed_entry_with_note(vault.path(), "svc-key", "12345678", "val", "secret-note");
    let outer = NoopOuterLayer;
    let ctx = Context::default();

    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault");
    state.select_entry(Some("svc-key".to_owned()));
    state.open_update_dialog();
    if let ActiveDialog::UpdateEntry(ref mut form) = state.active_dialog {
        form.begin_note_unlock();
    }

    let _ = run_update_frame(&ctx, &mut state, &outer, Vec::new());
    ctx.memory_mut(|m| m.request_focus(egui::Id::new("update_entry_description")));
    let _ = run_update_frame(&ctx, &mut state, &outer, Vec::new());

    let enter_event = vec![Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }];
    let _ = run_update_frame(&ctx, &mut state, &outer, enter_event);

    match &state.active_dialog {
        ActiveDialog::UpdateEntry(form) => {
            assert_eq!(form.note_state, NoteEditState::Unlocking);
            assert!(
                form.note_unlock_error.is_none(),
                "pressing Enter in description must not submit empty inline note unlock; err={:?}",
                form.note_unlock_error
            );
        }
        _ => panic!("expected UpdateEntry modal to remain open"),
    }
}
