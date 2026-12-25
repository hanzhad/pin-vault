//! Slice 2 acceptance tests: Secret Note locked/unlocked textarea UX,
//! `locked_note_overlay` / `locked_secret_note_area` primitives,
//! `NoteEditState` transitions, inline note unlock, and Edit Entry modal flow.

#![allow(clippy::type_complexity)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use egui::epaint::ClippedShape;
use egui::{Context, Event, Id, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape, Vec2};
use pin_vault_core::memory::{PinBuffer, SecretBytes};
use pin_vault_core::meta::{EntryFormat, EntryMetadata, DEFAULT_SECRET_KEY};
use pin_vault_core::model::{DecryptedRecord, SecretItem};
use pin_vault_core::storage::encrypt_and_store_record;
use pin_vault_core::{CoreError, OuterLayer};
use pin_vault_gui::kit::primitives::{
    locked_note_overlay, locked_secret_note_area, recorded_a11y_controls, SecretNoteAreaAction,
    SecretNoteAreaProps, SecretNoteAreaState,
};
use pin_vault_gui::kit::tokens::{apply_kit_theme, ThemePreference};
use pin_vault_gui::screens::modals_entry::render_update_entry_modal;
use pin_vault_gui::state::{ActiveDialog, FieldPatch, NoteEditState, VaultUiState};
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
            "pv-slice2-{label}-{}-{nanos}-{id}",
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

fn seed_entry_with_note(
    vault_dir: &Path,
    name: &str,
    pin_str: &str,
    secret: &str,
    note: &str,
) {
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
        kind: Some("token".to_owned()),
        description: Some("Slice 2 test entry".to_owned()),
        tags: vec!["prod".to_owned()],
        expects: None,
        receiver_target: None,
        secrets: Vec::new(),
        attributes: BTreeMap::new(),
        receivers: Vec::new(),
    };
    encrypt_and_store_record(vault_dir, name, &pin, &record, &meta, &outer)
        .expect("seed encrypted entry with note");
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

fn assert_no_clipped_shapes(shapes: &[ClippedShape], screen: Rect, eps: f32) {
    walk_shapes(shapes, &mut |clip, shape| {
        if matches!(shape, Shape::Mesh(_) | Shape::Noop | Shape::Callback(_)) {
            return;
        }
        if let Shape::Rect(rect_shape) = shape {
            if rect_shape.blur_width > 0.0 {
                return;
            }
        }
        let v = shape.visual_bounding_rect();
        if !v.is_finite() || v.width() <= 0.0 || v.height() <= 0.0 || !clip.is_finite() {
            return;
        }
        assert!(
            v.min.x >= screen.min.x - eps && v.max.x <= screen.max.x + eps,
            "shape visual_rect {v:?} overflows screen horizontally {screen:?} (clip={clip:?})"
        );
        let is_unscrolled_full_viewport =
            (clip.min.y - screen.min.y).abs() <= eps && (clip.max.y - screen.max.y).abs() <= eps;
        if is_unscrolled_full_viewport {
            assert!(
                v.min.y >= screen.min.y - eps && v.max.y <= screen.max.y + eps,
                "unscrolled shape visual_rect {v:?} overflows screen vertically {screen:?}"
            );
        }
    });
}

fn collect_texts(shapes: &[ClippedShape]) -> Vec<(String, Rect)> {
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

fn find_a11y_rect(controls: &[(String, Rect)], predicate: impl Fn(&str) -> bool) -> Option<Rect> {
    controls
        .iter()
        .find(|(label, _)| predicate(&label.to_ascii_lowercase()))
        .map(|(_, rect)| *rect)
}

fn run_note_area_frame(
    ctx: &Context,
    pref: ThemePreference,
    props: SecretNoteAreaProps<'_>,
    note_buf: &mut String,
    events: Vec<Event>,
    inline_pin_text: Option<&str>,
) -> (SecretNoteAreaAction, Vec<(String, Rect)>, Vec<(String, Rect)>) {
    let size = Vec2::new(640.0, 480.0);
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    ctx.set_pixels_per_point(1.0);
    let palette = apply_kit_theme(ctx, pref);
    let mut action = SecretNoteAreaAction::default();

    let out = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE.fill(palette.surface))
                .show(ctx, |ui| {
                    action = locked_secret_note_area(
                        ui,
                        &palette,
                        Id::new("slice2_secret_note_area"),
                        props,
                        note_buf,
                        |ui| {
                            if let Some(slot_text) = inline_pin_text {
                                ui.label(slot_text);
                            }
                        },
                    );
                });
        },
    );

    assert_no_clipped_shapes(&out.shapes, screen, 2.0);
    let texts = collect_texts(&out.shapes);
    let controls = recorded_a11y_controls(ctx);
    (action, texts, controls)
}

