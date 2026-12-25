use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;
use pin_vault_core::meta::{EntryMetadata, MAX_ENTRY_NAME_LEN};
use pin_vault_core::storage::ensure_vault_dir;
use pin_vault_core::{encrypt_and_store_entry, CoreError, OuterLayer, PinBuffer, SecretBytes};
use pin_vault_gui::app::{FrameLayoutReport, LogonUnlockApp, ManagerApp, PromptPinApp};
use pin_vault_gui::state::{
    ActiveDialog, EntryUnlockOutcome, EntryUnlockStatus, LogonPhase, LogonState, ManagerView,
    PinPromptOutcome, PinPromptState, SecretDeliverer, ThemePreference, UnlockReport, UnlockScope,
    VaultUiState, LOGON_EMPTY_NOTICE_DURATION, SECRET_AUTO_CLEAR_DURATION,
};
use zeroize::Zeroizing;

static NEXT_VAULT_ID: AtomicU64 = AtomicU64::new(1);

const RECT_TOLERANCE: f32 = 0.5;
const OVERLAP_EPSILON: f32 = 0.5;
const MANAGER_SIZES: [(f32, f32); 2] = [(700.0, 440.0), (960.0, 620.0)];
const THEMES: [ThemePreference; 2] = [ThemePreference::Dark, ThemePreference::Light];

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
            "pv-ui-headless-{label}-{}-{id}-{nanos}",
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

struct MockOuter {
    layer_name: &'static str,
    fail: bool,
}

impl MockOuter {
    fn ready(layer_name: &'static str) -> Self {
        Self {
            layer_name,
            fail: false,
        }
    }

    fn failing(layer_name: &'static str) -> Self {
        Self {
            layer_name,
            fail: true,
        }
    }
}

impl OuterLayer for MockOuter {
    fn wrap(&self, data: &[u8]) -> Result<Vec<u8>, CoreError> {
        if self.fail {
            return Err(CoreError::OuterLayer(format!(
                "{} outer layer unavailable",
                self.layer_name
            )));
        }
        Ok(data.iter().map(|b| b ^ 0x5A).collect())
    }

    fn unwrap(&self, data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
        if self.fail {
            return Err(CoreError::OuterLayer(format!(
                "{} outer layer unavailable",
                self.layer_name
            )));
        }
        Ok(Zeroizing::new(data.iter().map(|b| b ^ 0x5A).collect()))
    }

    fn layer_name(&self) -> &'static str {
        self.layer_name
    }
}

type DeliveredCall = (String, Vec<String>, Vec<u8>);

#[derive(Default, Clone)]
struct MockDeliverer {
    fail_for: Option<String>,
    delivered: Arc<Mutex<Vec<DeliveredCall>>>,
}

impl MockDeliverer {
    fn take_delivered(&self) -> Vec<DeliveredCall> {
        std::mem::take(&mut *self.delivered.lock().unwrap())
    }
}

impl SecretDeliverer for MockDeliverer {
    fn deliver(
        &self,
        entry_name: &str,
        argv: &[String],
        secret: &SecretBytes,
    ) -> Result<(), CoreError> {
        if self.fail_for.as_deref() == Some(entry_name) {
            return Err(CoreError::ReceiverFailed {
                entry: entry_name.to_string(),
                code: Some(12),
            });
        }
        self.delivered.lock().unwrap().push((
            entry_name.to_string(),
            argv.to_vec(),
            secret.as_bytes().to_vec(),
        ));
        Ok(())
    }
}

fn sample_receiver_argv() -> Vec<String> {
    #[cfg(windows)]
    {
        vec![
            r"C:\Windows\System32\cmd.exe".to_string(),
            "/c".to_string(),
            "more".to_string(),
        ]
    }
    #[cfg(not(windows))]
    {
        vec!["/bin/sh".to_string(), "-c".to_string(), "cat".to_string()]
    }
}

fn sample_receiver_str() -> String {
    #[cfg(windows)]
    {
        r"C:\Windows\System32\cmd.exe /c more".to_string()
    }
    #[cfg(not(windows))]
    {
        "/bin/sh -c cat".to_string()
    }
}

#[allow(clippy::too_many_arguments)]
fn seed_entry(
    dir: &Path,
    name: &str,
    pin: &str,
    secret: &[u8],
    argv: &[String],
    note: &str,
    kind: Option<&str>,
    description: Option<&str>,
    tags: &[&str],
) {
    let pin_buf = PinBuffer::from_string(pin.to_string());
    let sec = SecretBytes::new(secret.to_vec()).unwrap();
    let meta = EntryMetadata::new_v2(
        !argv.is_empty(),
        kind.map(str::to_string),
        description.map(str::to_string),
        tags.iter().map(|s| (*s).to_string()).collect(),
        Some("secret on stdin".into()),
        Some("local-service".into()),
    )
    .unwrap();
    encrypt_and_store_entry(
        dir,
        name,
        &pin_buf,
        argv,
        &sec,
        note,
        &meta,
        &MockOuter::ready("mock-outer"),
    )
    .unwrap();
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

fn hover_input(width: f32, height: f32, pos: egui::Pos2) -> egui::RawInput {
    let mut input = raw_input(width, height);
    input.events = vec![egui::Event::PointerMoved(pos)];
    input
}

fn press_input(width: f32, height: f32, pos: egui::Pos2) -> egui::RawInput {
    let mut input = raw_input(width, height);
    input.events = vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
    ];
    input
}

fn release_input(width: f32, height: f32, pos: egui::Pos2) -> egui::RawInput {
    let mut input = raw_input(width, height);
    input.events = vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
    ];
    input
}

fn click_manager(
    ctx: &egui::Context,
    app: &mut ManagerApp,
    width: f32,
    height: f32,
    pos: egui::Pos2,
    now: Instant,
) -> (FrameLayoutReport, egui::FullOutput) {
    let mut report = FrameLayoutReport::default();
    let _ = ctx.run(hover_input(width, height, pos), |ctx| {
        report = app.render_manager_frame(ctx, now);
    });
    let _ = ctx.run(press_input(width, height, pos), |ctx| {
        report = app.render_manager_frame(ctx, now);
    });
    let output = ctx.run(release_input(width, height, pos), |ctx| {
        report = app.render_manager_frame(ctx, now);
    });
    (report, output)
}

