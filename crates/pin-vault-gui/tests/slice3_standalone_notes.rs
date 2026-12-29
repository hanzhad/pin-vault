//! Slice 3 acceptance tests: Standalone `Notes` category (`All | Apps | Logins | Notes`),
//! `KIND_NOTE`, `AddEntryMode::Note`, `VaultUiState::is_note_entry`,
//! Note Inspector (locked/unlocked + `copy_viewed_note`), Note Edit Entry,
//! and 3-way Add Entry switcher.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use egui::epaint::ClippedShape;
use egui::{Context, Event, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape, Vec2};
use pin_vault_core::memory::{PinBuffer, SecretBytes};
use pin_vault_core::meta::{
    DeliveryPayloadMode, EntryFormat, EntryMetadata, ReceiverMetadata, SecretBinding,
    SecretMetadata, ATTR_LOGIN, ATTR_SERVICE, DEFAULT_SECRET_KEY,
};
use pin_vault_core::model::{DecryptedRecord, SecretItem};
use pin_vault_core::storage::{decrypt_entry_record, encrypt_and_store_record};
use pin_vault_core::{CoreError, OuterLayer};
use pin_vault_gui::errors::OuterLayerStatus;
use pin_vault_gui::kit::primitives::recorded_a11y_controls;
use pin_vault_gui::kit::tokens::{apply_kit_theme, Palette, ThemePreference};
use pin_vault_gui::screens::home::{render_home_screen, HomeListState, MasterFilter};
use pin_vault_gui::screens::inspector::render_entry_inspector;
use pin_vault_gui::screens::modals_entry::{render_add_entry_modal, render_update_entry_modal};
use pin_vault_gui::state::{
    ActiveDialog, AddEntryMode, DialogStep, NoteEditState, VaultUiState, KIND_NOTE,
};
use zeroize::Zeroizing;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

type TextRects = Vec<(String, Rect)>;
type ModalFrame = (TextRects, TextRects);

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
            "pv-slice3-{label}-{}-{nanos}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp vault dir");
        Self { dir }
    }

    fn path(&self) -> &Path {
        &self.dir
    }

    fn write_meta_entry(&self, name: &str, meta: &EntryMetadata) {
        let bin_path = self.dir.join(format!("{name}.bin"));
        let meta_path = self.dir.join(format!("{name}.meta"));
        fs::write(&bin_path, b"PVLT\x04placeholder").expect("write dummy bin file");
        let bytes = meta.to_json_bytes().expect("serialize schema-3 metadata");
        fs::write(&meta_path, bytes).expect("write meta file");
    }
}