fn run_update_modal_frame(
    ctx: &Context,
    state: &mut VaultUiState,
    outer: &dyn OuterLayer,
    events: Vec<Event>,
) -> (Vec<(String, Rect)>, Vec<(String, Rect)>) {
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

    assert_no_clipped_shapes(&out.shapes, screen, 2.0);
    (collect_texts(&out.shapes), recorded_a11y_controls(ctx))
}

#[test]
fn locked_note_overlay_renders_locked_label_with_min_height_in_both_themes() {
    for pref in [ThemePreference::Dark, ThemePreference::Light] {
        let ctx = Context::default();
        let size = Vec2::new(560.0, 320.0);
        let screen = Rect::from_min_size(Pos2::ZERO, size);
        let palette = apply_kit_theme(&ctx, pref);
        let mut allocated = Rect::NOTHING;

        let out = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE.fill(palette.surface))
                    .show(ctx, |ui| {
                        let resp =
                            locked_note_overlay(ui, &palette, Id::new("slice2_overlay"), 88.0);
                        allocated = resp.rect;
                    });
            },
        );

        assert_no_clipped_shapes(&out.shapes, screen, 2.0);
        assert!(
            allocated.height() >= 88.0,
            "{pref:?}: locked_note_overlay height {} must be >= 88.0",
            allocated.height()
        );
        let texts = collect_texts(&out.shapes);
        assert!(
            texts.iter().any(|(t, _)| t.contains("Locked")),
            "{pref:?}: locked_note_overlay must render \"Locked\"; texts={texts:?}"
        );
    }
}

#[test]
fn locked_secret_note_area_locked_state_renders_header_overlay_and_respects_can_clear() {
    let ctx = Context::default();
    let mut buf = String::new();
    let props_clearable = SecretNoteAreaProps {
        state: SecretNoteAreaState::Locked,
        can_clear: true,
        hint: "Encrypted note",
        has_error: false,
        enabled: true,
    };

    let _ = run_note_area_frame(&ctx, ThemePreference::Dark, props_clearable, &mut buf, Vec::new(), None);
    let (_, texts, controls) =
        run_note_area_frame(&ctx, ThemePreference::Dark, props_clearable, &mut buf, Vec::new(), None);

    assert!(
        texts.iter().any(|(t, _)| t.contains("Secret note")),
        "Locked state must render \"Secret note\" header; texts={texts:?}"
    );
    assert!(
        texts.iter().any(|(t, _)| t.contains("Locked")),
        "Locked state must render \"Locked\" overlay; texts={texts:?}"
    );

    let unlock_rect = find_a11y_rect(&controls, |l| l.contains("unlock"))
        .unwrap_or_else(|| panic!("Locked state must render Unlock header action; controls={controls:?}"));
    let clear_rect = find_a11y_rect(&controls, |l| l.contains("delete") || l.contains("clear"))
        .unwrap_or_else(|| panic!("Locked state with can_clear=true must render Delete action; controls={controls:?}"));

    let (unlock_action, _, _) = run_note_area_frame(
        &ctx,
        ThemePreference::Dark,
        props_clearable,
        &mut buf,
        click_events(unlock_rect.center()),
        None,
    );
    assert!(
        unlock_action.request_unlock,
        "clicking Unlock header action must set request_unlock"
    );

    let (clear_action, _, _) = run_note_area_frame(
        &ctx,
        ThemePreference::Dark,
        props_clearable,
        &mut buf,
        click_events(clear_rect.center()),
        None,
    );
    assert!(
        clear_action.request_clear,
        "clicking Delete header action must set request_clear"
    );

    // When can_clear is false, Delete icon must be hidden.
    let props_no_clear = SecretNoteAreaProps {
        can_clear: false,
        ..props_clearable
    };
    let (_, _, controls_no_clear) =
        run_note_area_frame(&ctx, ThemePreference::Light, props_no_clear, &mut buf, Vec::new(), None);
    assert!(
        find_a11y_rect(&controls_no_clear, |l| l.contains("unlock")).is_some(),
        "Locked state with can_clear=false must keep Unlock header action; controls={controls_no_clear:?}"
    );
    assert!(
        find_a11y_rect(&controls_no_clear, |l| l.contains("delete") || l.contains("clear")).is_none(),
        "Locked state with can_clear=false must hide Delete action; controls={controls_no_clear:?}"
    );
}

