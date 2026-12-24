//! Headless snapshot, geometry, and interaction tests for Vault Settings (S5).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use egui::epaint::ClippedShape;
use egui::{
    Context, Event, FontFamily, FontId, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape,
    Vec2,
};
use pin_vault_core::meta::{EntryFormat, VaultEntryInfo};
use pin_vault_gui::errors::OuterLayerStatus;
use pin_vault_gui::kit::tokens::{
    apply_kit_theme, font_family_medium, Palette, ThemePreference, CONTROL_HEIGHT,
};
use pin_vault_gui::screens::settings::render_vault_settings_panel;
use pin_vault_gui::state::{
    ActiveDialog, ManagerView, VaultUiState, ViewedSecretState, SECRET_AUTO_CLEAR_DURATION,
};
use zeroize::Zeroizing;

struct SnapshotFrame {
    rendered_texts: Vec<String>,
    primary_cta_rects: Vec<Rect>,
    elapsed_ms: f64,
}

impl SnapshotFrame {
    fn contains_text(&self, needle: &str) -> bool {
        self.rendered_texts.iter().any(|t| t.contains(needle))
    }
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

fn assert_clean_rendered_copy(texts: &[String]) {
    for text in texts {
        for ch in text.chars() {
            let code = ch as u32;
            assert!(
                !(0x2190..=0x2BFF).contains(&code) && code != 0x203A,
                "rendered text {text:?} contains forbidden dingbat U+{code:04X}"
            );
        }
        assert!(
            !text.contains("DEMO"),
            "rendered text contains DEMO slop: {text:?}"
        );
        assert!(
            !text.contains("Encrypted on disk"),
            "rendered text contains forbidden placeholder slop: {text:?}"
        );
    }
}

fn assert_fonts_no_tofu(ctx: &Context, sample: &str) {
    let families = [
        ("regular-400", FontId::new(14.0, FontFamily::Proportional)),
        ("medium-500", FontId::new(14.0, font_family_medium())),
        ("mono-400", FontId::new(13.0, FontFamily::Monospace)),
    ];
    ctx.fonts(|fonts| {
        let mut locked = fonts.lock();
        for (name, font_id) in &families {
            let font = locked.fonts.font(font_id);
            for ch in sample.chars().filter(|c| !c.is_whitespace()) {
                assert!(
                    font.has_glyph(ch),
                    "font `{name}` produced .notdef tofu (glyph_id == 0) for {ch:?}"
                );
            }
        }
    });
}

fn run_headless_frame(
    ctx: &Context,
    size: Vec2,
    pref: ThemePreference,
    mut draw: impl FnMut(&Context, &Palette),
) -> SnapshotFrame {
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    let palette = apply_kit_theme(ctx, pref);

    for _ in 0..2 {
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| draw(ctx, &palette),
        );
    }

    let start = Instant::now();
    for _ in 0..2 {
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| draw(ctx, &palette),
        );
    }
    let output = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |ctx| draw(ctx, &palette),
    );
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;

    assert_no_clipped_shapes(&output.shapes, screen, 2.0);

    let mut rendered_texts = Vec::new();
    let mut primary_cta_rects = Vec::new();

    walk_shapes(&output.shapes, &mut |_clip, shape| match shape {
        Shape::Text(text_shape) => {
            let s = text_shape.galley.text().trim();
            if !s.is_empty() {
                rendered_texts.push(s.to_owned());
            }
        }
        Shape::Rect(rect_shape)
            if rect_shape.blur_width == 0.0
                && (rect_shape.fill == palette.primary
                    || rect_shape.fill == palette.primary_container)
                && (rect_shape.rect.height() - CONTROL_HEIGHT).abs() <= 2.0
                && rect_shape.rect.width() >= CONTROL_HEIGHT =>
        {
            primary_cta_rects.push(rect_shape.rect);
        }
        _ => {}
    });

    assert_clean_rendered_copy(&rendered_texts);

    SnapshotFrame {
        rendered_texts,
        primary_cta_rects,
        elapsed_ms,
    }
}