fn click_prompt(
    ctx: &egui::Context,
    app: &mut PromptPinApp,
    width: f32,
    height: f32,
    pos: egui::Pos2,
    writer: &mut dyn std::io::Write,
) -> FrameLayoutReport {
    let mut report = FrameLayoutReport::default();
    let _ = ctx.run(hover_input(width, height, pos), |ctx| {
        report = app.render_prompt_frame(ctx, writer);
    });
    let _ = ctx.run(press_input(width, height, pos), |ctx| {
        report = app.render_prompt_frame(ctx, writer);
    });
    let _ = ctx.run(release_input(width, height, pos), |ctx| {
        report = app.render_prompt_frame(ctx, writer);
    });
    report
}

fn click_logon(
    ctx: &egui::Context,
    app: &mut LogonUnlockApp,
    width: f32,
    height: f32,
    pos: egui::Pos2,
    now: Instant,
) -> FrameLayoutReport {
    let mut report = FrameLayoutReport::default();
    let _ = ctx.run(hover_input(width, height, pos), |ctx| {
        report = app.render_logon_frame(ctx, now);
    });
    let _ = ctx.run(press_input(width, height, pos), |ctx| {
        report = app.render_logon_frame(ctx, now);
    });
    let _ = ctx.run(release_input(width, height, pos), |ctx| {
        report = app.render_logon_frame(ctx, now);
    });
    report
}

fn close_input(width: f32, height: f32) -> egui::RawInput {
    let mut input = raw_input(width, height);
    let viewport = input.viewports.entry(egui::ViewportId::ROOT).or_default();
    viewport.events.push(egui::ViewportEvent::Close);
    input
}

fn rect_inside(inner: egui::Rect, outer: egui::Rect, tol: f32) -> bool {
    inner.min.x >= outer.min.x - tol
        && inner.min.y >= outer.min.y - tol
        && inner.max.x <= outer.max.x + tol
        && inner.max.y <= outer.max.y + tol
}

fn rects_strictly_overlap(a: egui::Rect, b: egui::Rect) -> bool {
    let inter = a.intersect(b);
    inter.width() > OVERLAP_EPSILON && inter.height() > OVERLAP_EPSILON
}

fn control_group(label: &str) -> &'static str {
    if label.starts_with("header:") {
        "header"
    } else if label.starts_with("banner:") {
        "banner"
    } else if label.starts_with("sidebar:") {
        "sidebar"
    } else if label.starts_with("modal:") {
        "modal"
    } else if label.starts_with("prompt:") {
        "prompt"
    } else if label.starts_with("logon:") {
        "logon"
    } else {
        "central"
    }
}

fn assert_controls_clean(report: &FrameLayoutReport, label: &str) {
    assert!(
        report.clipped_or_empty_controls.is_empty(),
        "[{label}] clipped_or_empty_controls not empty: {:?}",
        report.clipped_or_empty_controls
    );

    let mut grouped: BTreeMap<&'static str, Vec<(&str, egui::Rect)>> = BTreeMap::new();
    for (ctrl_label, rect) in &report.interactive_rects {
        assert!(
            rect.width() > 0.0 && rect.height() > 0.0,
            "[{label}] interactive control '{ctrl_label}' has non-positive size: {rect:?}"
        );
        grouped
            .entry(control_group(ctrl_label))
            .or_default()
            .push((ctrl_label.as_str(), *rect));
    }

    for (group, items) in grouped {
        for i in 0..items.len() {
            for j in (i + 1)..items.len() {
                let (name_a, rect_a) = items[i];
                let (name_b, rect_b) = items[j];
                assert!(
                    !rects_strictly_overlap(rect_a, rect_b),
                    "[{label}] overlapping controls in group '{group}': '{name_a}' ({rect_a:?}) vs '{name_b}' ({rect_b:?})"
                );
            }
        }
    }
}

fn assert_manager_layout(
    report: &FrameLayoutReport,
    label: &str,
    expect_sidebar: bool,
    expect_modals: usize,
) {
    assert_controls_clean(report, label);

    let central = report
        .central_rect
        .unwrap_or_else(|| panic!("[{label}] missing central_rect"));
    assert!(
        rect_inside(central, report.screen_rect, RECT_TOLERANCE),
        "[{label}] central_rect ({central:?}) outside screen_rect ({:?})",
        report.screen_rect
    );
    if let Some(header) = report.header_rect {
        assert!(
            rect_inside(header, report.screen_rect, RECT_TOLERANCE),
            "[{label}] header_rect ({header:?}) outside screen_rect ({:?})",
            report.screen_rect
        );
        assert!(
            !rects_strictly_overlap(header, central),
            "[{label}] header_rect ({header:?}) overlaps central_rect ({central:?})"
        );
    }

    if let Some(sidebar) = report.sidebar_rect {
        assert!(
            rect_inside(sidebar, report.screen_rect, RECT_TOLERANCE),
            "[{label}] sidebar_rect ({sidebar:?}) outside screen_rect ({:?})",
            report.screen_rect
        );
        assert!(
            !rects_strictly_overlap(sidebar, central),
            "[{label}] sidebar_rect ({sidebar:?}) overlaps central_rect ({central:?})"
        );
        if let Some(header) = report.header_rect {
            assert!(
                !rects_strictly_overlap(header, sidebar),
                "[{label}] header_rect ({header:?}) overlaps sidebar_rect ({sidebar:?})"
            );
        }
    } else if !expect_sidebar {
        assert!(
            report.sidebar_rect.is_none(),
            "[{label}] unexpected sidebar_rect: {:?}",
            report.sidebar_rect
        );
    }

    assert_eq!(
        report.modal_rects.len(),
        expect_modals,
        "[{label}] modal count mismatch: {:?}",
        report.modal_rects
    );
    for (idx, modal) in report.modal_rects.iter().enumerate() {
        assert!(
            modal.width() > 0.0 && modal.height() > 0.0,
            "[{label}] modal[{idx}] non-positive size: {modal:?}"
        );
        assert!(
            rect_inside(*modal, report.screen_rect, RECT_TOLERANCE),
            "[{label}] modal[{idx}] ({modal:?}) outside screen_rect ({:?})",
            report.screen_rect
        );
    }
}

fn assert_prompt_or_logon_layout(report: &FrameLayoutReport, label: &str) {
    assert_controls_clean(report, label);
    let central = report
        .central_rect
        .unwrap_or_else(|| panic!("[{label}] missing central_rect"));
    assert!(
        rect_inside(central, report.screen_rect, RECT_TOLERANCE),
        "[{label}] central_rect ({central:?}) outside screen_rect ({:?})",
        report.screen_rect
    );
}

