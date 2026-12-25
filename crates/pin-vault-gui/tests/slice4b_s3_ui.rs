use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use eframe::egui;
use pin_vault_core::meta::EntryMetadata;
use pin_vault_core::storage::{encrypt_and_store_entry_receivers, ensure_vault_dir};
use pin_vault_core::{CoreError, OuterLayer, PinBuffer, ReceiverSpec, SecretBytes};
use pin_vault_gui::app::{FrameLayoutReport, ManagerApp};
use pin_vault_gui::state::{
    ActiveDialog, CoreSecretDeliverer, DialogStep, ReceiverDraft, ThemePreference, VaultUiState,
};
use zeroize::Zeroizing;

static NEXT_VAULT_ID: AtomicU64 = AtomicU64::new(1);

struct TempVault {
    dir: PathBuf,
}

impl TempVault {
    fn new(label: &str) -> Self {
        let id = NEXT_VAULT_ID.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "pv-s4b-s3ui-{label}-{}-{id}-{nanos}",
            std::process::id()
        ));
        ensure_vault_dir(&dir).unwrap();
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

struct MockOuter;

impl OuterLayer for MockOuter {
    fn wrap(&self, data: &[u8]) -> Result<Vec<u8>, CoreError> {
        Ok(data.to_vec())
    }

    fn unwrap(&self, data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
        Ok(Zeroizing::new(data.to_vec()))
    }

    fn layer_name(&self) -> &'static str {
        "MockOuter"
    }
}

fn sample_receiver_cmd() -> String {
    #[cfg(windows)]
    {
        "cmd.exe /C exit 0".to_string()
    }
    #[cfg(not(windows))]
    {
        "/bin/sh -c true".to_string()
    }
}

fn collect_texts(shapes: &[egui::epaint::ClippedShape]) -> Vec<String> {
    fn walk(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            egui::Shape::Text(t) => {
                let s = t.galley.text().trim();
                if !s.is_empty() {
                    out.push(s.to_owned());
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for cs in shapes {
        walk(&cs.shape, &mut out);
    }
    out
}

fn run_frame(
    ctx: &egui::Context,
    app: &mut ManagerApp,
    width: f32,
    height: f32,
    now: Instant,
) -> (FrameLayoutReport, Vec<String>) {
    let mut report = FrameLayoutReport::default();
    let mut out = egui::FullOutput::default();
    for _ in 0..2 {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height))),
            ..Default::default()
        };
        out = ctx.run(raw, |ctx| {
            report = app.render_manager_frame(ctx, now);
        });
    }
    (report, collect_texts(&out.shapes))
}

#[test]
fn s3_add_sheet_progressive_disclosure_and_multi_receiver_layout() {
    let vault = TempVault::new("add-ui");
    let state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    let mut app = ManagerApp::new_headless(state, Box::new(MockOuter), Box::new(CoreSecretDeliverer));
    let ctx = egui::Context::default();
    pin_vault_gui::kit::tokens::ensure_fonts_installed(&ctx);
    let now = Instant::now();

    app.state.open_add_dialog();
    // Step 1 starts at Slice 6b Level 1 (quiet defaults, no Send: chips or Receiver 1 header).
    let (rep_collapsed, texts_collapsed) = run_frame(&ctx, &mut app, 960.0, 680.0, now);
    assert_eq!(rep_collapsed.modal_rects.len(), 1);
    assert!(texts_collapsed.iter().any(|t| t.contains("Receiver commands")));
    assert!(texts_collapsed.iter().any(|t| t.contains("Additional values")));
    assert!(texts_collapsed.iter().any(|t| t.contains("Note & tags")));
    assert!(!texts_collapsed.iter().any(|t| t == "Command 1"));

    // Add 2 receivers and verify no clipped controls across themes and viewports.
    if let ActiveDialog::AddEntry(ref mut f) = app.state.active_dialog {
        f.receivers = vec![
            ReceiverDraft { target: "ci".into(), command: sample_receiver_cmd(), tags_csv: "prod".into() },
            ReceiverDraft { target: "staging".into(), command: sample_receiver_cmd(), tags_csv: "dev".into() },
        ];
    }
    for theme in [ThemePreference::Light, ThemePreference::Dark] {
        app.state.theme = theme;
        for (w, h) in [(960.0, 680.0), (700.0, 520.0)] {
            let (rep, texts) = run_frame(&ctx, &mut app, w, h, now);
            assert_eq!(rep.modal_rects.len(), 1);
            assert!(
                rep.clipped_or_empty_controls.is_empty(),
                "S3 Add layout clipped at {theme:?} {w}x{h}: {:?}",
                rep.clipped_or_empty_controls
            );
            let expected_section = if h >= 600.0 { "Receiver commands" } else { "Additional values" };
            assert!(
                texts.iter().any(|t| t == expected_section),
                "missing {expected_section} disclosure at {theme:?} {w}x{h}: {texts:?}"
            );
        }
    }
}