impl Drop for TempVault {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn ready_outer() -> OuterLayerStatus {
    OuterLayerStatus {
        layer_name: "local-test".to_owned(),
        ready: true,
        custom_wrapper_configured: false,
        summary: "Outer layer ready".to_owned(),
        guidance: None,
    }
}

fn secret_meta(key: &str) -> SecretMetadata {
    SecretMetadata {
        key: key.to_owned(),
        kind: None,
        description: None,
        tags: Vec::new(),
        expects: None,
        attributes: BTreeMap::new(),
    }
}

fn receiver_meta(target: &str, command: &str) -> ReceiverMetadata {
    ReceiverMetadata {
        target: target.to_owned(),
        command: command.to_owned(),
        tags: Vec::new(),
        binding: SecretBinding::Keys(vec![DEFAULT_SECRET_KEY.to_owned()]),
        payload_mode: DeliveryPayloadMode::Auto,
    }
}

fn make_meta(
    kind: Option<&str>,
    description: &str,
    attributes: BTreeMap<String, String>,
    receivers: Vec<ReceiverMetadata>,
) -> EntryMetadata {
    let has_receivers = !receivers.is_empty();
    let first_target = receivers.first().map(|r| r.target.clone());
    let first_cmd = receivers.first().map(|r| r.command.clone());
    EntryMetadata {
        schema: 3,
        format: Some("pin-vault4".to_owned()),
        receiver_present: Some(has_receivers),
        receiver_command: first_cmd,
        kind: kind.map(str::to_owned),
        description: Some(description.to_owned()),
        tags: Vec::new(),
        expects: None,
        receiver_target: first_target,
        secrets: vec![secret_meta(DEFAULT_SECRET_KEY)],
        attributes,
        receivers,
    }
}

fn seed_encrypted_note(vault_dir: &Path, name: &str, pin_str: &str, body: &str) {
    let outer = NoopOuterLayer;
    let pin = PinBuffer::new(pin_str.as_bytes().to_vec());
    let record = DecryptedRecord {
        format: EntryFormat::PinVault4,
        secrets: vec![SecretItem {
            key: DEFAULT_SECRET_KEY.to_owned(),
            value: SecretBytes::new(body.as_bytes().to_vec()).expect("valid note secret bytes"),
            note: Zeroizing::new(String::new()),
        }],
        receivers: Vec::new(),
        note: Zeroizing::new(String::new()),
    };
    let meta = make_meta(
        Some(KIND_NOTE),
        "Encrypted standalone note",
        BTreeMap::new(),
        Vec::new(),
    );
    encrypt_and_store_record(vault_dir, name, &pin, &record, &meta, &outer)
        .expect("seed encrypted standalone note");
}

fn populate_four_category_vault(vault: &TempVault) {
    // 1. Standalone note entry.
    vault.write_meta_entry(
        "recovery-note",
        &make_meta(
            Some(KIND_NOTE),
            "Offline recovery kit",
            BTreeMap::new(),
            Vec::new(),
        ),
    );

    // 2. Pure secret entry.
    vault.write_meta_entry(
        "api-token",
        &make_meta(
            Some("token"),
            "Standalone API token",
            BTreeMap::new(),
            Vec::new(),
        ),
    );

    // 3. Connected app entry (has receiver).
    vault.write_meta_entry(
        "deploy-app",
        &make_meta(
            Some("token"),
            "Deploy bot credential",
            BTreeMap::new(),
            vec![receiver_meta("deploy-bot", "deploy-bot login")],
        ),
    );

    // 4. Login entry (has service + login attributes).
    let mut login_attrs = BTreeMap::new();
    login_attrs.insert(ATTR_SERVICE.to_owned(), "git.example.test".to_owned());
    login_attrs.insert(ATTR_LOGIN.to_owned(), "alice-work".to_owned());
    vault.write_meta_entry(
        "github-work",
        &make_meta(None, "Work account", login_attrs, Vec::new()),
    );
}

fn walk_shapes(shapes: &[ClippedShape], f: &mut impl FnMut(Rect, &Shape)) {
    fn recurse(clip: Rect, shape: &Shape, f: &mut impl FnMut(Rect, &Shape)) {
        if let Shape::Vec(nested) = shape {
            for child in nested {
                recurse(clip, child, f);
            }
            return;
        }
        f(clip, shape);
    }
    for ClippedShape { clip_rect, shape } in shapes {
        recurse(*clip_rect, shape, f);
    }
}

fn collect_texts(shapes: &[ClippedShape]) -> TextRects {
    let mut out = Vec::new();
    walk_shapes(shapes, &mut |_clip, shape| {
        if let Shape::Text(text_shape) = shape {
            let s = text_shape.galley.text().trim();
            if !s.is_empty() {
                out.push((s.to_owned(), text_shape.visual_bounding_rect()));
            }
        }
    });
    out
}

fn click_events(pos: Pos2) -> Vec<Event> {
    vec![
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
    ]
}

fn find_exact_text_rect(texts: &[(String, Rect)], exact: &str) -> Option<Rect> {
    texts
        .iter()
        .find(|(t, _)| t.trim() == exact)
        .map(|(_, rect)| *rect)
}

fn find_a11y_rect(controls: &[(String, Rect)], predicate: impl Fn(&str) -> bool) -> Option<Rect> {
    controls
        .iter()
        .find(|(label, _)| predicate(&label.to_ascii_lowercase()))
        .map(|(_, rect)| *rect)
}

fn run_home_frame(
    ctx: &Context,
    state: &mut VaultUiState,
    home_state: &mut HomeListState,
    outer: &OuterLayerStatus,
    events: Vec<Event>,
) -> ModalFrame {
    let size = Vec2::new(1280.0, 884.0);
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    ctx.set_pixels_per_point(1.0);
    let p: Palette = apply_kit_theme(ctx, ThemePreference::Light);
    let mut focus_armed = false;

    let out = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        },
        |ctx| {
            render_home_screen(ctx, state, home_state, &p, outer, &mut focus_armed);
        },
    );

    (collect_texts(&out.shapes), recorded_a11y_controls(ctx))
}