#[test]
fn locked_secret_note_area_unlocking_state_renders_inline_pin_slot_and_close_cancels() {
    let ctx = Context::default();
    let mut buf = String::new();
    let props = SecretNoteAreaProps {
        state: SecretNoteAreaState::Unlocking,
        can_clear: true,
        hint: "Encrypted note",
        has_error: false,
        enabled: true,
    };

    let _ = run_note_area_frame(
        &ctx,
        ThemePreference::Dark,
        props,
        &mut buf,
        Vec::new(),
        Some("Enter vault PIN inline"),
    );
    let (_, texts, controls) = run_note_area_frame(
        &ctx,
        ThemePreference::Dark,
        props,
        &mut buf,
        Vec::new(),
        Some("Enter vault PIN inline"),
    );

    assert!(
        texts.iter().any(|(t, _)| t.contains("Secret note")),
        "Unlocking state must render \"Secret note\" header; texts={texts:?}"
    );
    assert!(
        texts.iter().any(|(t, _)| t.contains("Enter vault PIN inline")),
        "Unlocking state must render inline_pin_slot content; texts={texts:?}"
    );

    let close_rect = find_a11y_rect(&controls, |l| l.contains("close") || l.contains("cancel"))
        .unwrap_or_else(|| panic!("Unlocking state must render header Close icon; controls={controls:?}"));

    let (cancel_action, _, _) = run_note_area_frame(
        &ctx,
        ThemePreference::Dark,
        props,
        &mut buf,
        click_events(close_rect.center()),
        Some("Enter vault PIN inline"),
    );
    assert!(
        cancel_action.request_cancel_unlock,
        "clicking header Close icon in Unlocking state must set request_cancel_unlock"
    );
}

#[test]
fn locked_secret_note_area_unlocked_state_renders_editable_text_area_with_lock_and_delete() {
    let ctx = Context::default();
    let mut buf = "recovery line 1\nrecovery line 2".to_owned();
    let props = SecretNoteAreaProps {
        state: SecretNoteAreaState::Unlocked,
        can_clear: true,
        hint: "Encrypted note",
        has_error: false,
        enabled: true,
    };

    let _ = run_note_area_frame(&ctx, ThemePreference::Dark, props, &mut buf, Vec::new(), None);
    let (_, texts, controls) =
        run_note_area_frame(&ctx, ThemePreference::Dark, props, &mut buf, Vec::new(), None);

    assert!(
        texts.iter().any(|(t, _)| t.contains("Secret note")),
        "Unlocked state must render \"Secret note\" header; texts={texts:?}"
    );
    assert!(
        texts.iter().any(|(t, _)| t.contains("recovery line 1")),
        "Unlocked state must render editable text_area content; texts={texts:?}"
    );

    let lock_rect = find_a11y_rect(&controls, |l| l.contains("lock") && !l.contains("unlock"))
        .unwrap_or_else(|| panic!("Unlocked state must render Lock header icon; controls={controls:?}"));
    let delete_rect = find_a11y_rect(&controls, |l| l.contains("delete") || l.contains("clear"))
        .unwrap_or_else(|| panic!("Unlocked state must render Delete header icon; controls={controls:?}"));

    let (lock_action, _, _) = run_note_area_frame(
        &ctx,
        ThemePreference::Dark,
        props,
        &mut buf,
        click_events(lock_rect.center()),
        None,
    );
    assert!(
        lock_action.request_lock,
        "clicking Lock header icon must set request_lock"
    );

    let (clear_action, _, _) = run_note_area_frame(
        &ctx,
        ThemePreference::Dark,
        props,
        &mut buf,
        click_events(delete_rect.center()),
        None,
    );
    assert!(
        clear_action.request_clear,
        "clicking Delete header icon in Unlocked state must set request_clear"
    );
}

