use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use eframe::egui;
use pin_vault_core::meta::EntryMetadata;
use pin_vault_core::storage::{encrypt_and_store_entry_receivers, ensure_vault_dir};
use pin_vault_core::{CoreError, OuterLayer, PinBuffer, ReceiverSpec, SecretBytes};
use pin_vault_gui::app::{FrameLayoutReport, ManagerApp};
use pin_vault_gui::state::{
    CoreSecretDeliverer, ManagerView, StatusBanner, ThemePreference, VaultUiState,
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
            "pv-wave2a-{label}-{}-{id}-{nanos}",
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

struct NamedOuter(&'static str);

impl OuterLayer for NamedOuter {
    fn wrap(&self, data: &[u8]) -> Result<Vec<u8>, CoreError> {
        Ok(data.to_vec())
    }

    fn unwrap(&self, data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
        Ok(Zeroizing::new(data.to_vec()))
    }

    fn layer_name(&self) -> &'static str {
        self.0
    }
}

fn seed_entry(
    vault: &Path,
    name: &str,
    description: Option<&str>,
    kind: Option<&str>,
    tags: &[&str],
    receivers: Vec<ReceiverSpec>,
) {
    let pin = PinBuffer::from_string("vault-pin-123".to_string());
    let secret = SecretBytes::new(b"top-secret-value".to_vec()).unwrap();
    let meta = EntryMetadata::new_v2(
        !receivers.is_empty(),
        kind.map(String::from),
        description.map(String::from),
        tags.iter().map(|t| (*t).to_string()).collect(),
        None,
        None,
    )
    .unwrap();
    encrypt_and_store_entry_receivers(
        vault,
        name,
        &pin,
        &receivers,
        &secret,
        "",
        &meta,
        &NamedOuter("macos-keychain"),
    )
    .unwrap();
}

fn run_frame(
    ctx: &egui::Context,
    app: &mut ManagerApp,
    width: f32,
    height: f32,
    now: Instant,
) -> (FrameLayoutReport, egui::FullOutput) {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(width, height),
        )),
        ..Default::default()
    };
    let mut report = FrameLayoutReport::default();
    let out = ctx.run(raw, |ctx| {
        report = app.render_manager_frame(ctx, now);
    });
    (report, out)
}

fn run_settled(
    ctx: &egui::Context,
    app: &mut ManagerApp,
    width: f32,
    height: f32,
    now: Instant,
) -> (FrameLayoutReport, egui::FullOutput) {
    let _ = run_frame(ctx, app, width, height, now);
    run_frame(ctx, app, width, height, now)
}

fn click_at(
    ctx: &egui::Context,
    app: &mut ManagerApp,
    width: f32,
    height: f32,
    pos: egui::Pos2,
    now: Instant,
) -> (FrameLayoutReport, egui::FullOutput) {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(width, height),
        )),
        events: vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
        ..Default::default()
    };
    let mut report = FrameLayoutReport::default();
    let out = ctx.run(raw, |ctx| {
        report = app.render_manager_frame(ctx, now);
    });
    (report, out)
}

fn collect_shape_texts(shape: &egui::epaint::Shape, out: &mut Vec<String>) {
    match shape {
        egui::epaint::Shape::Text(t) => out.push(t.galley.text().to_string()),
        egui::epaint::Shape::Vec(v) => {
            for s in v {
                collect_shape_texts(s, out);
            }
        }
        _ => {}
    }
}

fn rendered_texts(out: &egui::FullOutput) -> Vec<String> {
    let mut texts = Vec::new();
    for clipped in &out.shapes {
        collect_shape_texts(&clipped.shape, &mut texts);
    }
    texts
}

fn find_rect(report: &FrameLayoutReport, label: &str) -> egui::Rect {
    report
        .interactive_rects
        .iter()
        .find(|(l, _)| l == label)
        .map(|(_, r)| *r)
        .unwrap_or_else(|| panic!("control '{label}' not found in {:?}", report.interactive_rects))
}

fn has_control(report: &FrameLayoutReport, label: &str) -> bool {
    report.interactive_rects.iter().any(|(l, _)| l == label)
}

