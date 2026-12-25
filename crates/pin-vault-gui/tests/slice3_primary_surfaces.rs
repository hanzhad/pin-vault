use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use eframe::egui;
use pin_vault_core::{
    encrypt_and_store_entry, encrypt_and_store_entry_receivers, CoreError, EntryMetadata,
    OuterLayer, PinBuffer, ReceiverSpec, SecretBytes,
};
use pin_vault_gui::app::{FrameLayoutReport, ManagerApp};
use pin_vault_gui::state::{
    ActiveDialog, EntryUnlockOutcome, EntryUnlockStatus, ManagerView, SecretDeliverer,
    ThemePreference, UnlockReport, VaultUiState,
};
use zeroize::Zeroizing;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);
const THEMES: [ThemePreference; 2] = [ThemePreference::Light, ThemePreference::Dark];
const SIZES: [(f32, f32); 2] = [(700.0, 440.0), (1080.0, 720.0)];

struct TempVault {
    path: PathBuf,
}

impl TempVault {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "pv-s3-{label}-{}-{nanos}-{seq}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempVault {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct MockOuter {
    name: &'static str,
}

impl OuterLayer for MockOuter {
    fn wrap(&self, data: &[u8]) -> Result<Vec<u8>, CoreError> {
        Ok(data.to_vec())
    }
    fn unwrap(&self, data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
        Ok(Zeroizing::new(data.to_vec()))
    }
    fn layer_name(&self) -> &'static str {
        self.name
    }
}

struct MockDeliverer;

impl SecretDeliverer for MockDeliverer {
    fn deliver(
        &self,
        _entry_name: &str,
        _argv: &[String],
        _secret: &SecretBytes,
    ) -> Result<(), CoreError> {
        Ok(())
    }
}

fn raw_input(width: f32, height: f32) -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(width, height),
        )),
        ..Default::default()
    }
}

fn collect_shapes_text(shapes: &[egui::epaint::ClippedShape], out: &mut Vec<String>) {
    fn visit(shape: &egui::epaint::Shape, out: &mut Vec<String>) {
        match shape {
            egui::epaint::Shape::Text(ts) => out.push(ts.galley.text().to_string()),
            egui::epaint::Shape::Vec(children) => {
                for child in children {
                    visit(child, out);
                }
            }
            _ => {}
        }
    }
    for clipped in shapes {
        visit(&clipped.shape, out);
    }
}

fn rendered_text(ctx: &egui::Context, output: &egui::FullOutput) -> String {
    let mut texts = Vec::new();
    collect_shapes_text(&output.shapes, &mut texts);
    let _ = ctx;
    texts.join("\n")
}

fn run_settled(
    ctx: &egui::Context,
    app: &mut ManagerApp,
    width: f32,
    height: f32,
    now: Instant,
) -> (FrameLayoutReport, egui::FullOutput) {
    let mut report = FrameLayoutReport::default();
    let mut out = egui::FullOutput::default();
    for _ in 0..2 {
        out = ctx.run(raw_input(width, height), |ctx| {
            report = app.render_manager_frame(ctx, now);
        });
    }
    (report, out)
}

fn new_ctx() -> egui::Context {
    let ctx = egui::Context::default();
    pin_vault_gui::kit::tokens::ensure_fonts_installed(&ctx);
    ctx
}

fn find_ui_pos_opt(ctx: &egui::Context, out: &egui::FullOutput, needle: &str) -> Option<egui::Pos2> {
    fn walk(shape: &egui::Shape, needle: &str) -> Option<egui::Pos2> {
        match shape {
            egui::Shape::Vec(v) => v.iter().find_map(|s| walk(s, needle)),
            egui::Shape::Text(t) if t.galley.text().trim() == needle => {
                Some(t.visual_bounding_rect().center())
            }
            _ => None,
        }
    }
    if let Some(pos) = out.shapes.iter().find_map(|cs| walk(&cs.shape, needle)) {
        return Some(pos);
    }
    pin_vault_gui::kit::primitives::recorded_a11y_controls(ctx)
        .into_iter()
        .find(|(label, _)| label.trim() == needle)
        .map(|(_, rect)| rect.center())
}

fn find_ui(ctx: &egui::Context, out: &egui::FullOutput, name: &str) -> egui::Pos2 {
    find_ui_pos_opt(ctx, out, name).unwrap_or_else(|| panic!("missing UI control '{name}'"))
}