fn click_home_point(
    ctx: &Context,
    state: &mut VaultUiState,
    home_state: &mut HomeListState,
    outer: &OuterLayerStatus,
    pos: Pos2,
) -> ModalFrame {
    let press = vec![
        Event::PointerMoved(pos),
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        },
    ];
    let _ = run_home_frame(ctx, state, home_state, outer, press);
    let release = vec![Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    }];
    let _ = run_home_frame(ctx, state, home_state, outer, release);
    run_home_frame(ctx, state, home_state, outer, Vec::new())
}

fn run_inspector_frame(ctx: &Context, state: &mut VaultUiState) -> TextRects {
    let size = Vec2::new(1280.0, 884.0);
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    ctx.set_pixels_per_point(1.0);
    let p: Palette = apply_kit_theme(ctx, ThemePreference::Light);
    let mut focus_armed = false;
    let now = Instant::now();

    for _ in 0..2 {
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let _ = render_entry_inspector(ctx, state, &p, now, &mut focus_armed);
            },
        );
    }

    let out = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |ctx| {
            let _ = render_entry_inspector(ctx, state, &p, now, &mut focus_armed);
        },
    );

    collect_texts(&out.shapes)
}

fn run_add_modal_frame(
    ctx: &Context,
    state: &mut VaultUiState,
    outer: &dyn OuterLayer,
    events: Vec<Event>,
) -> ModalFrame {
    let size = Vec2::new(1024.0, 820.0);
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    ctx.set_pixels_per_point(1.0);
    let palette = apply_kit_theme(ctx, ThemePreference::Dark);
    let mut focus_armed = false;

    let out = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE.fill(palette.surface))
                .show(ctx, |_ui| {});
            render_add_entry_modal(ctx, state, &palette, outer, &mut focus_armed);
        },
    );

    (collect_texts(&out.shapes), recorded_a11y_controls(ctx))
}

fn run_update_modal_frame(
    ctx: &Context,
    state: &mut VaultUiState,
    outer: &dyn OuterLayer,
    events: Vec<Event>,
) -> ModalFrame {
    let size = Vec2::new(1024.0, 820.0);
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    ctx.set_pixels_per_point(1.0);
    let palette = apply_kit_theme(ctx, ThemePreference::Dark);
    let mut focus_armed = false;

    let out = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE.fill(palette.surface))
                .show(ctx, |_ui| {});
            render_update_entry_modal(ctx, state, &palette, outer, &mut focus_armed);
        },
    );

    (collect_texts(&out.shapes), recorded_a11y_controls(ctx))
}