#[test]
fn top_bar_uses_40px_gear_icon_button_on_s1a_and_s1b() {
    let vault = TempVault::new("top-bar");
    let now = Instant::now();

    // S1a: empty vault shows only gear icon button in header and sole primary CTA.
    let state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    let mut app = ManagerApp::new_headless(
        state,
        Box::new(NamedOuter("macos-keychain")),
        Box::new(CoreSecretDeliverer),
    );
    let ctx = egui::Context::default();
    let (s1a_rep, s1a_out) = run_settled(&ctx, &mut app, 960.0, 620.0, now);

    assert!(
        s1a_rep.clipped_or_empty_controls.is_empty(),
        "S1a clipped: {:?}",
        s1a_rep.clipped_or_empty_controls
    );
    assert!(!has_control(&s1a_rep, "header:+ Add"));
    assert!(!has_control(&s1a_rep, "header:Unlock all"));
    assert!(has_control(&s1a_rep, "onboarding:Add first secret"));

    let gear_s1a = find_rect(&s1a_rep, "header:Settings");
    assert!(
        (gear_s1a.width() - 40.0).abs() <= 1.5 && (gear_s1a.height() - 40.0).abs() <= 1.5,
        "Settings button must be 40x40 icon button, got {gear_s1a:?}"
    );
    let s1a_texts = rendered_texts(&s1a_out);
    assert!(
        !s1a_texts.iter().any(|t| t.trim() == "Settings"),
        "KILL-1: Top bar must use gear icon instead of 'Settings' text pill, got: {s1a_texts:?}"
    );

    // S1b: populated vault shows [+ Add] [Unlock all] [Gear] left-to-right.
    seed_entry(
        vault.path(),
        "github-pat",
        Some("GitHub token"),
        Some("token"),
        &["ci"],
        vec![],
    );
    app.state.refresh().unwrap();
    let (s1b_rep, s1b_out) = run_settled(&ctx, &mut app, 960.0, 620.0, now);

    assert!(
        s1b_rep.clipped_or_empty_controls.is_empty(),
        "S1b clipped: {:?}",
        s1b_rep.clipped_or_empty_controls
    );
    let add_rect = find_rect(&s1b_rep, "header:+ Add");
    let unlock_rect = find_rect(&s1b_rep, "header:Unlock all");
    let gear_s1b = find_rect(&s1b_rep, "header:Settings");
    assert!(add_rect.center().x < unlock_rect.center().x);
    assert!(unlock_rect.center().x < gear_s1b.center().x);
    assert!(
        (gear_s1b.width() - 40.0).abs() <= 1.5 && (gear_s1b.height() - 40.0).abs() <= 1.5,
        "S1b Settings button must be 40x40 icon button, got {gear_s1b:?}"
    );
    let s1b_texts = rendered_texts(&s1b_out);
    assert!(
        !s1b_texts.iter().any(|t| t.trim() == "Settings"),
        "KILL-1: S1b top bar must not render 'Settings' text pill"
    );
}