#[test]
fn locked_secret_note_area_marked_for_clear_renders_notice_and_undo_action() {
    let ctx = Context::default();
    let mut buf = String::new();
    let props = SecretNoteAreaProps {
        state: SecretNoteAreaState::MarkedForClear,
        can_clear: true,
        hint: "Encrypted note",
        has_error: false,
        enabled: true,
    };

    let _ = run_note_area_frame(&ctx, ThemePreference::Dark, props, &mut buf, Vec::new(), None);
    let (_, texts, controls) =
        run_note_area_frame(&ctx, ThemePreference::Dark, props, &mut buf, Vec::new(), None);

    assert!(
        texts.iter().any(|(t, _)| t.contains("Note will be deleted on save.")),
        "MarkedForClear must render \"Note will be deleted on save.\"; texts={texts:?}"
    );

    let undo_rect = find_a11y_rect(&controls, |l| l.contains("undo"))
        .or_else(|| {
            texts
                .iter()
                .find(|(t, _)| t.to_ascii_lowercase().contains("undo"))
                .map(|(_, rect)| *rect)
        })
        .unwrap_or_else(|| {
            panic!("MarkedForClear must expose an Undo action; texts={texts:?}, controls={controls:?}")
        });

    let (undo_action, _, _) = run_note_area_frame(
        &ctx,
        ThemePreference::Dark,
        props,
        &mut buf,
        click_events(undo_rect.center()),
        None,
    );
    assert!(
        undo_action.request_undo_clear,
        "clicking Undo in MarkedForClear must set request_undo_clear"
    );
}

#[test]
fn update_entry_opens_locked_by_default_and_prefills_when_viewed_secret_matches() {
    let vault = TempVault::new("open-prefill");
    let pin_str = "12345678";
    let note_body = "recovery-codes-alpha-beta";
    seed_entry_with_note(vault.path(), "prod-api", pin_str, "tok-secret", note_body);
    let outer = NoopOuterLayer;

    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault");
    state.select_entry(Some("prod-api".to_owned()));
    state.open_update_dialog();

    match &state.active_dialog {
        ActiveDialog::UpdateEntry(form) => {
            assert_eq!(
                form.note_state,
                NoteEditState::Locked,
                "opening UpdateEntry on a locked entry must start in NoteEditState::Locked"
            );
            assert!(
                form.note.is_empty(),
                "locked UpdateEntry must not prefill note text"
            );
            assert_eq!(
                form.resolved_note_patch(),
                FieldPatch::Keep,
                "locked UpdateEntry must resolve note patch to FieldPatch::Keep"
            );
        }
        _ => panic!("expected ActiveDialog::UpdateEntry"),
    }

    // Decrypt the entry into viewed_secret, then reopen UpdateEntry.
    state.close_dialog();
    state.open_view_secret_prompt();
    if let ActiveDialog::ViewSecretPrompt { ref mut pin, .. } = state.active_dialog {
        *pin = Zeroizing::new(pin_str.to_owned());
    }
    state
        .submit_view_secret_prompt(&outer, Instant::now())
        .expect("decrypt entry into viewed_secret");
    assert!(
        state.viewed_secret.is_some(),
        "viewed_secret must be populated before opening UpdateEntry"
    );

    state.open_update_dialog();
    match &state.active_dialog {
        ActiveDialog::UpdateEntry(form) => {
            assert_eq!(
                form.note_state,
                NoteEditState::Unlocked,
                "opening UpdateEntry when viewed_secret matches must start in NoteEditState::Unlocked"
            );
            assert_eq!(
                form.note.as_str(),
                note_body,
                "opening UpdateEntry when viewed_secret matches must prefill form.note"
            );
        }
        _ => panic!("expected ActiveDialog::UpdateEntry"),
    }
}