fn new_ctx() -> egui::Context {
    let ctx = egui::Context::default();
    pin_vault_gui::kit::tokens::ensure_fonts_installed(&ctx);
    ctx
}

fn find_ui_center(ctx: &egui::Context, out: &egui::FullOutput, target: &str) -> egui::Pos2 {
    fn walk(shape: &egui::Shape, needle: &str) -> Option<egui::Pos2> {
        match shape {
            egui::Shape::Vec(v) => v.iter().find_map(|s| walk(s, needle)),
            egui::Shape::Text(t) if t.galley.text().trim() == needle => {
                Some(t.visual_bounding_rect().center())
            }
            _ => None,
        }
    }
    if let Some(pos) = out.shapes.iter().find_map(|cs| walk(&cs.shape, target)) {
        return pos;
    }
    if let Some((_, rect)) = pin_vault_gui::kit::primitives::recorded_a11y_controls(ctx)
        .into_iter()
        .find(|(label, _)| label.trim() == target)
    {
        return rect.center();
    }
    panic!("UI control '{target}' not found in shapes or a11y controls")
}

fn find_control_center(report: &FrameLayoutReport, target: &str) -> egui::Pos2 {
    report
        .interactive_rects
        .iter()
        .find(|(name, _)| name == target)
        .map(|(_, rect)| rect.center())
        .unwrap_or_else(|| {
            panic!(
                "control '{target}' not found in {:?}",
                report
                    .interactive_rects
                    .iter()
                    .map(|(n, _)| n.as_str())
                    .collect::<Vec<_>>()
            )
        })
}

#[allow(clippy::too_many_arguments)]
fn run_manager_settled(
    ctx: &egui::Context,
    app: &mut ManagerApp,
    width: f32,
    height: f32,
    now: Instant,
    label: &str,
    expect_sidebar: bool,
    expect_modals: usize,
) -> (FrameLayoutReport, egui::FullOutput) {
    let mut report = FrameLayoutReport::default();
    let mut last_out = egui::FullOutput::default();
    for pass in 0..2 {
        last_out = ctx.run(raw_input(width, height), |ctx| {
            report = app.render_manager_frame(ctx, now);
        });
        assert_manager_layout(
            &report,
            &format!("{label} pass={pass}"),
            expect_sidebar,
            expect_modals,
        );
    }
    (report, last_out)
}