#[test]
fn kind_note_constant_enums_and_is_note_entry_predicate() {
    assert_eq!(KIND_NOTE, "note", "KIND_NOTE must equal \"note\"");

    // Verify enum variants exist and are distinct.
    let filters = [
        MasterFilter::All,
        MasterFilter::Apps,
        MasterFilter::Logins,
        MasterFilter::Notes,
    ];
    assert_eq!(filters.len(), 4);
    assert_ne!(MasterFilter::Notes, MasterFilter::All);
    assert_ne!(MasterFilter::Notes, MasterFilter::Apps);
    assert_ne!(MasterFilter::Notes, MasterFilter::Logins);

    let modes = [AddEntryMode::Secret, AddEntryMode::Login, AddEntryMode::Note];
    assert_eq!(modes.len(), 3);
    assert_ne!(AddEntryMode::Note, AddEntryMode::Secret);
    assert_ne!(AddEntryMode::Note, AddEntryMode::Login);

    let vault = TempVault::new("predicate");

    // True case: kind = "note", no login attributes, no receivers.
    vault.write_meta_entry(
        "pure-note",
        &make_meta(Some(KIND_NOTE), "Pure standalone note", BTreeMap::new(), Vec::new()),
    );

    // False case 1: regular secret (kind != "note").
    vault.write_meta_entry(
        "regular-secret",
        &make_meta(Some("token"), "Regular token", BTreeMap::new(), Vec::new()),
    );

    // False case 2: kind = "note" WITH login attribute.
    let mut login_attrs = BTreeMap::new();
    login_attrs.insert(ATTR_LOGIN.to_owned(), "user@example.test".to_owned());
    vault.write_meta_entry(
        "note-with-login",
        &make_meta(Some(KIND_NOTE), "Login entry", login_attrs, Vec::new()),
    );

    // False case 3: kind = "note" WITH service attribute.
    let mut service_attrs = BTreeMap::new();
    service_attrs.insert(ATTR_SERVICE.to_owned(), "notes.example.test".to_owned());
    vault.write_meta_entry(
        "note-with-service",
        &make_meta(Some(KIND_NOTE), "Service entry", service_attrs, Vec::new()),
    );

    // False case 4: kind = "note" WITH a receiver.
    vault.write_meta_entry(
        "note-with-receiver",
        &make_meta(
            Some(KIND_NOTE),
            "Receiver entry",
            BTreeMap::new(),
            vec![receiver_meta("cli-app", "cli-app ingest")],
        ),
    );

    let state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault");
    assert!(
        state.is_note_entry("pure-note"),
        "entry with kind=\"note\", no login attrs, and no receivers must be a note entry"
    );
    assert!(
        !state.is_note_entry("regular-secret"),
        "regular secret must not be classified as a note entry"
    );
    assert!(
        !state.is_note_entry("note-with-login"),
        "entry with login attribute must not be classified as a note entry"
    );
    assert!(
        !state.is_note_entry("note-with-service"),
        "entry with service attribute must not be classified as a note entry"
    );
    assert!(
        !state.is_note_entry("note-with-receiver"),
        "entry with receivers must not be classified as a note entry"
    );
    assert!(
        !state.is_note_entry("nonexistent-entry"),
        "missing entry must return false for is_note_entry"
    );
}

#[test]
fn add_entry_mode_note_creates_encrypted_multiline_note_without_meta_leak() {
    let vault = TempVault::new("create-note");
    let outer = NoopOuterLayer;
    let pin_str = "12345678";
    let multiline_body = "line 1\nline 2\nline 3";

    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load empty vault");
    state.open_add_dialog();

    if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
        form.mode = AddEntryMode::Note;
        form.name = "backup-codes".to_owned();
        form.note = Zeroizing::new(multiline_body.to_owned());
        // Deliberately leave secret and receivers empty.
        assert!(form.secret.is_empty());
        assert!(form.receivers.is_empty());
    } else {
        panic!("expected ActiveDialog::AddEntry");
    }

    state
        .advance_add_entry()
        .expect("AddEntryMode::Note must advance to PIN step without secret or receivers");

    if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
        assert_eq!(form.step, DialogStep::Pin);
        form.pin = Zeroizing::new(pin_str.to_owned());
        form.confirm_pin = Zeroizing::new(pin_str.to_owned());
    } else {
        panic!("expected ActiveDialog::AddEntry in Pin step");
    }

    state
        .submit_add_entry(&outer)
        .expect("submitting AddEntryMode::Note must succeed");

    // Verify .meta on disk has kind == "note" and zero note text.
    let meta_path = vault.path().join("backup-codes.meta");
    let raw_meta = fs::read_to_string(&meta_path).expect("read backup-codes.meta");
    assert!(
        !raw_meta.contains("line 1")
            && !raw_meta.contains("line 2")
            && !raw_meta.contains("line 3"),
        "standalone note plaintext must never appear in .meta; raw_meta={raw_meta}"
    );

    let info = state
        .entries
        .iter()
        .find(|e| e.name == "backup-codes")
        .expect("backup-codes must be loaded in VaultUiState::entries");
    assert_eq!(
        info.kind.as_deref(),
        Some(KIND_NOTE),
        "VaultEntryInfo.kind must be Some(\"note\")"
    );
    let info_debug = format!("{info:?}");
    assert!(
        !info_debug.contains("line 1") && !info_debug.contains("line 2"),
        "VaultEntryInfo must never contain note plaintext; info={info_debug}"
    );
    assert!(
        state.is_note_entry("backup-codes"),
        "created standalone note must satisfy is_note_entry"
    );

    // Decrypt directly via pin-vault-core and verify storage layout.
    let pin = PinBuffer::new(pin_str.as_bytes().to_vec());
    let rec = decrypt_entry_record(vault.path(), "backup-codes", &pin, &outer)
        .expect("decrypt standalone note via pin-vault-core");
    assert_eq!(rec.secrets.len(), 1, "standalone note must store 1 secret item");
    assert_eq!(
        std::str::from_utf8(rec.secrets[0].value.as_bytes()).expect("valid utf8 note"),
        multiline_body,
        "standalone note body must be stored in secrets[0].value"
    );
    assert_eq!(
        rec.note.as_str(),
        "",
        "standalone note must leave rec.note empty"
    );

    // Unlock via GUI view flow and verify viewed.secret_utf8 matches exact multiline body.
    state.select_entry(Some("backup-codes".to_owned()));
    state.open_view_secret_prompt();
    if let ActiveDialog::ViewSecretPrompt { ref mut pin, .. } = state.active_dialog {
        *pin = Zeroizing::new(pin_str.to_owned());
    }
    state
        .submit_view_secret_prompt(&outer, Instant::now())
        .expect("view standalone note");
    let viewed = state
        .viewed_secret
        .as_ref()
        .expect("viewed_secret must be populated");
    assert_eq!(
        viewed.secret_utf8.as_deref().map(String::as_str),
        Some(multiline_body),
        "viewed.secret_utf8 must contain the exact multiline note body"
    );
}