fn sample_entry() -> VaultEntryInfo {
    VaultEntryInfo {
        name: "github-ci-pat".to_owned(),
        format: Some("v2".to_owned()),
        receiver_present: Some(true),
        receiver_command: Some("gh auth login --with-token".to_owned()),
        kind: Some("token".to_owned()),
        description: Some("CI automation token".to_owned()),
        tags: vec!["ci".to_owned(), "prod".to_owned()],
        expects: None,
        receiver_target: Some("gh-cli".to_owned()),
        receivers: Vec::new(),
    }
}

fn fixture_vault_dir() -> PathBuf {
    PathBuf::from("/var/folders/vault/production/workstation/ui/pin-vault-settings-snapshot")
}

fn ready_outer_status() -> OuterLayerStatus {
    OuterLayerStatus {
        layer_name: "System Keychain".to_owned(),
        ready: true,
        custom_wrapper_configured: false,
        summary: "Device protection is ready".to_owned(),
        guidance: None,
    }
}

fn setup_required_outer_status() -> OuterLayerStatus {
    OuterLayerStatus {
        layer_name: "Linux Secret Service".to_owned(),
        ready: false,
        custom_wrapper_configured: false,
        summary: "Device protection requires setup".to_owned(),
        guidance: Some("Install gnome-keyring or configure PIN_VAULT_WRAP.".to_owned()),
    }
}

#[derive(Clone, Copy)]
enum SettingsScenario {
    Ready,
    SetupRequired,
    ActiveCountdowns,
    UpdateAvailable,
}

impl SettingsScenario {
    fn name(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::SetupRequired => "setup-required",
            Self::ActiveCountdowns => "active-countdowns",
            Self::UpdateAvailable => "update-available",
        }
    }
}

fn build_scenario(
    scenario: SettingsScenario,
    theme: ThemePreference,
    now: Instant,
) -> (VaultUiState, OuterLayerStatus) {
    let mut state = VaultUiState::load(fixture_vault_dir()).expect("load fixture vault state");
    state.view = ManagerView::VaultSettings;
    state.theme = theme;
    state.available_update = None;

    match scenario {
        SettingsScenario::Ready => {
            state.entries = vec![sample_entry()];
            (state, ready_outer_status())
        }
        SettingsScenario::SetupRequired => {
            state.entries.clear();
            (state, setup_required_outer_status())
        }
        SettingsScenario::ActiveCountdowns => {
            state.entries = vec![sample_entry()];
            state.viewed_secret = Some(ViewedSecretState {
                entry_name: "github-ci-pat".to_owned(),
                format: EntryFormat::PinVault4,
                secret_utf8: Some(Zeroizing::new("fixture-secret-value".to_owned())),
                secret_len: 20,
                secrets: Vec::new(),
                note: Zeroizing::new(String::new()),
                receiver_count: 1,
                receiver_command: Zeroizing::new("gh auth login --with-token".to_owned()),
                verified_receivers: Vec::new(),
                revealed: false,
                expires_at: now + Duration::from_secs(18),
            });
            state.clipboard_dirty = true;
            state.clipboard_clear_at = Some(now + Duration::from_secs(12));
            (state, ready_outer_status())
        }
        SettingsScenario::UpdateAvailable => {
            state.entries = vec![sample_entry()];
            state.available_update = Some("9.9.9".to_owned());
            (state, ready_outer_status())
        }
    }
}