#[test]
fn inline_note_unlock_handles_wrong_and_correct_pin_without_mutating_viewed_secret() {
    let vault = TempVault::new("inline-unlock");
    let pin_str = "12345678";
    let target_note = "inline-decrypted-target-note";
    seed_entry_with_note(vault.path(), "target-entry", pin_str, "tok-target", target_note);
    seed_entry_with_note(vault.path(), "other-entry", pin_str, "tok-other", "other-note");
    let outer = NoopOuterLayer;

    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault");

    // Populate viewed_secret for a different entry to verify inline unlock never mutates it.
    state.select_entry(Some("other-entry".to_owned()));
    state.open_view_secret_prompt();
    if let ActiveDialog::ViewSecretPrompt { ref mut pin, .. } = state.active_dialog {
        *pin = Zeroizing::new(pin_str.to_owned());
    }
    state
        .submit_view_secret_prompt(&outer, Instant::now())
        .expect("decrypt other-entry");

    // Open UpdateEntry for target-entry (must start Locked because viewed_secret is other-entry).
    state.select_entry(Some("target-entry".to_owned()));
    state.open_update_dialog();
    if let ActiveDialog::UpdateEntry(ref mut form) = state.active_dialog {
        assert_eq!(form.note_state, NoteEditState::Locked);
        form.begin_note_unlock();
        assert_eq!(form.note_state, NoteEditState::Unlocking);
        form.note_unlock_pin = Zeroizing::new("00000000".to_owned());
    } else {
        panic!("expected ActiveDialog::UpdateEntry");
    }

    // Wrong PIN keeps Unlocking, sets note_unlock_error, and zeroizes note_unlock_pin.
    let wrong_res = state.submit_unlock_edit_note(&outer);
    assert!(wrong_res.is_err(), "wrong PIN must fail inline note unlock");
    if let ActiveDialog::UpdateEntry(ref mut form) = state.active_dialog {
        assert_eq!(
            form.note_state,
            NoteEditState::Unlocking,
            "wrong PIN must keep NoteEditState::Unlocking"
        );
        assert!(
            form.note_unlock_error.is_some(),
            "wrong PIN must set note_unlock_error"
        );
        assert!(
            form.note_unlock_pin.is_empty(),
            "wrong PIN must zeroize note_unlock_pin"
        );
        assert!(
            form.note.is_empty(),
            "wrong PIN must not populate form.note"
        );

        // Now provide the correct PIN.
        form.note_unlock_pin = Zeroizing::new(pin_str.to_owned());
    } else {
        panic!("expected ActiveDialog::UpdateEntry");
    }

    state
        .submit_unlock_edit_note(&outer)
        .expect("correct PIN must unlock edit note");

    match &state.active_dialog {
        ActiveDialog::UpdateEntry(form) => {
            assert_eq!(
                form.note_state,
                NoteEditState::Unlocked,
                "correct PIN must transition to NoteEditState::Unlocked"
            );
            assert_eq!(
                form.note.as_str(),
                target_note,
                "correct PIN must load decrypted note into form.note"
            );
            assert!(
                form.note_unlock_pin.is_empty(),
                "correct PIN must zeroize note_unlock_pin"
            );
            assert!(
                form.note_unlock_error.is_none(),
                "correct PIN must clear note_unlock_error"
            );
        }
        _ => panic!("expected ActiveDialog::UpdateEntry"),
    }

    assert_eq!(
        state
            .viewed_secret
            .as_ref()
            .map(|v| v.entry_name.as_str()),
        Some("other-entry"),
        "submit_unlock_edit_note must not mutate viewed_secret"
    );
}

#[test]
fn update_entry_mark_clear_undo_and_lock_transitions() {
    let vault = TempVault::new("state-transitions");
    let pin_str = "12345678";
    let note_body = "initial-encrypted-note";
    seed_entry_with_note(vault.path(), "svc-note", pin_str, "tok-svc", note_body);
    let outer = NoopOuterLayer;

    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault");
    state.select_entry(Some("svc-note".to_owned()));
    state.open_update_dialog();

    // 1. Mark clear from Locked -> undo restores Locked.
    if let ActiveDialog::UpdateEntry(ref mut form) = state.active_dialog {
        assert_eq!(form.note_state, NoteEditState::Locked);
        form.mark_note_clear();
        assert_eq!(form.note_state, NoteEditState::MarkedClear);
        assert_eq!(form.resolved_note_patch(), FieldPatch::Clear);

        form.undo_note_clear();
        assert_eq!(
            form.note_state,
            NoteEditState::Locked,
            "undo_note_clear must restore Locked when note was never unlocked"
        );
        assert_eq!(form.resolved_note_patch(), FieldPatch::Keep);

        // Begin inline unlock for step 2.
        form.begin_note_unlock();
        form.note_unlock_pin = Zeroizing::new(pin_str.to_owned());
    } else {
        panic!("expected ActiveDialog::UpdateEntry");
    }

    state
        .submit_unlock_edit_note(&outer)
        .expect("unlock note for transition test");
    assert!(
        state.viewed_secret.is_none(),
        "inline unlock must leave viewed_secret None when previously None"
    );

    // 2. Mark clear from Unlocked -> undo restores Unlocked -> lock_note returns to Locked and zeroizes note.
    if let ActiveDialog::UpdateEntry(ref mut form) = state.active_dialog {
        assert_eq!(form.note_state, NoteEditState::Unlocked);
        assert_eq!(form.note.as_str(), note_body);

        form.mark_note_clear();
        assert_eq!(form.note_state, NoteEditState::MarkedClear);
        assert_eq!(form.resolved_note_patch(), FieldPatch::Clear);

        form.undo_note_clear();
        assert_eq!(
            form.note_state,
            NoteEditState::Unlocked,
            "undo_note_clear must restore Unlocked when note was previously unlocked"
        );
        assert_eq!(form.note.as_str(), note_body);

        form.note = Zeroizing::new("updated-note-content".to_owned());
        assert_eq!(
            form.resolved_note_patch(),
            FieldPatch::Set(Zeroizing::new("updated-note-content".to_owned()))
        );

        form.lock_note();
        assert_eq!(
            form.note_state,
            NoteEditState::Locked,
            "lock_note must return to NoteEditState::Locked"
        );
        assert!(
            form.note.is_empty(),
            "lock_note must zeroize form.note"
        );
        assert_eq!(
            form.resolved_note_patch(),
            FieldPatch::Keep,
            "lock_note must restore FieldPatch::Keep"
        );
    } else {
        panic!("expected ActiveDialog::UpdateEntry");
    }
}