#[test]
fn home_filter_bar_renders_four_single_row_chips_filters_notes_and_preselects_add_mode() {
    let vault = TempVault::new("home-filter");
    populate_four_category_vault(&vault);
    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault");
    let mut home_state = HomeListState::new();
    let outer = ready_outer();
    let ctx = Context::default();

    let _ = run_home_frame(&ctx, &mut state, &mut home_state, &outer, Vec::new());
    let (texts, _controls) = run_home_frame(&ctx, &mut state, &mut home_state, &outer, Vec::new());

    let all_rect = find_exact_text_rect(&texts, "All")
        .unwrap_or_else(|| panic!("Home filter bar must render \"All\" chip; texts={texts:?}"));
    let apps_rect = find_exact_text_rect(&texts, "Apps")
        .unwrap_or_else(|| panic!("Home filter bar must render \"Apps\" chip; texts={texts:?}"));
    let logins_rect = find_exact_text_rect(&texts, "Logins")
        .unwrap_or_else(|| panic!("Home filter bar must render \"Logins\" chip; texts={texts:?}"));
    let notes_rect = find_exact_text_rect(&texts, "Notes")
        .unwrap_or_else(|| panic!("Home filter bar must render \"Notes\" chip; texts={texts:?}"));

    // All 4 chips must sit on a single horizontal row.
    let base_y = all_rect.center().y;
    for (label, rect) in [
        ("Apps", apps_rect),
        ("Logins", logins_rect),
        ("Notes", notes_rect),
    ] {
        assert!(
            (rect.center().y - base_y).abs() <= 4.0,
            "filter chip {label:?} at y={} must stay on the same single row as All (y={base_y})",
            rect.center().y
        );
    }

    // Click "Notes" chip and verify filtering.
    let (notes_texts, notes_controls) =
        click_home_point(&ctx, &mut state, &mut home_state, &outer, notes_rect.center());

    assert_eq!(
        home_state.master_filter,
        MasterFilter::Notes,
        "clicking \"Notes\" chip must select MasterFilter::Notes"
    );

    let filtered: Vec<&str> = home_state
        .filtered_master_entries(&state)
        .into_iter()
        .map(|e| e.name.as_str())
        .collect();
    assert_eq!(
        filtered,
        vec!["recovery-note"],
        "MasterFilter::Notes must filter to standalone Note entries only"
    );
    assert!(
        notes_texts.iter().any(|(t, _)| t.contains("recovery-note")),
        "Notes filter must render standalone note entry"
    );
    assert!(
        !notes_texts.iter().any(|(t, _)| t.contains("api-token")),
        "Notes filter must exclude regular secrets"
    );
    assert!(
        !notes_texts.iter().any(|(t, _)| t.contains("deploy-app")),
        "Notes filter must exclude connected app entries"
    );
    assert!(
        !notes_texts.iter().any(|(t, _)| t.contains("github-work")),
        "Notes filter must exclude login entries"
    );

    // Opening Add Entry while on Notes filter must pre-select AddEntryMode::Note.
    let add_rect = find_a11y_rect(&notes_controls, |l| l == "add")
        .unwrap_or_else(|| panic!("Home screen must expose Add icon button; controls={notes_controls:?}"));
    let _ = click_home_point(&ctx, &mut state, &mut home_state, &outer, add_rect.center());

    match &state.active_dialog {
        ActiveDialog::AddEntry(form) => {
            assert_eq!(
                form.mode,
                AddEntryMode::Note,
                "opening Add Entry while MasterFilter::Notes is active must pre-select AddEntryMode::Note"
            );
        }
        _ => panic!("clicking Add button on Home screen must open ActiveDialog::AddEntry"),
    }
}