#[test]
fn s1b_search_single_row_chips_and_entry_rows_avoid_kind_tautology() {
    let vault = TempVault::new("home-list");
    let now = Instant::now();

    seed_entry(
        vault.path(),
        "bare-token",
        None,
        Some("token"),
        &["t1", "t2"],
        vec![],
    );
    seed_entry(
        vault.path(),
        "multi-recv",
        Some("CI deploy key"),
        Some("api-key"),
        &["t3", "t4"],
        vec![
            ReceiverSpec {
                target: "vps-a".to_string(),
                argv: vec!["cat".to_string()],
                tags: vec!["t5".to_string()],
            },
            ReceiverSpec {
                target: "vps-b".to_string(),
                argv: vec!["cat".to_string()],
                tags: vec!["t6".to_string(), "t7".to_string()],
            },
        ],
    );
    seed_entry(
        vault.path(),
        "single-recv",
        None,
        None,
        &[],
        vec![ReceiverSpec {
            target: "docker-login".to_string(),
            argv: vec!["cat".to_string()],
            tags: vec![],
        }],
    );

    for (w, h, theme) in [
        (1280.0, 800.0, ThemePreference::Light),
        (720.0, 540.0, ThemePreference::Dark),
    ] {
        let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
        state.theme = theme;
        let mut app = ManagerApp::new_headless(
            state,
            Box::new(NamedOuter("macos-keychain")),
            Box::new(CoreSecretDeliverer),
        );
        let ctx = egui::Context::default();
        let (rep, out) = run_settled(&ctx, &mut app, w, h, now);

        assert!(
            rep.clipped_or_empty_controls.is_empty(),
            "S1b clipped at {w}x{h} {theme:?}: {:?}",
            rep.clipped_or_empty_controls
        );
        assert!(has_control(&rep, "home:search"));

        // Single-row chip bar: All + 5 visible tag chips + +2 more all on one Y line.
        let all_rect = find_rect(&rep, "home:chip:All");
        let more_rect = find_rect(&rep, "home:chip:more");
        assert!(
            (all_rect.center().y - more_rect.center().y).abs() <= 2.5,
            "chip bar must stay on a single row: all={all_rect:?}, more={more_rect:?}"
        );
        let tag_rects: Vec<egui::Rect> = rep
            .interactive_rects
            .iter()
            .filter(|(l, _)| l.starts_with("home:chip:tag:"))
            .map(|(_, r)| *r)
            .collect();
        assert_eq!(tag_rects.len(), 5, "expected 5 visible tag chips");
        for tr in &tag_rects {
            assert!(
                (tr.center().y - all_rect.center().y).abs() <= 2.5,
                "tag chip wrapped onto second row: {tr:?} vs {all_rect:?}"
            );
        }

        // Entry row height matches M3 62px row and avoids kind tautology.
        let bare_row = find_rect(&rep, "home:entry:bare-token");
        assert!(
            (bare_row.height() - 62.0).abs() <= 4.0,
            "m3_entry_row height should be ~62px, got {bare_row:?}"
        );

        let texts = rendered_texts(&out);
        let token_hits = texts.iter().filter(|t| t.trim() == "token").count();
        assert_eq!(
            token_hits, 1,
            "KILL-4: 'token' must appear only once (no subtitle+chip tautology), got {texts:?}"
        );
        assert!(
            texts.iter().any(|t| t.contains("Secret only")),
            "bare-token subtitle must fall back to 'Secret only': {texts:?}"
        );
        assert!(
            texts.iter().any(|t| t.contains("Delivers to docker-login")),
            "single-recv subtitle must show target summary: {texts:?}"
        );
        assert!(
            texts.iter().any(|t| t.contains("2 receivers")),
            "multi-recv must show '2 receivers' cue: {texts:?}"
        );

        // Clicking an entry opens the inspector (CJ-3).
        let _ = click_at(&ctx, &mut app, w, h, bare_row.center(), now);
        assert_eq!(app.state.selected_entry.as_deref(), Some("bare-token"));
        assert!(app.state.inspector_open);
    }
}

#[test]
fn floating_snackbar_anchors_bottom_center_and_dismisses_on_click() {
    let vault = TempVault::new("snackbar");
    seed_entry(vault.path(), "demo", Some("Demo"), None, &[], vec![]);
    let state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    let mut app = ManagerApp::new_headless(
        state,
        Box::new(NamedOuter("windows-dpapi")),
        Box::new(CoreSecretDeliverer),
    );
    let ctx = egui::Context::default();
    let t0 = Instant::now();

    let (base_rep, _) = run_settled(&ctx, &mut app, 1080.0, 720.0, t0);
    let base_central = base_rep.central_rect.expect("baseline central rect");

    app.state.status_banner = Some(StatusBanner::success("Saved entry 'demo'."));
    let (toast_rep, toast_out) = run_settled(&ctx, &mut app, 1080.0, 720.0, t0);
    let toast_central = toast_rep.central_rect.expect("toast central rect");

    assert!(
        (toast_central.min.y - base_central.min.y).abs() < 0.5,
        "CJ-5: floating snackbar must not shift central layout"
    );
    let texts = rendered_texts(&toast_out);
    assert!(texts.iter().any(|t| t.contains("Saved entry 'demo'.")));

    let dismiss = find_rect(&toast_rep, "banner:Dismiss");
    assert!(
        dismiss.center().y > 720.0 * 0.7,
        "snackbar must anchor near bottom-center, got {dismiss:?}"
    );
    let _ = click_at(&ctx, &mut app, 1080.0, 720.0, dismiss.center(), t0);
    assert!(
        app.state.status_banner.is_none(),
        "clicking snackbar dismiss X must clear status_banner"
    );
}

