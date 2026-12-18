use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use eframe::egui;
use pin_vault_core::meta::EntryMetadata;
use pin_vault_core::storage::{encrypt_and_store_entry_receivers, ensure_vault_dir};
use pin_vault_core::{CoreError, OuterLayer, PinBuffer, SecretBytes};
use pin_vault_gui::app::{FrameLayoutReport, ManagerApp};
use pin_vault_gui::state::{
    ActiveDialog, CoreSecretDeliverer, ManagerView, StatusBanner, ThemePreference, UnlockScope,
    VaultUiState,
};
use pin_vault_gui::theme::configure_system_fonts;
use pin_vault_gui::update_check::current_app_version;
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
            "pv-visual-polish-{label}-{}-{id}-{nanos}",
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

fn rendered_texts(ctx: &egui::Context, out: &egui::FullOutput) -> Vec<String> {
    let mut texts = Vec::new();
    for clipped in ctx.tessellate(out.shapes.clone(), out.pixels_per_point) {
        let _ = clipped;
    }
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

fn seed_token_entry(dir: &Path, name: &str, description: Option<&str>) {
    let pin = PinBuffer::from_string("vault-pin-123".into());
    let secret = SecretBytes::from_zeroizing(Zeroizing::new(b"tok-secret".to_vec())).unwrap();
    let meta = EntryMetadata::new_v2(
        false,
        Some("token".into()),
        description.map(str::to_string),
        Vec::new(),
        None,
        None,
    )
    .unwrap();
    encrypt_and_store_entry_receivers(dir, name, &pin, &[], &secret, "", &meta, &MockOuter)
        .unwrap();
}

#[test]
fn topbar_action_order_is_add_unlock_settings() {
    let vault = TempVault::new("topbar-order");
    seed_token_entry(vault.path(), "ci-token", Some("CI access token"));
    let state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    let mut app =
        ManagerApp::new_headless(state, Box::new(MockOuter), Box::new(CoreSecretDeliverer));
    let ctx = egui::Context::default();
    let now = Instant::now();

    let _ = run_frame(&ctx, &mut app, 1080.0, 720.0, now);
    let (report, _) = run_frame(&ctx, &mut app, 1080.0, 720.0, now);

    assert!(
        report.clipped_or_empty_controls.is_empty(),
        "clipped: {:?}",
        report.clipped_or_empty_controls
    );
    let add_rect = find_rect(&report, "header:+ Add");
    let unlock_rect = find_rect(&report, "header:Unlock all");
    let settings_rect = find_rect(&report, "header:Settings");

    assert!(
        add_rect.center().x < unlock_rect.center().x,
        "+ Add ({add_rect:?}) must be to the left of Unlock all ({unlock_rect:?})"
    );
    assert!(
        unlock_rect.center().x < settings_rect.center().x,
        "Unlock all ({unlock_rect:?}) must be to the left of Settings ({settings_rect:?})"
    );
}

#[test]
fn status_banner_renders_as_floating_toast_and_auto_dismisses_after_4s() {
    let vault = TempVault::new("toast");
    seed_token_entry(vault.path(), "demo", Some("Demo secret"));
    let state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    let mut app =
        ManagerApp::new_headless(state, Box::new(MockOuter), Box::new(CoreSecretDeliverer));
    let ctx = egui::Context::default();
    let t0 = Instant::now();

    let _ = run_frame(&ctx, &mut app, 1080.0, 720.0, t0);
    let (baseline, _) = run_frame(&ctx, &mut app, 1080.0, 720.0, t0);
    let baseline_central = baseline.central_rect.expect("baseline central rect");

    app.state.status_banner = Some(StatusBanner::success("Added entry 'demo'."));
    let _ = run_frame(&ctx, &mut app, 1080.0, 720.0, t0);
    let (with_toast, _) = run_frame(&ctx, &mut app, 1080.0, 720.0, t0);
    let toast_central = with_toast.central_rect.expect("toast central rect");

    assert!(
        (toast_central.min.y - baseline_central.min.y).abs() < 0.5,
        "floating toast must not push down page layout: baseline={baseline_central:?}, with_toast={toast_central:?}"
    );
    let dismiss_rect = find_rect(&with_toast, "banner:Dismiss");
    assert!(
        dismiss_rect.center().y > 720.0 * 0.5,
        "toast dismiss control must be in bottom half of viewport: {dismiss_rect:?}"
    );
    assert!(app.state.has_active_timers());

    let t_after = t0 + Duration::from_secs(5);
    let _ = run_frame(&ctx, &mut app, 1080.0, 720.0, t_after);
    assert!(
        app.state.status_banner.is_none(),
        "toast must auto-dismiss after 4 seconds"
    );
}

#[test]
fn entry_row_does_not_duplicate_kind_in_subtitle_when_description_empty() {
    let vault = TempVault::new("no-dup-kind");
    seed_token_entry(vault.path(), "bare-token", None);
    let state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    let mut app =
        ManagerApp::new_headless(state, Box::new(MockOuter), Box::new(CoreSecretDeliverer));
    let ctx = egui::Context::default();
    let now = Instant::now();

    let _ = run_frame(&ctx, &mut app, 1080.0, 720.0, now);
    let (_, out) = run_frame(&ctx, &mut app, 1080.0, 720.0, now);
    let texts = rendered_texts(&ctx, &out);
    let token_occurrences = texts.iter().filter(|t| t.trim() == "token").count();
    assert_eq!(
        token_occurrences, 1,
        "kind 'token' must appear only once (chip only), got {token_occurrences} in {texts:?}"
    );
}

#[test]
fn wsl_preset_button_is_windows_only() {
    let vault = TempVault::new("wsl-gate");
    let state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    let mut app =
        ManagerApp::new_headless(state, Box::new(MockOuter), Box::new(CoreSecretDeliverer));
    let ctx = egui::Context::default();
    let now = Instant::now();

    app.state.open_add_dialog();
    if let ActiveDialog::AddEntry(ref mut f) = app.state.active_dialog {
        f.delivery_section_open = true;
    }

    let _ = run_frame(&ctx, &mut app, 960.0, 680.0, now);
    let (report, _) = run_frame(&ctx, &mut app, 960.0, 680.0, now);

    #[cfg(target_os = "windows")]
    assert!(
        has_control(&report, "modal:add:recv_wsl"),
        "+ WSL preset must be visible on Windows"
    );

    #[cfg(not(target_os = "windows"))]
    assert!(
        !has_control(&report, "modal:add:recv_wsl"),
        "+ WSL preset must be hidden on non-Windows platforms"
    );
}

#[test]
fn zero_tofu_unicode_glyphs_in_gui_sources() {
    let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let forbidden = [
        "\u{25b8}", // ▸
        "\u{25be}", // ▾
        "\u{2190}", // ←
        "\u{22ee}", // ⋮
        "\u{2715}", // ✕
        "\u{2699}", // ⚙
        "\\u{25b8}",
        "\\u{25be}",
    ];
    for entry in fs::read_dir(&src_dir).expect("read src dir") {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        let content = fs::read_to_string(&path).expect("read source file");
        for pat in forbidden {
            assert!(
                !content.contains(pat),
                "forbidden missing-glyph symbol '{pat}' found in {}",
                path.display()
            );
        }
    }
}

#[test]
fn s3_and_s4_inputs_render_cleanly_in_light_and_dark() {
    let vault = TempVault::new("inputs-bounds");
    seed_token_entry(vault.path(), "ci-token", Some("CI token"));
    let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    state.open_add_dialog();
    if let ActiveDialog::AddEntry(ref mut f) = state.active_dialog {
        f.delivery_section_open = true;
        f.org_section_open = true;
    }
    let mut app =
        ManagerApp::new_headless(state, Box::new(MockOuter), Box::new(CoreSecretDeliverer));
    let ctx = egui::Context::default();
    let now = Instant::now();

    for theme in [ThemePreference::Light, ThemePreference::Dark] {
        app.state.theme = theme;
        let _ = run_frame(&ctx, &mut app, 700.0, 440.0, now);
        let (rep, _) = run_frame(&ctx, &mut app, 700.0, 440.0, now);
        assert!(
            rep.clipped_or_empty_controls.is_empty(),
            "S3 Add clipped in {theme:?}: {:?}",
            rep.clipped_or_empty_controls
        );
    }

    app.state.close_dialog();
    for scope in [UnlockScope::ByTag, UnlockScope::ByTarget] {
        app.state.open_unlock_dialog(scope.clone());
        for theme in [ThemePreference::Light, ThemePreference::Dark] {
            app.state.theme = theme;
            let _ = run_frame(&ctx, &mut app, 700.0, 440.0, now);
            let (rep, _) = run_frame(&ctx, &mut app, 700.0, 440.0, now);
            assert!(
                rep.clipped_or_empty_controls.is_empty(),
                "S4 Unlock ({scope:?}) clipped in {theme:?}: {:?}",
                rep.clipped_or_empty_controls
            );
        }
        app.state.close_dialog();
    }
}

#[test]
fn settings_displays_current_app_version_and_no_tofu_back_arrow() {
    let vault = TempVault::new("settings-ver");
    let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    state.view = ManagerView::VaultSettings;
    let mut app =
        ManagerApp::new_headless(state, Box::new(MockOuter), Box::new(CoreSecretDeliverer));
    let ctx = egui::Context::default();
    let now = Instant::now();

    let _ = run_frame(&ctx, &mut app, 1080.0, 960.0, now);
    let (rep, out) = run_frame(&ctx, &mut app, 1080.0, 960.0, now);
    assert!(rep.clipped_or_empty_controls.is_empty());

    let joined = rendered_texts(&ctx, &out).join("\n");
    let expected = format!("Version v{}", current_app_version());
    assert!(
        joined.contains(&expected),
        "expected '{expected}' in Settings output:\n{joined}"
    );
    assert!(
        !joined.contains('\u{2190}'),
        "Settings must not contain Unicode left arrow:\n{joined}"
    );
}

#[test]
fn configure_system_fonts_is_safe_and_idempotent() {
    let ctx = egui::Context::default();
    configure_system_fonts(&ctx);
    configure_system_fonts(&ctx);
    let _ = ctx.run(egui::RawInput::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.label("PinVault");
        });
    });
}