#[test]
fn standalone_note_inspector_locked_and_unlocked_and_copy_viewed_note() {
    let vault = TempVault::new("note-inspector");
    let pin_str = "12345678";
    let body = "alpha line 1\nbeta line 2\ngamma line 3";
    seed_encrypted_note(vault.path(), "recovery-kit", pin_str, body);
    let outer = NoopOuterLayer;
    let ctx = Context::default();

    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault");
    state.select_entry(Some("recovery-kit".to_owned()));
    state.inspector_open = true;

    // 1. Locked inspector state.
    let locked_texts = run_inspector_frame(&ctx, &mut state);
    assert!(
        locked_texts.iter().any(|(t, _)| t.contains("Secret note")),
        "locked Note inspector must render \"Secret note\"; texts={locked_texts:?}"
    );
    assert!(
        locked_texts.iter().any(|(t, _)| t.contains("Locked")),
        "locked Note inspector must render \"Locked\" overlay; texts={locked_texts:?}"
    );
    assert!(
        !locked_texts.iter().any(|(t, _)| t.contains("alpha line 1")),
        "locked Note inspector must never leak note plaintext"
    );
    assert!(
        !locked_texts.iter().any(|(t, _)| t.contains("Connected apps")),
        "Note inspector must omit \"Connected apps\""
    );
    assert!(
        !locked_texts.iter().any(|(t, _)| t.contains("Send to apps")),
        "Note inspector must omit \"Send to apps\""
    );

    // 2. Unlock note and inspect unlocked state.
    let now = Instant::now();
    state.open_view_secret_prompt();
    if let ActiveDialog::ViewSecretPrompt { ref mut pin, .. } = state.active_dialog {
        *pin = Zeroizing::new(pin_str.to_owned());
    }
    state
        .submit_view_secret_prompt(&outer, now)
        .expect("unlock standalone note");

    let unlocked_texts = run_inspector_frame(&ctx, &mut state);
    assert!(
        unlocked_texts.iter().any(|(t, _)| t.contains("alpha line 1")),
        "unlocked Note inspector must render multiline note body from viewed.secret_utf8; texts={unlocked_texts:?}"
    );
    assert!(
        unlocked_texts.iter().any(|(t, _)| t.contains("beta line 2")),
        "unlocked Note inspector must render second line of multiline note; texts={unlocked_texts:?}"
    );
    assert!(
        unlocked_texts.iter().any(|(t, _)| t.contains("Copy note")),
        "unlocked Note inspector must render \"Copy note\" button; texts={unlocked_texts:?}"
    );
    assert!(
        !unlocked_texts.iter().any(|(t, _)| t.contains("Connected apps")),
        "unlocked Note inspector must omit \"Connected apps\""
    );
    assert!(
        !unlocked_texts.iter().any(|(t, _)| t.contains("Send to apps")),
        "unlocked Note inspector must omit \"Send to apps\""
    );

    // 3. copy_viewed_note returns exact decrypted multiline body from viewed.secret_utf8.
    let copied = state.copy_viewed_note(now);
    assert_eq!(
        copied.as_deref(),
        Some(body),
        "copy_viewed_note must return the decrypted multiline note from viewed.secret_utf8"
    );
    assert!(
        state.clipboard_dirty,
        "copy_viewed_note must mark clipboard dirty for auto-clear"
    );
}