#[test]
fn settings_screen_snapshot_matrix_passes_across_states_themes_and_viewports() {
    let ctx = Context::default();
    let now = Instant::now();
    let scenarios = [
        SettingsScenario::Ready,
        SettingsScenario::SetupRequired,
        SettingsScenario::ActiveCountdowns,
        SettingsScenario::UpdateAvailable,
    ];
    let themes = [
        ("light", ThemePreference::Light),
        ("dark", ThemePreference::Dark),
    ];
    let viewports = [
        ("desktop-1280x800", Vec2::new(1280.0, 800.0)),
        ("compact-720x540", Vec2::new(720.0, 540.0)),
    ];

    for scenario in scenarios {
        for (theme_name, pref) in themes {
            for (vp_name, size) in viewports {
                let (mut state, outer) = build_scenario(scenario, pref, now);
                let mut dialog_focus_armed = false;

                let snap = run_headless_frame(&ctx, size, pref, |ctx, p| {
                    render_vault_settings_panel(
                        ctx,
                        &mut state,
                        p,
                        &outer,
                        now,
                        &mut dialog_focus_armed,
                    );
                });

                let label = format!("{}/{theme_name}/{vp_name}", scenario.name());

                assert!(
                    snap.primary_cta_rects.len() <= 1,
                    "{label}: expected <= 1 Primary CTA, got {}",
                    snap.primary_cta_rects.len()
                );

                // Core Option C floating-sheet structural copy visible above the fold.
                for expected in [
                    "Settings & security",
                    "Appearance",
                    "System",
                    "Light",
                    "Dark",
                    "Security",
                    "Change PIN",
                    "Vault location",
                    "Reload",
                    "Updates",
                ] {
                    assert!(
                        snap.contains_text(expected),
                        "{label}: missing expected text {expected:?}; rendered={:?}",
                        snap.rendered_texts
                    );
                }

                let full_height = size.y >= 760.0;
                if full_height {
                    assert!(
                        snap.contains_text("Local-only vault."),
                        "{label}: missing local-only footer; rendered={:?}",
                        snap.rendered_texts
                    );
                }

                // State-specific Option C assertions (jargon stays collapsed in Device protection).
                match scenario {
                    SettingsScenario::Ready => {
                        assert_eq!(snap.primary_cta_rects.len(), 0, "{label}: expected 0 Primary CTAs");
                        if full_height {
                            assert!(snap.contains_text("Device protection"), "{label}: missing Device protection");
                            assert!(snap.contains_text("Active"), "{label}: missing Active badge");
                        }
                    }
                    SettingsScenario::SetupRequired => {
                        assert_eq!(snap.primary_cta_rects.len(), 0, "{label}: expected 0 Primary CTAs");
                        if full_height {
                            assert!(snap.contains_text("Device protection"), "{label}: missing Device protection");
                            assert!(
                                snap.contains_text("Setup needed"),
                                "{label}: missing Setup required badge"
                            );
                        }
                    }
                    SettingsScenario::ActiveCountdowns => {
                        assert_eq!(snap.primary_cta_rects.len(), 0, "{label}: expected 0 Primary CTAs");
                        if full_height {
                            assert!(snap.contains_text("Device protection"), "{label}: missing Device protection");
                            assert!(snap.contains_text("Active"), "{label}: missing Active badge");
                        }
                    }
                    SettingsScenario::UpdateAvailable => {
                        if full_height {
                            assert_eq!(
                                snap.primary_cta_rects.len(),
                                1,
                                "{label}: expected 1 Primary CTA"
                            );
                            assert!(
                                snap.contains_text("Update to v9.9.9"),
                                "{label}: missing update button"
                            );
                        }
                    }
                }

                assert!(
                    snap.elapsed_ms < 25.0,
                    "{label}: frame took {:.2} ms",
                    snap.elapsed_ms
                );
            }
        }
    }

    assert_fonts_no_tofu(&ctx, "Settings Vault PIN Настройки Хранилище 0123456789");
}

fn click_text_center(
    ctx: &Context,
    size: Vec2,
    pref: ThemePreference,
    needle: &str,
    mut draw: impl FnMut(&Context, &Palette),
) -> bool {
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    let palette = apply_kit_theme(ctx, pref);

    for _ in 0..2 {
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| draw(ctx, &palette),
        );
    }
    let output = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |ctx| draw(ctx, &palette),
    );

    let mut target_pos = None;
    walk_shapes(&output.shapes, &mut |_clip, shape| {
        if let Shape::Text(text_shape) = shape {
            if text_shape.galley.text().trim() == needle {
                target_pos = Some(shape.visual_bounding_rect().center());
            }
        }
    });

    let Some(pos) = target_pos else {
        return false;
    };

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
    let _ = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        },
        |ctx| draw(ctx, &palette),
    );
    true
}