#[test]
fn edit_entry_modal_uses_secret_note_block_and_esc_cancels_inline_unlock_without_closing() {
    let vault = TempVault::new("edit-modal-ux");
    let hidden_note = "unviewed-secret-note-do-not-leak";
    seed_entry_with_note(vault.path(), "prod-db", "12345678", "db-pass", hidden_note);
    let outer = NoopOuterLayer;
    let ctx = Context::default();

    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault");
    state.select_entry(Some("prod-db".to_owned()));
    state.open_update_dialog();

    let _ = run_update_modal_frame(&ctx, &mut state, &outer, Vec::new());
    let (texts, controls) = run_update_modal_frame(&ctx, &mut state, &outer, Vec::new());

    assert!(
        texts.iter().any(|(t, _)| t.contains("Secret note")),
        "Edit Entry modal must render direct \"Secret note\" block; texts={texts:?}"
    );
    assert!(
        texts.iter().any(|(t, _)| t.contains("Locked")),
        "Edit Entry modal must render \"Locked\" overlay for unviewed note; texts={texts:?}"
    );
    assert!(
        !texts.iter().any(|(t, _)| t.contains("Note & tags")),
        "Edit Entry modal must not render legacy \"Note & tags\" disclosure; texts={texts:?}"
    );
    for legacy in ["Keep", "Replace", "Clear"] {
        assert!(
            !texts.iter().any(|(t, _)| t == legacy),
            "Edit Entry modal must not render legacy segmented control option {legacy:?}; texts={texts:?}"
        );
    }
    assert!(
        !texts.iter().any(|(t, _)| t.contains(hidden_note)),
        "Edit Entry modal must never leak unviewed encrypted note contents"
    );

    // Clicking Unlock enters NoteEditState::Unlocking.
    let unlock_rect = find_a11y_rect(&controls, |l| l.contains("unlock"))
        .unwrap_or_else(|| panic!("Edit Entry modal must expose Unlock icon button; controls={controls:?}"));
    let _ = run_update_modal_frame(&ctx, &mut state, &outer, click_events(unlock_rect.center()));
    let _ = run_update_modal_frame(&ctx, &mut state, &outer, Vec::new());

    match &state.active_dialog {
        ActiveDialog::UpdateEntry(form) => {
            assert_eq!(
                form.note_state,
                NoteEditState::Unlocking,
                "clicking Unlock in Edit Entry modal must enter NoteEditState::Unlocking"
            );
        }
        _ => panic!("Edit Entry modal must stay open after clicking Unlock"),
    }

    // Pressing Esc in Unlocking cancels unlock back to Locked without closing the modal.
    let esc_event = vec![Event::Key {
        key: Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }];
    let _ = run_update_modal_frame(&ctx, &mut state, &outer, esc_event);

    match &state.active_dialog {
        ActiveDialog::UpdateEntry(form) => {
            assert_eq!(
                form.note_state,
                NoteEditState::Locked,
                "pressing Esc in Unlocking must cancel unlock back to NoteEditState::Locked"
            );
        }
        _ => panic!("pressing Esc in Unlocking must NOT close the Edit Entry modal"),
    }
}