#[test]
fn standalone_note_edit_entry_prefill_inline_unlock_layout_validation_and_multiline_save() {
    let vault = TempVault::new("note-edit");
    let pin_str = "12345678";
    let initial_body = "first line\nsecond line";
    seed_encrypted_note(vault.path(), "ssh-recovery", pin_str, initial_body);
    let outer = NoopOuterLayer;
    let ctx = Context::default();

    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault");
    state.select_entry(Some("ssh-recovery".to_owned()));

    // 1. Open Edit Entry while locked -> is_note_entry == true, Locked, no Delete icon, no Receivers/Replace secret.
    state.open_update_dialog();
    match &state.active_dialog {
        ActiveDialog::UpdateEntry(form) => {
            assert!(
                form.is_note_entry,
                "UpdateEntryForm must set is_note_entry == true for standalone Note"
            );
            assert_eq!(form.note_state, NoteEditState::Locked);
        }
        _ => panic!("expected ActiveDialog::UpdateEntry"),
    }

    let _ = run_update_modal_frame(&ctx, &mut state, &outer, Vec::new());
    let (texts, controls) = run_update_modal_frame(&ctx, &mut state, &outer, Vec::new());

    assert!(
        texts.iter().any(|(t, _)| t.contains("Secret note")),
        "standalone Note Edit modal must render \"Secret note\"; texts={texts:?}"
    );
    assert!(
        texts.iter().any(|(t, _)| t.contains("Locked")),
        "locked standalone Note Edit modal must render \"Locked\" overlay; texts={texts:?}"
    );
    assert!(
        find_a11y_rect(&controls, |l| l.contains("delete") || l.contains("clear")).is_none(),
        "standalone Note Edit modal must hide Delete icon (can_clear == false); controls={controls:?}"
    );
    assert!(
        !texts.iter().any(|(t, _)| t.contains("Receiver commands")),
        "standalone Note Edit modal must hide \"Receiver commands\"; texts={texts:?}"
    );
    assert!(
        !texts.iter().any(|(t, _)| t.contains("Replace secret value")),
        "standalone Note Edit modal must hide \"Replace secret value\"; texts={texts:?}"
    );

    // 2. Inline unlock reads secrets[0].value into form.note.
    if let ActiveDialog::UpdateEntry(ref mut form) = state.active_dialog {
        form.begin_note_unlock();
        form.note_unlock_pin = Zeroizing::new(pin_str.to_owned());
    } else {
        panic!("expected ActiveDialog::UpdateEntry");
    }
    state
        .submit_unlock_edit_note(&outer)
        .expect("inline unlock on standalone Note must succeed");

    match &state.active_dialog {
        ActiveDialog::UpdateEntry(form) => {
            assert_eq!(form.note_state, NoteEditState::Unlocked);
            assert_eq!(
                form.note.as_str(),
                initial_body,
                "inline unlock on standalone Note must load secrets[0].value into form.note"
            );
        }
        _ => panic!("expected ActiveDialog::UpdateEntry"),
    }

    // 3. Clearing body to empty/whitespace triggers inline field_errors.note validation error.
    if let ActiveDialog::UpdateEntry(ref mut form) = state.active_dialog {
        form.note = Zeroizing::new("   \n\t  ".to_owned());
    }
    let empty_res = state.advance_update_entry();
    assert!(
        empty_res.is_err(),
        "clearing standalone Note body to whitespace must fail validation"
    );
    match &state.active_dialog {
        ActiveDialog::UpdateEntry(form) => {
            assert_eq!(
                form.step,
                DialogStep::Form,
                "invalid empty standalone Note must stay on Form step"
            );
            assert!(
                form.field_errors.note.is_some(),
                "empty/whitespace standalone Note body must set field_errors.note"
            );
        }
        _ => panic!("expected ActiveDialog::UpdateEntry"),
    }

    // 4. Multiline edit saves cleanly to secrets[0].value with rec.note == "".
    let edited_body = "edited 1\nedited 2\nedited 3";
    if let ActiveDialog::UpdateEntry(ref mut form) = state.active_dialog {
        form.note = Zeroizing::new(edited_body.to_owned());
    }
    state
        .advance_update_entry()
        .expect("valid multiline standalone Note edit must advance to Pin step");
    if let ActiveDialog::UpdateEntry(ref mut form) = state.active_dialog {
        assert_eq!(form.step, DialogStep::Pin);
        form.pin = Zeroizing::new(pin_str.to_owned());
    }
    state
        .submit_update_entry(&outer)
        .expect("submitting multiline standalone Note edit must succeed");

    let pin = PinBuffer::new(pin_str.as_bytes().to_vec());
    let updated_rec = decrypt_entry_record(vault.path(), "ssh-recovery", &pin, &outer)
        .expect("decrypt updated standalone note");
    assert_eq!(
        std::str::from_utf8(updated_rec.secrets[0].value.as_bytes()).expect("valid utf8"),
        edited_body,
        "updated standalone Note must persist multiline text in secrets[0].value"
    );
    assert_eq!(
        updated_rec.note.as_str(),
        "",
        "updated standalone Note must keep rec.note empty"
    );

    // 5. Opening UpdateEntry when already unlocked in viewed_secret prefills form.note from viewed.secret_utf8.
    state.open_view_secret_prompt();
    if let ActiveDialog::ViewSecretPrompt { ref mut pin, .. } = state.active_dialog {
        *pin = Zeroizing::new(pin_str.to_owned());
    }
    state
        .submit_view_secret_prompt(&outer, Instant::now())
        .expect("unlock updated standalone note into viewed_secret");

    state.open_update_dialog();
    match &state.active_dialog {
        ActiveDialog::UpdateEntry(form) => {
            assert!(form.is_note_entry);
            assert_eq!(
                form.note_state,
                NoteEditState::Unlocked,
                "opening UpdateEntry for an unlocked standalone Note must start Unlocked"
            );
            assert_eq!(
                form.note.as_str(),
                edited_body,
                "opening UpdateEntry for an unlocked standalone Note must prefill form.note from viewed.secret_utf8"
            );
        }
        _ => panic!("expected ActiveDialog::UpdateEntry"),
    }
}