#[test]
fn settings_screen_interactions_update_state_and_respect_disabled_repin() {
    let ctx = Context::default();
    let now = Instant::now();
    let size = Vec2::new(1280.0, 1024.0);

    // 1. Clicking Dark chip updates state.theme.
    let (mut state, outer) = build_scenario(SettingsScenario::Ready, ThemePreference::Light, now);
    let mut focus_armed = false;
    assert!(click_text_center(&ctx, size, ThemePreference::Light, "Dark", |ctx, p| {
        render_vault_settings_panel(ctx, &mut state, p, &outer, now, &mut focus_armed);
    }));
    assert_eq!(state.theme, ThemePreference::Dark);

    // 2. Expanding Security disclosure then clicking Change vault PIN opens Repin dialog.
    assert!(click_text_center(&ctx, size, ThemePreference::Dark, "Security", |ctx, p| {
        render_vault_settings_panel(ctx, &mut state, p, &outer, now, &mut focus_armed);
    }));
    assert!(click_text_center(&ctx, size, ThemePreference::Dark, "Change PIN", |ctx, p| {
        render_vault_settings_panel(ctx, &mut state, p, &outer, now, &mut focus_armed);
    }));
    assert!(matches!(state.active_dialog, ActiveDialog::Repin { .. }));
    assert!(focus_armed);

    // 3. Clicking Change vault PIN when empty does nothing (disabled).
    let (mut empty_state, empty_outer) =
        build_scenario(SettingsScenario::SetupRequired, ThemePreference::Light, now);
    let mut empty_focus = false;
    let empty_ctx = Context::default();
    assert!(click_text_center(&empty_ctx, size, ThemePreference::Light, "Security", |ctx, p| {
        render_vault_settings_panel(ctx, &mut empty_state, p, &empty_outer, now, &mut empty_focus);
    }));
    assert!(click_text_center(&empty_ctx, size, ThemePreference::Light, "Change PIN", |ctx, p| {
        render_vault_settings_panel(ctx, &mut empty_state, p, &empty_outer, now, &mut empty_focus);
    }));
    assert!(matches!(empty_state.active_dialog, ActiveDialog::None));
    assert!(!empty_focus);

    // 4. Expanding Device protection and clicking Clear now wipes viewed secret & clipboard.
    let (mut active_state, active_outer) =
        build_scenario(SettingsScenario::ActiveCountdowns, ThemePreference::Light, now);
    let mut active_focus = false;
    let active_ctx = Context::default();
    assert!(click_text_center(&active_ctx, size, ThemePreference::Light, "Device protection", |ctx, p| {
        render_vault_settings_panel(ctx, &mut active_state, p, &active_outer, now, &mut active_focus);
    }));
    assert!(click_text_center(&active_ctx, size, ThemePreference::Light, "Clear now", |ctx, p| {
        render_vault_settings_panel(ctx, &mut active_state, p, &active_outer, now, &mut active_focus);
    }));
    assert!(active_state.viewed_secret.is_none());
    assert!(active_state.take_clipboard_wipe_request());

    // 5. Clicking Close dialog closes the Settings floating sheet and returns to Entries view.
    let (mut nav_state, nav_outer) =
        build_scenario(SettingsScenario::Ready, ThemePreference::Light, now);
    let mut nav_focus = false;
    let nav_ctx = Context::default();
    let nav_screen = Rect::from_min_size(Pos2::ZERO, size);
    let nav_palette = apply_kit_theme(&nav_ctx, ThemePreference::Light);
    for _ in 0..3 {
        let _ = nav_ctx.run(
            RawInput {
                screen_rect: Some(nav_screen),
                ..Default::default()
            },
            |ctx| render_vault_settings_panel(ctx, &mut nav_state, &nav_palette, &nav_outer, now, &mut nav_focus),
        );
    }
    let (_, close_rect) = pin_vault_gui::kit::primitives::recorded_a11y_controls(&nav_ctx)
        .into_iter()
        .find(|(label, _)| label == "Close dialog")
        .expect("Settings sheet must expose Close dialog button");
    let close_pos = close_rect.center();
    let _ = nav_ctx.run(
        RawInput {
            screen_rect: Some(nav_screen),
            events: vec![
                Event::PointerMoved(close_pos),
                Event::PointerButton {
                    pos: close_pos,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
                Event::PointerButton {
                    pos: close_pos,
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                },
            ],
            ..Default::default()
        },
        |ctx| render_vault_settings_panel(ctx, &mut nav_state, &nav_palette, &nav_outer, now, &mut nav_focus),
    );
    assert_eq!(nav_state.view, ManagerView::Entries);
    assert!(SECRET_AUTO_CLEAR_DURATION.as_secs() > 0);
}