#[test]
fn s3_edit_sheet_collapses_rotation_keeps_note_blank_and_renders_step2() {
    let vault = TempVault::new("edit-ui");
    let pin = PinBuffer::from_string("123456".into());
    let secret = SecretBytes::from_zeroizing(Zeroizing::new(b"secret-1".to_vec())).unwrap();
    let receivers = vec![
        ReceiverSpec::new("svc-a".into(), vec!["cmd".into()], vec!["ci".into()]).unwrap(),
    ];
    let meta = EntryMetadata::new_v2(
        true,
        Some("token".into()),
        Some("Deploy token".into()),
        vec!["prod".into()],
        None,
        None,
    )
    .unwrap();
    encrypt_and_store_entry_receivers(
        vault.path(),
        "deploy-pat",
        &pin,
        &receivers,
        &secret,
        "do-not-leak-note",
        &meta,
        &MockOuter,
    )
    .unwrap();

    let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    state.select_entry(Some("deploy-pat".into()));
    state.open_update_dialog();
    if let ActiveDialog::UpdateEntry(ref form) = state.active_dialog {
        assert!(form.note.is_empty());
        assert!(!form.replace_note);
    } else {
        panic!("expected UpdateEntry");
    }

    let mut app = ManagerApp::new_headless(state, Box::new(MockOuter), Box::new(CoreSecretDeliverer));
    let ctx = egui::Context::default();
    pin_vault_gui::kit::tokens::ensure_fonts_installed(&ctx);
    let now = Instant::now();

    let (rep1, texts1) = run_frame(&ctx, &mut app, 960.0, 680.0, now);
    assert_eq!(rep1.modal_rects.len(), 1);
    assert!(texts1.iter().any(|t| t.contains("Receiver commands")));
    assert!(rep1.clipped_or_empty_controls.is_empty());

    app.state.advance_update_entry().unwrap();
    if let ActiveDialog::UpdateEntry(ref form) = app.state.active_dialog {
        assert_eq!(form.step, DialogStep::Pin);
    }
    let _ = run_frame(&ctx, &mut app, 700.0, 520.0, now);
    let (rep2, texts2) = run_frame(&ctx, &mut app, 700.0, 520.0, now);
    assert_eq!(rep2.modal_rects.len(), 1);
    assert!(texts2.iter().any(|t| t == "Save changes"));
    assert!(rep2.clipped_or_empty_controls.is_empty());
}

#[test]
fn s3_section_collapse_persists_after_user_toggle() {
    let vault = TempVault::new("collapse-persist");
    let pin = PinBuffer::from_string("123456".into());
    let secret = SecretBytes::from_zeroizing(Zeroizing::new(b"secret-1".to_vec())).unwrap();
    let meta = EntryMetadata::new_v2(false, None, None, vec![], None, None).unwrap();
    encrypt_and_store_entry_receivers(vault.path(), "ci-entry", &pin, &[], &secret, "", &meta, &MockOuter).unwrap();
    let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    state.select_entry(Some("ci-entry".into()));
    let mut app = ManagerApp::new_headless(state, Box::new(MockOuter), Box::new(CoreSecretDeliverer));
    let ctx = egui::Context::default();
    pin_vault_gui::kit::tokens::ensure_fonts_installed(&ctx);
    let now = Instant::now();

    app.state.open_update_dialog();
    if let ActiveDialog::UpdateEntry(ref mut f) = app.state.active_dialog {
        f.receivers = vec![ReceiverDraft {
            target: "ci".into(),
            command: sample_receiver_cmd(),
            tags_csv: "prod".into(),
        }];
        f.receivers_section_open = true;
    }
    let (_, texts_open) = run_frame(&ctx, &mut app, 960.0, 680.0, now);
    assert!(
        texts_open.iter().any(|t| t == "ci"),
        "expected receiver target header when expanded: {texts_open:?}"
    );

    // User collapses the section; subsequent frames must keep it collapsed.
    if let ActiveDialog::UpdateEntry(ref mut f) = app.state.active_dialog {
        f.receivers_section_open = false;
    }
    let (_, texts_closed) = run_frame(&ctx, &mut app, 960.0, 680.0, now);
    if let ActiveDialog::UpdateEntry(ref f) = app.state.active_dialog {
        assert!(!f.receivers_section_open);
    }
    assert!(!texts_closed.iter().any(|t| t == "ci"));
}