#[test]
fn add_entry_modal_renders_three_way_switcher_and_note_mode_fields() {
    let vault = TempVault::new("add-modal");
    let outer = NoopOuterLayer;
    let ctx = Context::default();

    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault");
    state.open_add_dialog();

    let _ = run_add_modal_frame(&ctx, &mut state, &outer, Vec::new());
    let (texts, _controls) = run_add_modal_frame(&ctx, &mut state, &outer, Vec::new());

    assert!(
        find_exact_text_rect(&texts, "Secret").is_some(),
        "Add Entry modal must render \"Secret\" switcher segment; texts={texts:?}"
    );
    assert!(
        find_exact_text_rect(&texts, "Login").is_some(),
        "Add Entry modal must render \"Login\" switcher segment; texts={texts:?}"
    );
    let note_seg_rect = find_exact_text_rect(&texts, "Note").unwrap_or_else(|| {
        panic!("Add Entry modal must render \"Note\" switcher segment; texts={texts:?}")
    });

    // Click "Note" segment to switch into AddEntryMode::Note.
    let _ = run_add_modal_frame(
        &ctx,
        &mut state,
        &outer,
        click_events(note_seg_rect.center()),
    );
    let (note_texts, _note_controls) = run_add_modal_frame(&ctx, &mut state, &outer, Vec::new());

    match &state.active_dialog {
        ActiveDialog::AddEntry(form) => {
            assert_eq!(
                form.mode,
                AddEntryMode::Note,
                "clicking \"Note\" switcher segment must set AddEntryMode::Note"
            );
        }
        _ => panic!("expected ActiveDialog::AddEntry"),
    }

    assert!(
        note_texts.iter().any(|(t, _)| t.contains("Secret note")),
        "Add Entry modal in Note mode must show \"Secret note\" multiline input; texts={note_texts:?}"
    );
    assert!(
        !note_texts.iter().any(|(t, _)| t.contains("Receiver commands")),
        "Add Entry modal in Note mode must hide \"Receiver commands\"; texts={note_texts:?}"
    );
    assert!(
        find_exact_text_rect(&note_texts, "Value").is_none(),
        "Add Entry modal in Note mode must hide \"Value\" input label; texts={note_texts:?}"
    );
}