fn clipboard_texts(output: &egui::FullOutput) -> Vec<String> {
    output
        .platform_output
        .commands
        .iter()
        .filter_map(|cmd| match cmd {
            egui::OutputCommand::CopyText(text) => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn scenario_1_empty_vault_onboarding_themes_and_unready_outer() {
    let vault = TempVault::new("s1-onboarding");
    let now = Instant::now();

    for outer_name in ["mock-outer", "headless-linux"] {
        for theme in THEMES {
            for (w, h) in MANAGER_SIZES {
                let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
                state.theme = theme;
                let mut app = ManagerApp::new_headless(
                    state,
                    Box::new(MockOuter::ready(outer_name)),
                    Box::new(MockDeliverer::default()),
                );
                let ctx = new_ctx();
                let label = format!("onboarding {outer_name} {theme:?} {w}x{h}");
                let (report, out) =
                    run_manager_settled(&ctx, &mut app, w, h, now, &label, false, 0);

                // Clicking "Add first secret" opens AddEntry modal.
                let cta = find_ui_center(&ctx, &out, "Add first secret");
                let (click_report, _) = click_manager(&ctx, &mut app, w, h, cta, now);
                assert!(
                    matches!(app.state.active_dialog, ActiveDialog::AddEntry(_)),
                    "[{label}] click at {cta:?} did not open AddEntry; rects={:?}",
                    report.interactive_rects
                );
                assert_manager_layout(
                    &click_report,
                    &format!("{label} after CTA click"),
                    false,
                    1,
                );
            }
        }
    }
}

#[test]
fn scenario_2_and_8_master_detail_filters_and_vault_settings() {
    let vault = TempVault::new("s2-s8-populated");
    let pin = "vault-pin-123";
    seed_entry(
        vault.path(),
        "alpha-github",
        pin,
        b"ghp_secret_value",
        &sample_receiver_argv(),
        "primary runner token",
        Some("token"),
        Some("GitHub self-hosted runner personal access token with long description text"),
        &["ci", "github", "prod", "ops", "team"],
    );
    seed_entry(
        vault.path(),
        "beta-db",
        pin,
        b"db-root-pass",
        &[],
        "",
        Some("password"),
        Some("Local database credential"),
        &["db"],
    );
    seed_entry(
        vault.path(),
        "gamma-ssh",
        pin,
        b"ssh-key-val",
        &sample_receiver_argv(),
        "ssh note",
        Some("ssh-key"),
        Some("SSH deployment key"),
        &["ssh"],
    );

    let now = Instant::now();
    for theme in THEMES {
        for (w, h) in MANAGER_SIZES {
            let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
            state.theme = theme;
            let mut app = ManagerApp::new_headless(
                state,
                Box::new(MockOuter::ready("mock-outer")),
                Box::new(MockDeliverer::default()),
            );
            let ctx = new_ctx();
            let label = format!("populated {theme:?} {w}x{h}");
            let (_, out) = run_manager_settled(&ctx, &mut app, w, h, now, &label, true, 0);

            // Select second entry by clicking home entry row.
            let beta_pos = find_ui_center(&ctx, &out, "beta-db");
            let (after_select, _) = click_manager(&ctx, &mut app, w, h, beta_pos, now);
            assert_eq!(app.state.selected_entry.as_deref(), Some("beta-db"));
            assert_manager_layout(&after_select, &format!("{label} selected beta"), false, if w >= 860.0 { 0 } else { 1 });
            app.state.inspector_open = false;

            // Filter by tag and kind.
            app.state.tag_filter = Some("github".to_string());
            assert_eq!(app.state.filtered_entries().len(), 1);
            let _ = run_manager_settled(
                &ctx,
                &mut app,
                w,
                h,
                now,
                &format!("{label} tag filter"),
                true,
                0,
            );
            app.state.tag_filter = None;
            app.state.kind_filter = Some("password".to_string());
            assert_eq!(app.state.filtered_entries().len(), 1);
            let _ = run_manager_settled(
                &ctx,
                &mut app,
                w,
                h,
                now,
                &format!("{label} kind filter"),
                true,
                0,
            );
            app.state.kind_filter = None;

            // Empty filter state renders "Clear filters" button without overlap.
            app.state.search_text = "no-matching-entry-needle".to_string();
            let (_, empty_out) = run_manager_settled(
                &ctx,
                &mut app,
                w,
                h,
                now,
                &format!("{label} empty filter"),
                true,
                0,
            );
            let reset_pos = find_ui_center(&ctx, &empty_out, "Clear filters");
            let (after_reset, _) = click_manager(&ctx, &mut app, w, h, reset_pos, now);
            assert_manager_layout(&after_reset, &format!("{label} reset filters"), true, 0);
            assert!(app.state.search_text.is_empty());

            // Navigate to Vault & Settings via header button.
            let (_, header_out) =
                run_manager_settled(&ctx, &mut app, w, h, now, &label, true, 0);
            let settings_btn = find_ui_center(&ctx, &header_out, "Settings");
            let _ = click_manager(&ctx, &mut app, w, h, settings_btn, now);
            assert_eq!(app.state.view, ManagerView::VaultSettings);
            let (_, settings_out) = run_manager_settled(
                &ctx,
                &mut app,
                w,
                h,
                now,
                &format!("{label} VaultSettings"),
                false,
                0,
            );

            // Navigate back to Entries via Settings breadcrumb button.
            let back_btn = find_ui_center(&ctx, &settings_out, "Close dialog");
            let _ = click_manager(&ctx, &mut app, w, h, back_btn, now);
            assert_eq!(app.state.view, ManagerView::Entries);
        }
    }

    // Also render VaultSettings with unready headless-linux outer layer at 700x440.
    let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    state.view = ManagerView::VaultSettings;
    let mut app = ManagerApp::new_headless(
        state,
        Box::new(MockOuter::ready("headless-linux")),
        Box::new(MockDeliverer::default()),
    );
    let ctx = egui::Context::default();
    pin_vault_gui::kit::tokens::ensure_fonts_installed(&ctx);
    run_manager_settled(
        &ctx,
        &mut app,
        700.0,
        440.0,
        now,
        "VaultSettings headless-linux 700x440",
        false,
        0,
    );
}

#[test]
fn scenario_3_viewed_secret_reveal_copy_autoclear_and_meta_receiver_override() {
    let vault = TempVault::new("s3-viewed-and-unlock");
    let pin = "vault-pin-123";
    let expected_argv = sample_receiver_argv();
    seed_entry(
        vault.path(),
        "svc-token",
        pin,
        b"super-secret-token-42",
        &expected_argv,
        "audit note line",
        Some("token"),
        Some("Service token"),
        &["prod"],
    );

    // Tamper .meta to falsely claim receiver_present=false; Unlock & Deliver must stay enabled and use .bin.
    fs::write(
        vault.path().join("svc-token.meta"),
        r#"{"schema":2,"format":"pin-vault4","receiver_present":false,"kind":"token","description":"Service token","tags":["prod"],"expects":null,"receiver_target":null}"#,
    )
    .unwrap();

    let deliverer = MockDeliverer::default();
    let state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    assert_eq!(state.entries[0].receiver_present, Some(false));

    let mut app = ManagerApp::new_headless(
        state,
        Box::new(MockOuter::ready("mock-outer")),
        Box::new(deliverer.clone()),
    );
    app.state.inspector_open = true;
    let ctx = new_ctx();
    let t0 = Instant::now();

    let (_, out0) = run_manager_settled(&ctx, &mut app, 960.0, 620.0, t0, "s3 initial", false, 0);

    // Expand "Edit & more" and click rendered "Unlock & deliver" even though .meta falsely says receiver_present=false.
    let edit_more_btn = find_ui_center(&ctx, &out0, "Edit & more");
    let _ = click_manager(&ctx, &mut app, 960.0, 620.0, edit_more_btn, t0);
    let (_, expanded_out) =
        run_manager_settled(&ctx, &mut app, 960.0, 620.0, t0, "s3 edit-more open", false, 0);
    let unlock_btn = find_ui_center(&ctx, &expanded_out, "Unlock & deliver");
    let _ = click_manager(&ctx, &mut app, 960.0, 620.0, unlock_btn, t0);
    assert!(matches!(
        app.state.active_dialog,
        ActiveDialog::Unlock {
            scope: UnlockScope::Selected(ref name),
            ..
        } if name == "svc-token"
    ));
    if let ActiveDialog::Unlock {
        pin: ref mut p, ..
    } = app.state.active_dialog
    {
        *p = Zeroizing::new(pin.to_string());
    }
    let (_, unlock_out) =
        run_manager_settled(&ctx, &mut app, 700.0, 440.0, t0, "s3 unlock modal", false, 1);
    let modal_unlock_btn = find_ui_center(&ctx, &unlock_out, "Unlock & send");
    let _ = click_manager(&ctx, &mut app, 700.0, 440.0, modal_unlock_btn, t0);
    assert!(matches!(app.state.active_dialog, ActiveDialog::None));
    let delivered = deliverer.take_delivered();
    assert_eq!(delivered.len(), 1);
    assert_eq!(delivered[0].0, "svc-token");
    assert_eq!(delivered[0].1, expected_argv);
    assert_eq!(delivered[0].2, b"super-secret-token-42");

    // View Secret flow: click inline Reveal value -> enter PIN -> masked -> reveal -> copy -> 30s tick auto-clear -> clipboard wipe.
    let (_, rep_with_report_out) = run_manager_settled(
        &ctx,
        &mut app,
        700.0,
        440.0,
        t0,
        "s3 unlock report visible",
        false,
        1,
    );
    let view_btn = find_ui_center(&ctx, &rep_with_report_out, "Reveal value");
    let _ = click_manager(&ctx, &mut app, 700.0, 440.0, view_btn, t0);
    if let ActiveDialog::ViewSecretPrompt {
        pin: ref mut p, ..
    } = app.state.active_dialog
    {
        *p = Zeroizing::new(pin.to_string());
    }
    let (_, view_modal_out) = run_manager_settled(
        &ctx,
        &mut app,
        700.0,
        440.0,
        t0,
        "s3 view secret modal",
        false,
        1,
    );
    let decrypt_btn = find_ui_center(&ctx, &view_modal_out, "Decrypt");
    let _ = click_manager(&ctx, &mut app, 700.0, 440.0, decrypt_btn, t0);

    assert!(app.state.viewed_secret.is_some());
    assert!(!app.state.viewed_secret.as_ref().unwrap().revealed);

    let _ = run_manager_settled(&ctx, &mut app, 700.0, 440.0, t0, "s3 masked card 700x440", false, 1);
    let _ = run_manager_settled(&ctx, &mut app, 960.0, 620.0, t0, "s3 masked card warm", false, 0);
    let (_, masked_out) =
        run_manager_settled(&ctx, &mut app, 960.0, 620.0, t0, "s3 masked card", false, 0);

    // Reveal at t0 + 2s -> resets secret deadline to t0 + 32s.
    let t_reveal = t0 + Duration::from_secs(2);
    let reveal_btn = find_ui_center(&ctx, &masked_out, "Reveal value");
    let _ = click_manager(&ctx, &mut app, 960.0, 620.0, reveal_btn, t_reveal);
    assert!(app.state.viewed_secret.as_ref().unwrap().revealed);

    // Copy at t0 + 4s -> clipboard clears at t0 + 34s.
    let t_copy = t0 + Duration::from_secs(4);
    let (_, revealed_out) = run_manager_settled(
        &ctx,
        &mut app,
        960.0,
        620.0,
        t_copy,
        "s3 revealed card",
        false,
        0,
    );
    let copy_btn = find_ui_center(&ctx, &revealed_out, "Copy value");
    let (_, copy_out) = click_manager(&ctx, &mut app, 960.0, 620.0, copy_btn, t_copy);
    assert!(app.state.clipboard_dirty);
    assert!(clipboard_texts(&copy_out).contains(&"super-secret-token-42".to_string()));

    // Advance past 30s secret deadline (t0 + 32s): secret auto-clears, clipboard still pending.
    let t_secret_exp = t_reveal + SECRET_AUTO_CLEAR_DURATION;
    let _ = run_manager_settled(
        &ctx,
        &mut app,
        700.0,
        440.0,
        t_secret_exp,
        "s3 secret expired",
        false,
        1,
    );
    assert!(app.state.viewed_secret.is_none());
    assert!(app.state.clipboard_dirty);

    // Advance past 30s clipboard deadline (t0 + 34s): clipboard wipes via OutputCommand::CopyText("").
    let t_clip_exp = t_copy + SECRET_AUTO_CLEAR_DURATION;
    let (_, wipe_out) = run_manager_settled(
        &ctx,
        &mut app,
        700.0,
        440.0,
        t_clip_exp,
        "s3 clipboard wiped",
        false,
        1,
    );
    assert!(!app.state.clipboard_dirty);
    assert_eq!(app.state.clipboard_wipe_count, 1);
    assert!(clipboard_texts(&wipe_out).contains(&String::new()));

    // Verify close_requested wipes dirty clipboard before closing.
    app.state.open_view_secret_prompt();
    if let ActiveDialog::ViewSecretPrompt {
        pin: ref mut p, ..
    } = app.state.active_dialog
    {
        *p = Zeroizing::new(pin.to_string());
    }
    app.state
        .submit_view_secret_prompt(&MockOuter::ready("mock-outer"), t_clip_exp)
        .unwrap();
    let _ = app.state.copy_viewed_secret(t_clip_exp).unwrap();
    let close_out = ctx.run(close_input(700.0, 440.0), |ctx| {
        let _ = app.render_manager_frame(ctx, t_clip_exp);
    });
    assert!(clipboard_texts(&close_out).contains(&String::new()));
    let vp_cmds = &close_out.viewport_output[&egui::ViewportId::ROOT].commands;
    assert!(vp_cmds.contains(&egui::ViewportCommand::CancelClose));
    let final_out = ctx.run(raw_input(700.0, 440.0), |ctx| {
        let _ = app.render_manager_frame(ctx, t_clip_exp);
    });
    assert!(
        final_out.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .contains(&egui::ViewportCommand::Close)
    );
}

#[test]
fn scenario_4_to_8_all_modals_and_inline_validation_at_both_sizes() {
    let vault = TempVault::new("s4-s8-modals");
    let pin = "vault-pin-123";
    let new_pin = "vault-pin-456";
    let now = Instant::now();
    let deliverer = MockDeliverer::default();
    let outer = MockOuter::ready("mock-outer");

    let state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    let mut app = ManagerApp::new_headless(
        state,
        Box::new(MockOuter::ready("mock-outer")),
        Box::new(deliverer.clone()),
    );
    let ctx = egui::Context::default();
    pin_vault_gui::kit::tokens::ensure_fonts_installed(&ctx);

    // 1) AddEntry Step 1 (inline validation errors) + Step 2 (empty vault PIN mismatch) + Save.
    app.state.open_add_dialog();
    if let ActiveDialog::AddEntry(ref mut form) = app.state.active_dialog {
        form.name = "bad name!".into();
        form.note = Zeroizing::new("line1\nline2".into());
        form.kind = "INVALID_KIND".into();
        form.tags_csv = "bad tag!".into();
        form.description = "x".repeat(300);
        form.receiver = "\"unclosed quote".into();
    }
    assert!(app.state.advance_add_entry().is_err());
    for theme in THEMES {
        app.state.theme = theme;
        for (w, h) in MANAGER_SIZES {
            run_manager_settled(
                &ctx,
                &mut app,
                w,
                h,
                now,
                &format!("AddEntry Step1 errors {theme:?} {w}x{h}"),
                false,
                1,
            );
        }
    }

    if let ActiveDialog::AddEntry(ref mut form) = app.state.active_dialog {
        form.name = "app-secret".into();
        form.secret = Zeroizing::new("first-secret".into());
        form.note = Zeroizing::new("clean note".into());
        form.receiver = sample_receiver_str();
        form.kind = "token".into();
        form.tags_csv = "ci, prod".into();
        form.description = "Primary CI token".into();
    }
    app.state.advance_add_entry().unwrap();
    if let ActiveDialog::AddEntry(ref mut form) = app.state.active_dialog {
        form.pin = Zeroizing::new("123".into());
        form.confirm_pin = Zeroizing::new("456".into());
    }
    assert!(app.state.submit_add_entry(&outer).is_err());
    for (w, h) in MANAGER_SIZES {
        run_manager_settled(
            &ctx,
            &mut app,
            w,
            h,
            now,
            &format!("AddEntry Step2 error {w}x{h}"),
            false,
            1,
        );
    }

    if let ActiveDialog::AddEntry(ref mut form) = app.state.active_dialog {
        form.pin = Zeroizing::new(pin.to_string());
        form.confirm_pin = Zeroizing::new(pin.to_string());
    }
    app.state.submit_add_entry(&outer).unwrap();
    assert_eq!(app.state.entries.len(), 1);

    // Seed a second entry so Unlock scopes and RemoveEntry have full coverage.
    seed_entry(
        vault.path(),
        "extra-entry",
        pin,
        b"extra-val",
        &sample_receiver_argv(),
        "extra note",
        Some("token"),
        Some("Second entry"),
        &["ci"],
    );
    app.state.refresh().unwrap();
    app.state.select_entry(Some("app-secret".to_string()));

    // 2) UpdateEntry Step 1 (all toggles expanded + inline validation errors) + Step 2.
    app.state.open_update_dialog();
    if let ActiveDialog::UpdateEntry(ref mut form) = app.state.active_dialog {
        form.replace_secret = true;
        form.replace_receiver = true;
        form.receiver = "\"unclosed".into();
        form.replace_note = true;
        form.note = Zeroizing::new("bad\nnote".into());
        form.kind = "BAD".into();
    }
    assert!(app.state.advance_update_entry().is_err());
    for theme in THEMES {
        app.state.theme = theme;
        for (w, h) in MANAGER_SIZES {
            run_manager_settled(
                &ctx,
                &mut app,
                w,
                h,
                now,
                &format!("UpdateEntry Step1 expanded+errors {theme:?} {w}x{h}"),
                true,
                1,
            );
        }
    }
    if let ActiveDialog::UpdateEntry(ref mut form) = app.state.active_dialog {
        form.secret = Zeroizing::new("rotated-secret".into());
        form.receiver = sample_receiver_str();
        form.note = Zeroizing::new("updated note".into());
        form.kind = "api-key".into();
    }
    app.state.advance_update_entry().unwrap();
    if let ActiveDialog::UpdateEntry(ref mut form) = app.state.active_dialog {
        form.pin = Zeroizing::new("wrong-pin".into());
    }
    assert!(app.state.submit_update_entry(&outer).is_err());
    for (w, h) in MANAGER_SIZES {
        run_manager_settled(
            &ctx,
            &mut app,
            w,
            h,
            now,
            &format!("UpdateEntry Step2 error {w}x{h}"),
            true,
            1,
        );
    }
    if let ActiveDialog::UpdateEntry(ref mut form) = app.state.active_dialog {
        form.pin = Zeroizing::new(pin.to_string());
    }
    app.state.submit_update_entry(&outer).unwrap();

    // 3) Unlock modals: All, Selected, ByTag.
    for scope in [
        UnlockScope::All,
        UnlockScope::Selected("app-secret".to_string()),
        UnlockScope::ByTag,
    ] {
        app.state.open_unlock_dialog(scope.clone());
        if let ActiveDialog::Unlock {
            ref mut tag_input,
            ..
        } = app.state.active_dialog
        {
            if matches!(scope, UnlockScope::ByTag) {
                *tag_input = "ci".to_string();
            }
        }
        for (w, h) in MANAGER_SIZES {
            run_manager_settled(
                &ctx,
                &mut app,
                w,
                h,
                now,
                &format!("Unlock {scope:?} {w}x{h}"),
                true,
                1,
            );
        }
        if let ActiveDialog::Unlock { ref mut pin, .. } = app.state.active_dialog {
            *pin = Zeroizing::new("vault-pin-123".to_string());
        }
        app.state.submit_unlock_dialog(&outer, &deliverer).unwrap();
    }
    assert!(!deliverer.take_delivered().is_empty());

    // 4) Repin modal.
    app.state.open_repin_dialog();
    for (w, h) in MANAGER_SIZES {
        run_manager_settled(
            &ctx,
            &mut app,
            w,
            h,
            now,
            &format!("Repin {w}x{h}"),
            true,
            1,
        );
    }
    if let ActiveDialog::Repin {
        ref mut old_pin,
        new_pin: ref mut new_pin_field,
        ref mut confirm_pin,
        ..
    } = app.state.active_dialog
    {
        *old_pin = Zeroizing::new(pin.to_string());
        *new_pin_field = Zeroizing::new(new_pin.to_string());
        *confirm_pin = Zeroizing::new(new_pin.to_string());
    }
    app.state.submit_repin(&outer).unwrap();

    // 5) RemoveEntry Step 1 (unchecked error + checked) + Step 2 + Delete.
    app.state.select_entry(Some("extra-entry".to_string()));
    app.state.open_remove_dialog();
    assert!(app.state.advance_remove_entry().is_err());
    for (w, h) in MANAGER_SIZES {
        run_manager_settled(
            &ctx,
            &mut app,
            w,
            h,
            now,
            &format!("RemoveEntry Step1 error {w}x{h}"),
            true,
            1,
        );
    }
    if let ActiveDialog::RemoveEntry {
        ref mut confirmed, ..
    } = app.state.active_dialog
    {
        *confirmed = true;
    }
    app.state.advance_remove_entry().unwrap();
    for (w, h) in MANAGER_SIZES {
        run_manager_settled(
            &ctx,
            &mut app,
            w,
            h,
            now,
            &format!("RemoveEntry Step2 {w}x{h}"),
            true,
            1,
        );
    }
    if let ActiveDialog::RemoveEntry { ref mut pin, .. } = app.state.active_dialog {
        *pin = Zeroizing::new(new_pin.to_string());
    }
    app.state.submit_remove_entry(&outer).unwrap();
    assert_eq!(app.state.entries.len(), 1);
}

#[test]
fn scenario_9_prompt_pin_and_logon_unlock_at_min_and_default_sizes() {
    // Mode 2: PromptPinApp at 360x200 (min) and 400x230 (default).
    for (w, h) in [(360.0, 200.0), (400.0, 230.0)] {
        let ctx = new_ctx();
        let mut prompt = PromptPinApp::new_headless(PinPromptState::new(
            "Unlock PinVault".to_string(),
            Some(3),
        ));
        let mut writer = Vec::new();
        let mut rep = FrameLayoutReport::default();
        let mut last_out = egui::FullOutput::default();
        for _ in 0..2 {
            last_out = ctx.run(raw_input(w, h), |ctx| {
                rep = prompt.render_prompt_frame(ctx, &mut writer);
            });
            assert_prompt_or_logon_layout(&rep, &format!("PromptPin initial {w}x{h}"));
        }

        // Clicking Unlock with empty PIN shows inline error and keeps exit code 77.
        let unlock_pos = find_control_center(&rep, "prompt:Unlock");
        rep = click_prompt(&ctx, &mut prompt, w, h, unlock_pos, &mut writer);
        assert!(
            prompt.state.error.is_some(),
            "PromptPin click at {unlock_pos:?} on {w}x{h} did not trigger error; rects={:?}",
            rep.interactive_rects
        );
        assert_eq!(prompt.exit_code(), 77);
        assert_prompt_or_logon_layout(&rep, &format!("PromptPin error {w}x{h}"));

        // Toggle reveal and submit PIN.
        let toggle_pos = find_ui_center(&ctx, &last_out, "Show PIN");
        rep = click_prompt(&ctx, &mut prompt, w, h, toggle_pos, &mut writer);
        assert!(prompt.state.pin_revealed);

        prompt.state.pin_input = Zeroizing::new("prompt-secret-pin".to_string());
        let unlock_pos = find_control_center(&rep, "prompt:Unlock");
        let _ = click_prompt(&ctx, &mut prompt, w, h, unlock_pos, &mut writer);
        assert_eq!(writer, b"prompt-secret-pin\n");
        assert_eq!(prompt.state.outcome, Some(PinPromptOutcome::Submitted));
        assert_eq!(prompt.exit_code(), 0);
        assert!(prompt.state.should_close);
        assert!(prompt.state.pin_input.is_empty());

        // Cancel sets exit 77 and writes nothing.
        let mut cancel_prompt =
            PromptPinApp::new_headless(PinPromptState::new("Cancel Test".to_string(), None));
        let mut cancel_writer = Vec::new();
        let _ = ctx.run(raw_input(w, h), |ctx| {
            rep = cancel_prompt.render_prompt_frame(ctx, &mut cancel_writer);
        });
        let cancel_pos = find_control_center(&rep, "prompt:Cancel");
        let _ = click_prompt(&ctx, &mut cancel_prompt, w, h, cancel_pos, &mut cancel_writer);
        assert!(cancel_writer.is_empty());
        assert_eq!(cancel_prompt.state.outcome, Some(PinPromptOutcome::Cancelled));
        assert_eq!(cancel_prompt.exit_code(), 77);
        assert!(cancel_prompt.state.should_close);
    }

    // Mode 3: LogonUnlockApp EmptyNotice -> auto-close after 1500ms.
    let empty_vault = TempVault::new("s9-logon-empty");
    let t0 = Instant::now();
    for (w, h) in [(360.0, 200.0), (460.0, 260.0)] {
        let ctx = egui::Context::default();
    pin_vault_gui::kit::tokens::ensure_fonts_installed(&ctx);
        let logon_state = LogonState::from_vault_result(Ok(empty_vault.path().to_path_buf()), t0);
        let mut app = LogonUnlockApp::new_headless(
            logon_state,
            Box::new(MockOuter::ready("mock-outer")),
            Box::new(MockDeliverer::default()),
        );
        let mut rep = FrameLayoutReport::default();
        let _ = ctx.run(raw_input(w, h), |ctx| {
            rep = app.render_logon_frame(ctx, t0);
        });
        assert_prompt_or_logon_layout(&rep, &format!("Logon EmptyNotice {w}x{h}"));
        assert!(!app.state.should_close);

        let t_after = t0 + LOGON_EMPTY_NOTICE_DURATION;
        let _ = ctx.run(raw_input(w, h), |ctx| {
            rep = app.render_logon_frame(ctx, t_after);
        });
        assert_eq!(app.state.phase, LogonPhase::Done);
        assert!(app.state.should_close);
        assert_eq!(app.exit_code(), 0);
    }

    // Mode 3: Populated vault -> 3 wrong PIN attempts -> Error -> Dismiss, plus valid unlock.
    let pop_vault = TempVault::new("s9-logon-pop");
    let pin = "logon-pin-99";
    seed_entry(
        pop_vault.path(),
        "logon-item",
        pin,
        b"logon-secret",
        &sample_receiver_argv(),
        "",
        Some("token"),
        None,
        &[],
    );

    for (w, h) in [(360.0, 200.0), (460.0, 260.0)] {
        let ctx = egui::Context::default();
    pin_vault_gui::kit::tokens::ensure_fonts_installed(&ctx);
        let logon_state = LogonState::from_vault_result(Ok(pop_vault.path().to_path_buf()), t0);
        let mut app = LogonUnlockApp::new_headless(
            logon_state,
            Box::new(MockOuter::ready("mock-outer")),
            Box::new(MockDeliverer::default()),
        );
        let mut rep = FrameLayoutReport::default();
        let _ = ctx.run(raw_input(w, h), |ctx| {
            rep = app.render_logon_frame(ctx, t0);
        });
        assert_prompt_or_logon_layout(&rep, &format!("Logon PromptPin {w}x{h}"));

        for attempt in 1..=3u8 {
            app.state.pin_input = Zeroizing::new("wrong-pin".to_string());
            let unlock_pos = find_control_center(&rep, "logon:Unlock");
            rep = click_logon(&ctx, &mut app, w, h, unlock_pos, t0);
            assert_prompt_or_logon_layout(&rep, &format!("Logon attempt {attempt} {w}x{h}"));
            if attempt < 3 {
                assert!(matches!(
                    app.state.phase,
                    LogonPhase::PromptPin { attempts_used, .. } if attempts_used == attempt
                ));
            } else {
                assert!(matches!(
                    app.state.phase,
                    LogonPhase::Error { exit_code: 77, .. }
                ));
            }
        }

        let _ = ctx.run(raw_input(w, h), |ctx| {
            rep = app.render_logon_frame(ctx, t0);
        });
        assert_prompt_or_logon_layout(&rep, &format!("Logon error view {w}x{h}"));
        let dismiss_pos = find_control_center(&rep, "logon:Dismiss");
        let _ = click_logon(&ctx, &mut app, w, h, dismiss_pos, t0);
        assert!(app.state.should_close);
        assert_eq!(app.exit_code(), 77);
    }

    // Mode 3: Successful logon unlock + OuterLayer failure error screen.
    let ctx = egui::Context::default();
    pin_vault_gui::kit::tokens::ensure_fonts_installed(&ctx);
    let deliverer = MockDeliverer::default();
    let ok_state = LogonState::from_vault_result(Ok(pop_vault.path().to_path_buf()), t0);
    let mut ok_app = LogonUnlockApp::new_headless(
        ok_state,
        Box::new(MockOuter::ready("mock-outer")),
        Box::new(deliverer.clone()),
    );
    let mut rep = FrameLayoutReport::default();
    let _ = ctx.run(raw_input(460.0, 260.0), |ctx| {
        rep = ok_app.render_logon_frame(ctx, t0);
    });
    ok_app.state.pin_input = Zeroizing::new(pin.to_string());
    let unlock_pos = find_control_center(&rep, "logon:Unlock");
    let _ = click_logon(&ctx, &mut ok_app, 460.0, 260.0, unlock_pos, t0);
    assert_eq!(ok_app.state.phase, LogonPhase::Done);
    assert!(ok_app.state.should_close);
    assert_eq!(ok_app.exit_code(), 0);
    assert_eq!(deliverer.take_delivered().len(), 1);

    let fail_state = LogonState::from_vault_result(Ok(pop_vault.path().to_path_buf()), t0);
    let mut fail_app = LogonUnlockApp::new_headless(
        fail_state,
        Box::new(MockOuter::failing("headless-linux")),
        Box::new(MockDeliverer::default()),
    );
    let _ = ctx.run(raw_input(360.0, 200.0), |ctx| {
        rep = fail_app.render_logon_frame(ctx, t0);
    });
    fail_app.state.pin_input = Zeroizing::new(pin.to_string());
    let unlock_pos = find_control_center(&rep, "logon:Unlock");
    rep = click_logon(&ctx, &mut fail_app, 360.0, 200.0, unlock_pos, t0);
    assert!(matches!(
        fail_app.state.phase,
        LogonPhase::Error { exit_code: 69, .. }
    ));
    assert_prompt_or_logon_layout(&rep, "Logon outer error 360x200");
}

#[test]
fn icon_and_desktop_assets_are_valid() {
    let icon = pin_vault_gui::icon::app_icon_data();
    assert_eq!(icon.width, 64);
    assert_eq!(icon.height, 64);
    assert_eq!(icon.rgba.len(), 64 * 64 * 4);
    assert!(icon.rgba.chunks_exact(4).any(|px| px[3] > 0));

    let ico = pin_vault_gui::icon::encode_ico_bytes();
    assert!(ico.len() > 6 + 5 * 16);
    assert_eq!(&ico[0..4], &[0, 0, 1, 0]);
    assert_eq!(u16::from_le_bytes([ico[4], ico[5]]), 5);
    for (idx, expected_dim) in [16u8, 32, 48, 64, 0].into_iter().enumerate() {
        let entry = &ico[6 + idx * 16..6 + (idx + 1) * 16];
        assert_eq!(entry[0], expected_dim);
        assert_eq!(entry[1], expected_dim);
    }

    let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let svg_bytes = fs::read(workspace_root.join("assets/pin-vault.svg")).unwrap();
    assert!(!svg_bytes.contains(&0));
    let svg_text = std::str::from_utf8(&svg_bytes).unwrap();
    assert!(svg_text.contains("<svg"));

    let desktop_bytes = fs::read(workspace_root.join("assets/pin-vault.desktop")).unwrap();
    assert!(!desktop_bytes.contains(&0));
    let desktop_text = std::str::from_utf8(&desktop_bytes).unwrap();
    assert!(desktop_text.contains("Exec=pin-vault-gui"));
}

#[test]
fn regression_long_names_long_failures_and_system_theme_roundtrip() {
    let vault = TempVault::new("regression-long-and-theme");
    let pin = "vault-pin-123";
    let long_name = "a".repeat(MAX_ENTRY_NAME_LEN);
    assert_eq!(long_name.len(), 128);

    seed_entry(
        vault.path(),
        &long_name,
        pin,
        b"long-entry-secret-value",
        &sample_receiver_argv(),
        "audit note for 128-char entry",
        Some("token"),
        Some("Entry with maximum 128-character ASCII name"),
        &["ci", "regression", "long-tag-example"],
    );

    let now = Instant::now();
    let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    state.theme = ThemePreference::System;
    state.select_entry(Some(long_name.clone()));

    let mut app = ManagerApp::new_headless(
        state,
        Box::new(MockOuter::ready("mock-outer")),
        Box::new(MockDeliverer::default()),
    );
    let ctx = egui::Context::default();
    pin_vault_gui::kit::tokens::ensure_fonts_installed(&ctx);

    // 1. 128-char entry name in detail view and with ViewedSecret active at 700x440.
    let _ = run_manager_settled(
        &ctx,
        &mut app,
        700.0,
        440.0,
        now,
        "regression 128-char detail 700x440",
        true,
        0,
    );
    let initial_dark = ctx.style().visuals.dark_mode;
    assert!(initial_dark);

    app.state.open_view_secret_prompt();
    if let ActiveDialog::ViewSecretPrompt {
        pin: ref mut p, ..
    } = app.state.active_dialog
    {
        *p = Zeroizing::new(pin.to_string());
    }
    app.state
        .submit_view_secret_prompt(&MockOuter::ready("mock-outer"), now)
        .unwrap();
    let _ = run_manager_settled(
        &ctx,
        &mut app,
        700.0,
        440.0,
        now,
        "regression 128-char viewed secret 700x440",
        false,
        1,
    );

    // 2. Long EntryUnlockOutcome::Failed report and long argv receiver token in AddEntry Step 1.
    app.state.unlock_report = Some(UnlockReport {
        results: vec![EntryUnlockStatus {
            name: "github-runner-pat".to_string(),
            outcome: EntryUnlockOutcome::Failed(
                "Receiver for 'github-runner-pat' terminated by signal or failed to start."
                    .to_string(),
            ),
        }],
    });
    let _ = run_manager_settled(
        &ctx,
        &mut app,
        700.0,
        440.0,
        now,
        "regression long failure report 700x440",
        false,
        1,
    );

    app.state.open_add_dialog();
    if let ActiveDialog::AddEntry(ref mut form) = app.state.active_dialog {
        form.receiver = format!(
            "/usr/local/bin/{} --token-stdin --extra-flag",
            "very-long-receiver-binary-segment-".repeat(4)
        );
        form.sync_receiver_mode();
    }
    let _ = run_manager_settled(
        &ctx,
        &mut app,
        700.0,
        440.0,
        now,
        "regression add long argv token 700x440",
        false,
        1,
    );
    app.state.close_dialog();
    app.state.clear_viewed_secret();

    // 3. ThemePreference::System -> Light -> System round-trip restores initial dark mode.
    app.state.theme = ThemePreference::Light;
    let _ = run_manager_settled(
        &ctx,
        &mut app,
        700.0,
        440.0,
        now,
        "regression theme light 700x440",
        true,
        0,
    );
    assert!(!ctx.style().visuals.dark_mode);

    app.state.theme = ThemePreference::System;
    let _ = run_manager_settled(
        &ctx,
        &mut app,
        700.0,
        440.0,
        now,
        "regression theme system restored 700x440",
        true,
        0,
    );
    assert_eq!(ctx.style().visuals.dark_mode, initial_dark);
}