#[test]
fn calm_settings_s5_shows_human_outer_name_segmented_theme_and_clean_hygiene() {
    let vault = TempVault::new("settings-s5");
    seed_entry(vault.path(), "ci-key", Some("CI"), None, &[], vec![]);
    let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    state.view = ManagerView::VaultSettings;

    let mut app = ManagerApp::new_headless(
        state,
        Box::new(NamedOuter("macos-keychain")),
        Box::new(CoreSecretDeliverer),
    );
    let ctx = egui::Context::default();
    let now = Instant::now();

    let (rep, out) = run_settled(&ctx, &mut app, 960.0, 620.0, now);
    assert!(
        rep.clipped_or_empty_controls.is_empty(),
        "S5 clipped: {:?}",
        rep.clipped_or_empty_controls
    );

    // KILL-5: Human outer-layer copy, never raw IDs.
    let texts = rendered_texts(&out);
    assert!(
        texts.iter().any(|t| t.contains("macOS Keychain")),
        "KILL-5: expected human outer layer name 'macOS Keychain' in {texts:?}"
    );
    assert!(
        !texts.iter().any(|t| t.contains("macos-keychain")),
        "KILL-5: raw 'macos-keychain' must not appear in Settings: {texts:?}"
    );

    // KILL-5: Clean hygiene shows quiet 'Clean' text and hides disabled 'Clear now' button.
    assert!(
        texts.iter().any(|t| t.trim() == "Clean"),
        "KILL-5: expected quiet 'Clean' hygiene status in {texts:?}"
    );
    assert!(
        !has_control(&rep, "settings:Clear now"),
        "KILL-5: disabled 'Clear now' button must be hidden when hygiene is clean"
    );

    // KILL-5: Segmented control ordered left-to-right System | Light | Dark.
    let sys_rect = find_rect(&rep, "settings:theme:System");
    let light_rect = find_rect(&rep, "settings:theme:Light");
    let dark_rect = find_rect(&rep, "settings:theme:Dark");
    assert!(
        sys_rect.center().x < light_rect.center().x && light_rect.center().x < dark_rect.center().x,
        "segmented control must be System | Light | Dark left-to-right: sys={sys_rect:?}, light={light_rect:?}, dark={dark_rect:?}"
    );

    let _ = click_at(&ctx, &mut app, 960.0, 620.0, dark_rect.center(), now);
    assert_eq!(app.state.theme, ThemePreference::Dark);

    let (rep_dark, _) = run_settled(&ctx, &mut app, 960.0, 620.0, now);
    let light_rect2 = find_rect(&rep_dark, "settings:theme:Light");
    let _ = click_at(&ctx, &mut app, 960.0, 620.0, light_rect2.center(), now);
    assert_eq!(app.state.theme, ThemePreference::Light);

    // Active hygiene reveals 'Clear now' button and clears dirty state when clicked.
    app.state.clipboard_dirty = true;
    app.state.clipboard_clear_at = Some(now + Duration::from_secs(20));
    let (dirty_rep, _) = run_settled(&ctx, &mut app, 960.0, 620.0, now);
    let clear_rect = find_rect(&dirty_rep, "settings:Clear now");
    let _ = click_at(&ctx, &mut app, 960.0, 620.0, clear_rect.center(), now);
    assert!(!app.state.clipboard_dirty);

    // Back to vault returns to Entries.
    let back_rect = find_rect(&dirty_rep, "settings:Back to vault");
    let _ = click_at(&ctx, &mut app, 960.0, 620.0, back_rect.center(), now);
    assert_eq!(app.state.view, ManagerView::Entries);
}