fn has_ui(ctx: &egui::Context, out: &egui::FullOutput, name: &str) -> bool {
    find_ui_pos_opt(ctx, out, name).is_some()
}

fn click_at(
    ctx: &egui::Context,
    app: &mut ManagerApp,
    width: f32,
    height: f32,
    pos: egui::Pos2,
    now: Instant,
) -> (FrameLayoutReport, egui::FullOutput) {
    let mut report = FrameLayoutReport::default();
    let mut down = raw_input(width, height);
    down.events.push(egui::Event::PointerMoved(pos));
    down.events.push(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    let _ = ctx.run(down, |ctx| {
        report = app.render_manager_frame(ctx, now);
    });
    let mut up = raw_input(width, height);
    up.events.push(egui::Event::PointerMoved(pos));
    up.events.push(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    let out = ctx.run(up, |ctx| {
        report = app.render_manager_frame(ctx, now);
    });
    (report, out)
}

fn press_key(
    ctx: &egui::Context,
    app: &mut ManagerApp,
    width: f32,
    height: f32,
    key: egui::Key,
    now: Instant,
) -> FrameLayoutReport {
    let mut report = FrameLayoutReport::default();
    let mut inp = raw_input(width, height);
    inp.events.push(egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    let _ = ctx.run(inp, |ctx| {
        report = app.render_manager_frame(ctx, now);
    });
    report
}

fn seed_entry(vault_dir: &Path, name: &str, pin: &str, secret: &[u8]) {
    let outer = MockOuter { name: "mock-outer" };
    let pin_buf = PinBuffer::from_string(pin.to_string());
    let sec = SecretBytes::new(secret.to_vec()).unwrap();
    let meta = EntryMetadata::new_v2(
        false,
        Some("token".into()),
        Some("Sample token".into()),
        vec!["prod".into()],
        None,
        None,
    )
    .unwrap();
    encrypt_and_store_entry(vault_dir, name, &pin_buf, &[], &sec, "", &meta, &outer).unwrap();
}

#[test]
fn s1a_empty_vault_shows_sole_cta_and_hides_topbar_add_and_unlock() {
    let vault = TempVault::new("s1a-empty");
    let now = Instant::now();

    for theme in THEMES {
        for (w, h) in SIZES {
            let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
            state.theme = theme;
            let mut app = ManagerApp::new_headless(
                state,
                Box::new(MockOuter { name: "mock-outer" }),
                Box::new(MockDeliverer),
            );
            let ctx = new_ctx();
            let (report, out) = run_settled(&ctx, &mut app, w, h, now);

            assert!(
                report.clipped_or_empty_controls.is_empty(),
                "clipped controls at {w}x{h} {theme:?}: {:?}",
                report.clipped_or_empty_controls
            );
            assert!(has_ui(&ctx, &out, "Settings"));
            assert!(!has_ui(&ctx, &out, "Add"));
            assert!(!has_ui(&ctx, &out, "Unlock all"));
            assert!(!has_ui(&ctx, &out, "Refresh Vault"));
            assert!(!has_ui(&ctx, &out, "Vault & Settings"));

            let text = rendered_text(&ctx, &out);
            assert!(text.contains("pin-vault"), "missing brand in:\n{text}");
            assert!(text.contains("Your local vault is ready"), "missing S1a headline in:\n{text}");
            assert!(
                text.contains("Add first secret"),
                "missing sole CTA in:\n{text}"
            );
            for forbidden in [
                "Encrypted on disk",
                "Local encrypted vault",
                "Encrypted secret",
                "Zeroized on lock",
                "Outer:",
                "WSL",
                "Native",
            ] {
                assert!(
                    !text.contains(forbidden),
                    "forbidden copy '{forbidden}' found in S1a:\n{text}"
                );
            }

            let cta = find_ui(&ctx, &out, "Add first secret");
            let _ = click_at(&ctx, &mut app, w, h, cta, now);
            assert!(matches!(app.state.active_dialog, ActiveDialog::AddEntry(_)));
        }
    }
}

#[test]
fn s1a_unready_outer_layer_shows_setup_guidance() {
    let vault = TempVault::new("s1a-unready");
    let now = Instant::now();
    let state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    let mut app = ManagerApp::new_headless(
        state,
        Box::new(MockOuter {
            name: "headless-linux",
        }),
        Box::new(MockDeliverer),
    );
    let ctx = egui::Context::default();
    pin_vault_gui::kit::tokens::ensure_fonts_installed(&ctx);
    let (report, out) = run_settled(&ctx, &mut app, 700.0, 440.0, now);
    assert!(
        report.clipped_or_empty_controls.is_empty(),
        "clipped controls: {:?}",
        report.clipped_or_empty_controls
    );
    let text = rendered_text(&ctx, &out);
    assert!(
        text.contains("PIN_VAULT_WRAP"),
        "expected PIN_VAULT_WRAP setup guidance in:\n{text}"
    );
}

#[test]
fn topbar_populated_and_settings_esc_navigation() {
    let vault = TempVault::new("topbar-pop");
    seed_entry(vault.path(), "ci-token", "vault-pin-123", b"tok-123");
    let now = Instant::now();
    let state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    let mut app = ManagerApp::new_headless(
        state,
        Box::new(MockOuter { name: "mock-outer" }),
        Box::new(MockDeliverer),
    );
    let ctx = new_ctx();
    let (report, out) = run_settled(&ctx, &mut app, 1080.0, 720.0, now);

    assert!(report.clipped_or_empty_controls.is_empty());
    assert!(has_ui(&ctx, &out, "Add"));
    assert!(has_ui(&ctx, &out, "All"));
    assert!(has_ui(&ctx, &out, "Settings"));

    let text = rendered_text(&ctx, &out);
    for forbidden in ["Outer:", "WSL", "Native", "Local encrypted vault"] {
        assert!(
            !text.contains(forbidden),
            "forbidden topbar copy '{forbidden}' found:\n{text}"
        );
    }

    // Open Settings via header icon button.
    let settings_pos = find_ui(&ctx, &out, "Settings");
    let _ = click_at(&ctx, &mut app, 1080.0, 720.0, settings_pos, now);
    assert_eq!(app.state.view, ManagerView::VaultSettings);

    // On Settings view, Top Bar hides Add, Unlock all, and duplicate Back button.
    let (_, settings_out) = run_settled(&ctx, &mut app, 1080.0, 720.0, now);
    assert!(!has_ui(&ctx, &settings_out, "Add"));
    assert!(!has_ui(&ctx, &settings_out, "Unlock all"));
    assert!(!has_ui(&ctx, &settings_out, "<- Back to Entries"));

    // Pressing Esc returns to Entries home.
    let _ = press_key(&ctx, &mut app, 1080.0, 720.0, egui::Key::Escape, now);
    assert_eq!(app.state.view, ManagerView::Entries);
}

#[test]
fn s1b_search_and_tag_chip_overflow_cap_cover_multi_receiver_targets_and_tags() {
    let vault = TempVault::new("s1b-home");
    let outer = MockOuter { name: "mock-outer" };
    let pin = PinBuffer::from_string("vault-pin-123".to_string());

    // Seed an entry with 2 named receivers (PR #23) carrying a receiver tag.
    let receivers = vec![
        ReceiverSpec::new(
            "ci-runner".into(),
            vec!["/bin/true".into()],
            vec!["recv-ci".into()],
        )
        .unwrap(),
        ReceiverSpec::new(
            "deploy-bot".into(),
            vec!["/bin/true".into()],
            vec!["tag-f".into()],
        )
        .unwrap(),
    ];
    let meta = EntryMetadata::new_v2(
        true,
        Some("token".into()),
        Some("Shared automation token".into()),
        vec!["tag-a".into()],
        Some("PAT on stdin".into()),
        Some("ci-runner".into()),
    )
    .unwrap();
    encrypt_and_store_entry_receivers(
        vault.path(),
        "github-pat",
        &pin,
        &receivers,
        &SecretBytes::new(b"ghp_secret".to_vec()).unwrap(),
        "",
        &meta,
        &outer,
    )
    .unwrap();

    // Seed additional entries so total distinct tags = 7 (> 5 cap).
    for (name, tag) in [
        ("db-pass", "tag-b"),
        ("ssh-key", "tag-c"),
        ("api-key", "tag-d"),
        ("npm-tok", "tag-e"),
    ] {
        let m = EntryMetadata::new_v2(
            false,
            Some("password".into()),
            Some("Entry description".into()),
            vec![tag.into()],
            None,
            None,
        )
        .unwrap();
        encrypt_and_store_entry(
            vault.path(),
            name,
            &pin,
            &[],
            &SecretBytes::new(b"val".to_vec()).unwrap(),
            "",
            &m,
            &outer,
        )
        .unwrap();
    }

    let now = Instant::now();
    for theme in THEMES {
        for (w, h) in SIZES {
            let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
            state.theme = theme;
            let mut app = ManagerApp::new_headless(
                state,
                Box::new(MockOuter { name: "mock-outer" }),
                Box::new(MockDeliverer),
            );
            let ctx = new_ctx();
            let (report, out) = run_settled(&ctx, &mut app, w, h, now);

            assert!(
                report.clipped_or_empty_controls.is_empty(),
                "S1b clipped at {w}x{h} {theme:?}: {:?}",
                report.clipped_or_empty_controls
            );
            assert!(report.central_rect.is_some());
            assert!(report.sidebar_rect.is_none());
            assert!(has_ui(&ctx, &out, "All"));
            assert!(has_ui(&ctx, &out, "Apps"));

            let text = rendered_text(&ctx, &out);
            assert!(text.contains("api-key"), "missing entry in:\n{text}");
            if h >= 700.0 {
                assert!(text.contains("github-pat"), "missing github-pat in:\n{text}");
                assert!(
                    text.contains("2 connected apps"),
                    "missing compact multi-receiver summary in:\n{text}"
                );
            }
            assert!(text.contains("Logins"), "missing Logins chip in:\n{text}");
            for forbidden in [
                "Encrypted on disk",
                "Local encrypted vault",
                "Encrypted secret",
                "Zeroized on lock",
            ] {
                assert!(
                    !text.contains(forbidden),
                    "forbidden copy '{forbidden}' in S1b:\n{text}"
                );
            }

            // Search by PR #23 receiver target name.
            app.state.search_text = "ci-runner".to_string();
            assert_eq!(app.state.filtered_entries().len(), 1);
            assert_eq!(app.state.filtered_entries()[0].name, "github-pat");

            // Search by PR #23 receiver tag.
            app.state.search_text = "recv-ci".to_string();
            assert_eq!(app.state.filtered_entries().len(), 1);

            // Empty search state renders Clear filters button.
            app.state.search_text = "no-such-entry-xyz".to_string();
            let (_, empty_out) = run_settled(&ctx, &mut app, w, h, now);
            assert!(rendered_text(&ctx, &empty_out).contains("No matching entries"));
            let clear_pos = find_ui(&ctx, &empty_out, "Clear filters");
            let _ = click_at(&ctx, &mut app, w, h, clear_pos, now);
            assert!(app.state.search_text.is_empty());

            // Clicking an entry row selects it (inline detail_focus_card on wide >= 860, floating sheet on narrow < 860).
            let (_, home_out) = run_settled(&ctx, &mut app, w, h, now);
            let target_entry = if h >= 700.0 { "github-pat" } else { "db-pass" };
            let row_pos = find_ui(&ctx, &home_out, target_entry);
            let _ = click_at(&ctx, &mut app, w, h, row_pos, now);
            assert_eq!(app.state.selected_entry.as_deref(), Some(target_entry));
            if w < 860.0 {
                assert!(app.state.inspector_open);
                let (insp_rep, _) = run_settled(&ctx, &mut app, w, h, now);
                assert!(insp_rep.sidebar_rect.is_none());
                assert_eq!(insp_rep.modal_rects.len(), 1);
                let _ = press_key(&ctx, &mut app, w, h, egui::Key::Escape, now);
                assert!(!app.state.inspector_open);
            } else {
                let (insp_rep, insp_out) = run_settled(&ctx, &mut app, w, h, now);
                assert_eq!(insp_rep.modal_rects.len(), 0);
                assert!(rendered_text(&ctx, &insp_out).contains(target_entry));
            }
        }
    }
}

#[test]
fn s1b_escape_with_viewed_secret_and_unlock_report_does_not_duplicate_report_card() {
    let vault = TempVault::new("s1b-esc-report");
    let outer = MockOuter { name: "mock-outer" };
    seed_entry(vault.path(), "ci-token", "vault-pin-123", b"tok-123");
    let now = Instant::now();
    let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    state.select_entry(Some("ci-token".to_string()));
    state.inspector_open = true;
    state.open_view_secret_prompt();
    if let ActiveDialog::ViewSecretPrompt { pin: ref mut p, .. } = state.active_dialog {
        *p = Zeroizing::new("vault-pin-123".to_string());
    }
    state.submit_view_secret_prompt(&outer, now).unwrap();
    state.unlock_report = Some(UnlockReport {
        results: vec![EntryUnlockStatus {
            name: "ci-token".to_string(),
            outcome: EntryUnlockOutcome::Delivered,
        }],
    });

    let mut app = ManagerApp::new_headless(
        state,
        Box::new(MockOuter { name: "mock-outer" }),
        Box::new(MockDeliverer),
    );
    let ctx = egui::Context::default();
    pin_vault_gui::kit::tokens::ensure_fonts_installed(&ctx);
    let _ = press_key(&ctx, &mut app, 1080.0, 720.0, egui::Key::Escape, now);
    let (rep, _) = run_settled(&ctx, &mut app, 1080.0, 720.0, now);
    let dismiss_count = rep
        .interactive_rects
        .iter()
        .filter(|(label, _)| label == "report:Dismiss")
        .count();
    assert!(
        dismiss_count <= 1,
        "expected at most 1 report:Dismiss control, got {dismiss_count}: {:?}",
        rep.interactive_rects
    );
}

#[test]
fn s2a_inspector_multi_receiver_and_secret_only_actions() {
    let vault = TempVault::new("s2a-inspector");
    let outer = MockOuter { name: "mock-outer" };
    let pin = PinBuffer::from_string("vault-pin-123".to_string());

    let receivers = vec![
        ReceiverSpec::new(
            "ci-runner".into(),
            vec!["/usr/local/bin/ci-runners".into(), "unlock".into()],
            vec!["recv-ci".into()],
        )
        .unwrap(),
        ReceiverSpec::new(
            "deploy-bot".into(),
            vec!["/usr/local/bin/deploy".into(), "--stdin".into()],
            vec!["prod".into()],
        )
        .unwrap(),
    ];
    let multi_meta = EntryMetadata::new_v2(
        true,
        Some("token".into()),
        Some("Automation PAT".into()),
        vec!["github".into()],
        Some("PAT on stdin".into()),
        Some("ci-runner".into()),
    )
    .unwrap();
    encrypt_and_store_entry_receivers(
        vault.path(),
        "github-pat",
        &pin,
        &receivers,
        &SecretBytes::new(b"ghp_multi".to_vec()).unwrap(),
        "",
        &multi_meta,
        &outer,
    )
    .unwrap();

    let secret_meta = EntryMetadata::new_v2(
        false,
        Some("password".into()),
        Some("Recovery key".into()),
        vec!["backup".into()],
        None,
        None,
    )
    .unwrap();
    encrypt_and_store_entry(
        vault.path(),
        "recovery-key",
        &pin,
        &[],
        &SecretBytes::new(b"rec-secret".to_vec()).unwrap(),
        "",
        &secret_meta,
        &outer,
    )
    .unwrap();

    let now = Instant::now();
    let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    state.select_entry(Some("github-pat".to_string()));
    state.inspector_open = true;
    let mut app = ManagerApp::new_headless(
        state,
        Box::new(MockOuter { name: "mock-outer" }),
        Box::new(MockDeliverer),
    );
    let ctx = new_ctx();

    // Multi-receiver entry in Option C inline detail_focus_card at 1080x1024.
    let (rep, out) = run_settled(&ctx, &mut app, 1080.0, 1024.0, now);
    assert!(rep.clipped_or_empty_controls.is_empty());
    assert!(has_ui(&ctx, &out, "Send to apps"));
    assert!(has_ui(&ctx, &out, "Edit & more"));

    let text = rendered_text(&ctx, &out);
    assert!(text.contains("Connected apps"), "missing Connected apps section:\n{text}");
    assert!(text.contains("ci-runner"), "missing first target:\n{text}");
    assert!(text.contains("deploy-bot"), "missing second target:\n{text}");
    for forbidden in ["Encrypted on disk", "Local encrypted vault", "pin-vault4"] {
        assert!(!text.contains(forbidden), "forbidden '{forbidden}' in S2a:\n{text}");
    }

    // Secret-only entry hides Send to apps and exposes inline Reveal value + Edit & more.
    app.state.select_entry(Some("recovery-key".to_string()));
    let (sec_rep, sec_out) = run_settled(&ctx, &mut app, 1080.0, 720.0, now);
    assert!(sec_rep.clipped_or_empty_controls.is_empty());
    assert!(has_ui(&ctx, &sec_out, "Reveal value"));
    assert!(has_ui(&ctx, &sec_out, "Edit & more"));
    assert!(!has_ui(&ctx, &sec_out, "Send to apps"));

    // Expanding Edit & more reveals Edit entry and Delete entry.
    let more_pos = find_ui(&ctx, &sec_out, "Edit & more");
    let _ = click_at(&ctx, &mut app, 1080.0, 720.0, more_pos, now);
    let (_, after_more) = run_settled(&ctx, &mut app, 1080.0, 720.0, now);
    assert!(has_ui(&ctx, &after_more, "Edit entry"));
    assert!(has_ui(&ctx, &after_more, "Delete entry"));
}

#[test]
fn s2b_revealed_secret_shows_verified_receivers_single_clear_and_no_filler() {
    let vault = TempVault::new("s2b-revealed");
    let outer = MockOuter { name: "mock-outer" };
    let pin = PinBuffer::from_string("vault-pin-123".to_string());

    let receivers = vec![
        ReceiverSpec::new(
            "ci-runner".into(),
            vec!["/usr/local/bin/ci-runners".into(), "unlock".into()],
            vec!["ci".into()],
        )
        .unwrap(),
        ReceiverSpec::new(
            "pr-review".into(),
            vec!["/usr/local/bin/pr-review".into(), "--stdin".into()],
            vec!["review".into()],
        )
        .unwrap(),
    ];
    let meta = EntryMetadata::new_v2(
        true,
        Some("token".into()),
        Some("Multi-receiver PAT".into()),
        vec!["prod".into()],
        None,
        Some("ci-runner".into()),
    )
    .unwrap();
    encrypt_and_store_entry_receivers(
        vault.path(),
        "shared-pat",
        &pin,
        &receivers,
        &SecretBytes::new(b"ghp_secret_value_99".to_vec()).unwrap(),
        "rotation reminder",
        &meta,
        &outer,
    )
    .unwrap();

    let now = Instant::now();
    let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    state.select_entry(Some("shared-pat".to_string()));
    state.inspector_open = true;
    state.open_view_secret_prompt();
    if let ActiveDialog::ViewSecretPrompt { pin: ref mut p, .. } = state.active_dialog {
        *p = Zeroizing::new("vault-pin-123".to_string());
    }
    state.submit_view_secret_prompt(&outer, now).unwrap();

    let mut app = ManagerApp::new_headless(
        state,
        Box::new(MockOuter { name: "mock-outer" }),
        Box::new(MockDeliverer),
    );
    let ctx = new_ctx();
    let (rep, out) = run_settled(&ctx, &mut app, 1080.0, 1024.0, now);

    assert!(rep.clipped_or_empty_controls.is_empty());
    // Inline Reveal/Copy icon actions inside secret_value_box; Lock & clear inside Edit & more.
    assert!(has_ui(&ctx, &out, "Reveal value"));
    assert!(has_ui(&ctx, &out, "Copy value"));
    assert!(!has_ui(&ctx, &out, "Lock / Clear View"));

    let text = rendered_text(&ctx, &out);
    assert!(text.contains("Values"), "missing Values heading:\n{text}");
    assert!(text.contains("Unlocked"), "missing Unlocked badge:\n{text}");
    assert!(text.contains("ci-runner"), "missing first connected app:\n{text}");
    assert!(text.contains("pr-review"), "missing second connected app:\n{text}");
    assert!(text.contains("rotation reminder"), "missing decrypted note:\n{text}");
    for forbidden in [
        "Encrypted secret",
        "Zeroized on lock",
        "Encrypted on disk",
        "Lock view",
    ] {
        assert!(!text.contains(forbidden), "forbidden '{forbidden}' in S2b:\n{text}");
    }

    // Expanding Edit & more and clicking Lock & clear clears viewed_secret immediately.
    let more_pos = find_ui(&ctx, &out, "Edit & more");
    let _ = click_at(&ctx, &mut app, 1080.0, 1024.0, more_pos, now);
    let (_, after_more) = run_settled(&ctx, &mut app, 1080.0, 1024.0, now);
    let clear_pos = find_ui(&ctx, &after_more, "Lock & clear");
    let _ = click_at(&ctx, &mut app, 1080.0, 1024.0, clear_pos, now);
    assert!(app.state.viewed_secret.is_none());
}

#[test]
fn s5_calm_settings_appearance_repin_disabled_on_empty_and_no_wsl_switcher() {
    let vault = TempVault::new("s5-settings");
    let now = Instant::now();

    // Empty vault: Change PIN must be disabled and clicking it must not open Repin.
    let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    state.view = ManagerView::VaultSettings;
    let mut app = ManagerApp::new_headless(
        state,
        Box::new(MockOuter { name: "mock-outer" }),
        Box::new(MockDeliverer),
    );
    let ctx = new_ctx();
    let (empty_rep, empty_out) = run_settled(&ctx, &mut app, 1080.0, 720.0, now);
    assert!(empty_rep.clipped_or_empty_controls.is_empty());
    assert!(has_ui(&ctx, &empty_out, "Close dialog"));
    assert!(has_ui(&ctx, &empty_out, "Reload"));
    assert!(has_ui(&ctx, &empty_out, "Security"));
    assert!(has_ui(&ctx, &empty_out, "System"));
    assert!(has_ui(&ctx, &empty_out, "Light"));
    assert!(has_ui(&ctx, &empty_out, "Dark"));

    let text = rendered_text(&ctx, &empty_out);
    assert!(text.contains("Settings & security"), "missing Settings & security:\n{text}");
    assert!(text.contains("Vault location"), "missing Vault location:\n{text}");
    assert!(text.contains("Reload"), "missing Reload:\n{text}");
    assert!(text.contains("Change PIN"), "missing Change PIN:\n{text}");
    assert!(text.contains("Appearance"), "missing Appearance:\n{text}");
    for forbidden in ["WSL", "Native", "Encrypted on disk", "Local encrypted vault"] {
        assert!(!text.contains(forbidden), "forbidden '{forbidden}' in S5:\n{text}");
    }

    // Expanding Security disclosure and clicking disabled Change PIN button on empty vault does not open Repin dialog.
    let sec_pos = find_ui(&ctx, &empty_out, "Security");
    let _ = click_at(&ctx, &mut app, 1080.0, 720.0, sec_pos, now);
    let (_, expanded_empty) = run_settled(&ctx, &mut app, 1080.0, 720.0, now);
    let pin_pos = {
        fn walk_last(shape: &egui::Shape, needle: &str, out: &mut Option<egui::Pos2>) {
            match shape {
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk_last(s, needle, out)),
                egui::Shape::Text(t) if t.galley.text().trim() == needle => {
                    *out = Some(t.visual_bounding_rect().center());
                }
                _ => {}
            }
        }
        let mut last = None;
        for cs in &expanded_empty.shapes {
            walk_last(&cs.shape, "Change PIN", &mut last);
        }
        last.expect("Change PIN button")
    };
    let _ = click_at(&ctx, &mut app, 1080.0, 720.0, pin_pos, now);
    assert!(matches!(app.state.active_dialog, ActiveDialog::None));

    // Appearance toggle switches theme to Dark.
    let dark_pos = find_ui(&ctx, &expanded_empty, "Dark");
    let _ = click_at(&ctx, &mut app, 1080.0, 720.0, dark_pos, now);
    assert_eq!(app.state.theme, ThemePreference::Dark);

    // Populated vault: clicking Change PIN inside Security opens Repin dialog.
    seed_entry(vault.path(), "ci-token", "vault-pin-123", b"tok-123");
    app.state.refresh().unwrap();
    let (_, pop_out) = run_settled(&ctx, &mut app, 1080.0, 720.0, now);
    let pin_pos2 = {
        // Find the last Change PIN occurrence (the button inside the expanded disclosure, not the header subtitle).
        fn walk_last(shape: &egui::Shape, needle: &str, out: &mut Option<egui::Pos2>) {
            match shape {
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk_last(s, needle, out)),
                egui::Shape::Text(t) if t.galley.text().trim() == needle => {
                    *out = Some(t.visual_bounding_rect().center());
                }
                _ => {}
            }
        }
        let mut last = None;
        for cs in &pop_out.shapes {
            walk_last(&cs.shape, "Change PIN", &mut last);
        }
        last.expect("Change PIN button")
    };
    let _ = click_at(&ctx, &mut app, 1080.0, 720.0, pin_pos2, now);
    assert!(matches!(app.state.active_dialog, ActiveDialog::Repin { .. }));
    app.state.close_dialog();

    // Esc returns from Settings to Home.
    let _ = press_key(&ctx, &mut app, 1080.0, 720.0, egui::Key::Escape, now);
    assert_eq!(app.state.view, ManagerView::Entries);
}
