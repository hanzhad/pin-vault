//! Fast headless snapshot, geometry, CTA hierarchy, and scroll/focus reset tests for Home (`screens::home`).

use std::time::{Duration, Instant};

use egui::epaint::ClippedShape;
use egui::{
    Context, Event, FontFamily, FontId, Key, Modifiers, PointerButton, Pos2, RawInput, Rect,
    Shape, Vec2,
};
use pin_vault_core::meta::{EntryFormat, ReceiverMetadata, VaultEntryInfo};
use pin_vault_gui::errors::OuterLayerStatus;
use pin_vault_gui::kit::tokens::{
    apply_kit_theme, font_family_medium, Palette, ThemePreference, CHIP_HEIGHT, CONTROL_HEIGHT,
};
use pin_vault_gui::screens::home::{render_home_screen, HomeListState};
use pin_vault_gui::kit::primitives::recorded_a11y_controls;
use pin_vault_gui::state::{
    ActiveDialog, StatusBanner, UnlockScope, VaultUiState, ViewedSecretState,
};
use zeroize::Zeroizing;

struct FrameCapture {
    rendered_texts: Vec<String>,
    primary_cta_rects: Vec<Rect>,
    chip_rects: Vec<Rect>,
    elapsed_ms: f64,
}

impl FrameCapture {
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
            "shape {v:?} overflows screen horizontally {screen:?} (clip={clip:?})"
        );
        let is_unscrolled_full_viewport =
            (clip.min.y - screen.min.y).abs() <= eps && (clip.max.y - screen.max.y).abs() <= eps;
        if is_unscrolled_full_viewport {
            assert!(
                v.min.y >= screen.min.y - eps && v.max.y <= screen.max.y + eps,
                "unscrolled shape {v:?} overflows screen vertically {screen:?}"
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
        assert!(!text.contains("DEMO"), "forbidden DEMO slop in {text:?}");
        assert!(
            !text.contains("Encrypted on disk"),
            "forbidden placeholder slop in {text:?}"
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
                    "font `{name}` produced .notdef for {ch:?}"
                );
            }
        }
    });
}

fn run_home_frame(
    ctx: &Context,
    size: Vec2,
    pref: ThemePreference,
    state: &mut VaultUiState,
    home_state: &mut HomeListState,
    outer_status: &OuterLayerStatus,
) -> FrameCapture {
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    let p: Palette = apply_kit_theme(ctx, pref);
    let mut focus_armed = false;

    for _ in 0..2 {
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                render_home_screen(ctx, state, home_state, &p, outer_status, &mut focus_armed);
            },
        );
    }

    let start = Instant::now();
    let output = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |ctx| {
            render_home_screen(ctx, state, home_state, &p, outer_status, &mut focus_armed);
        },
    );
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;

    assert_no_clipped_shapes(&output.shapes, screen, 2.0);

    let mut rendered_texts = Vec::new();
    let mut primary_cta_rects = Vec::new();
    let mut chip_rects = Vec::new();

    walk_shapes(&output.shapes, &mut |_clip, shape| match shape {
        Shape::Text(text_shape) => {
            let s = text_shape.galley.text().trim();
            if !s.is_empty() {
                rendered_texts.push(s.to_owned());
            }
        }
        Shape::Rect(rect_shape)
            if rect_shape.blur_width == 0.0
                && (rect_shape.fill == p.primary || rect_shape.fill == p.primary_container)
                && (rect_shape.rect.height() - CONTROL_HEIGHT).abs() <= 2.0
                && rect_shape.rect.width() >= CONTROL_HEIGHT =>
        {
            primary_cta_rects.push(rect_shape.rect);
        }
        Shape::Rect(rect_shape)
            if rect_shape.blur_width == 0.0
                && (rect_shape.rect.height() - CHIP_HEIGHT).abs() <= 1.0
                && rect_shape.rect.width() >= 28.0
                && (rect_shape.fill == p.primary_container
                    || rect_shape.fill == p.secondary_container
                    || rect_shape.fill == p.surface_container
                    || rect_shape.fill == p.surface_container_lowest
                    || rect_shape.fill == p.surface_container_high) =>
        {
            chip_rects.push(rect_shape.rect);
        }
        _ => {}
    });

    assert_clean_rendered_copy(&rendered_texts);

    FrameCapture {
        rendered_texts,
        primary_cta_rects,
        chip_rects,
        elapsed_ms,
    }
}

fn empty_state() -> VaultUiState {
    let dir = std::env::temp_dir().join("pv-home-snap-empty");
    let _ = std::fs::create_dir_all(&dir);
    VaultUiState::load(dir).expect("load empty vault state")
}

fn make_entry(
    name: &str,
    desc: &str,
    kind: &str,
    tags: &[&str],
    receivers: &[(&str, &str)],
) -> VaultEntryInfo {
    VaultEntryInfo {
        name: name.to_owned(),
        format: Some("v2".to_owned()),
        receiver_present: Some(!receivers.is_empty()),
        receiver_command: receivers.first().map(|(_, cmd)| (*cmd).to_owned()),
        kind: Some(kind.to_owned()),
        description: Some(desc.to_owned()),
        tags: tags.iter().map(|t| (*t).to_owned()).collect(),
        expects: None,
        receiver_target: receivers.first().map(|(target, _)| (*target).to_owned()),
        receivers: receivers
            .iter()
            .map(|(target, cmd)| ReceiverMetadata {
                target: (*target).to_owned(),
                command: (*cmd).to_owned(),
                tags: Vec::new(),
                binding: Default::default(),
                payload_mode: Default::default(),
            })
            .collect(),
    }
}

fn populated_state() -> VaultUiState {
    let mut state = empty_state();
    state.entries = vec![
        make_entry(
            "github-ci-pat",
            "GitHub Actions runner token",
            "token",
            &["ci", "github"],
            &[
                ("runner-vps", "gh auth login --with-token"),
                ("local-docker", "gh auth login --with-token"),
            ],
        ),
        make_entry(
            "aws-staging-deploy",
            "Staging container registry credential",
            "api-key",
            &["cloud", "staging"],
            &[("ecr-login", "aws ecr get-login-password")],
        ),
        make_entry(
            "ssh-bastion-key",
            "Production bastion passphrase",
            "ssh-key",
            &["ssh", "prod"],
            &[],
        ),
        make_entry(
            "grafana-api-key",
            "Observability read token",
            "api-key",
            &["prod", "metrics"],
            &[("grafana-cli", "grafana-cli auth")],
        ),
        make_entry(
            "npm-publish-token",
            "Package release automation token",
            "token",
            &["release", "ci"],
            &[("npm-ci", "npm config set token")],
        ),
        make_entry(
            "postgres-readonly",
            "Analytics replica password",
            "password",
            &["database", "analytics"],
            &[],
        ),
        make_entry(
            "cloudflare-dns-token",
            "ACME DNS challenge token",
            "token",
            &["dns", "tls"],
            &[("certbot", "certbot renew")],
        ),
    ];
    state.selected_entry = Some("github-ci-pat".to_owned());
    state
}

fn ready_outer() -> OuterLayerStatus {
    OuterLayerStatus {
        layer_name: "windows-dpapi".to_owned(),
        ready: true,
        custom_wrapper_configured: false,
        summary: "Outer layer ready (windows-dpapi)".to_owned(),
        guidance: None,
    }
}

fn unready_outer() -> OuterLayerStatus {
    OuterLayerStatus {
        layer_name: "headless-linux".to_owned(),
        ready: false,
        custom_wrapper_configured: false,
        summary: "Outer layer unavailable (headless-linux)".to_owned(),
        guidance: Some(
            "Set PIN_VAULT_WRAP to a wrapper executable before saving secrets.".to_owned(),
        ),
    }
}

#[test]
fn home_matrix_onboarding_populated_filtered_themes_and_viewports() {
    let ctx = Context::default();
    let themes = [("light", ThemePreference::Light), ("dark", ThemePreference::Dark)];
    let viewports = [
        ("1280x800", Vec2::new(1280.0, 800.0)),
        ("720x540", Vec2::new(720.0, 540.0)),
    ];

    for (theme_name, pref) in themes {
        for (vp_name, size) in viewports {
            // 1. S1a Empty-vault onboarding (unready outer layer + update strip + snackbar).
            let mut state = empty_state();
            state.available_update = Some("3.2.0".to_owned());
            state.status_banner = Some(StatusBanner::info("Vault loaded from disk."));
            let mut home_state = HomeListState::new();
            let snap = run_home_frame(&ctx, size, pref, &mut state, &mut home_state, &unready_outer());

            assert_eq!(
                snap.primary_cta_rects.len(),
                1,
                "onboarding {theme_name}/{vp_name} must render exactly 1 Primary CTA"
            );
            assert!(snap.contains_text("pin-vault"));
            assert!(snap.contains_text("Your local vault is ready"));
            assert!(snap.contains_text("Add first secret"));
            assert!(snap.contains_text("Set PIN_VAULT_WRAP"));
            assert!(snap.contains_text("Update v3.2.0 available"));
            assert!(snap.contains_text("Vault loaded from disk."));
            assert!(
                snap.elapsed_ms < 25.0,
                "onboarding {theme_name}/{vp_name} frame took {:.2} ms",
                snap.elapsed_ms
            );

            // 2. S1b Populated Home workspace (single-row All | Apps | Logins chips + <= 1 Primary CTA).
            let mut state = populated_state();
            state.status_banner = Some(StatusBanner::success("Delivered 2 receivers for github-ci-pat."));
            let mut home_state = HomeListState::new();
            let snap = run_home_frame(&ctx, size, pref, &mut state, &mut home_state, &ready_outer());

            assert_eq!(
                snap.primary_cta_rects.len(),
                1,
                "populated {theme_name}/{vp_name} must render exactly 1 Primary CTA"
            );
            assert!(snap.contains_text("Unlock all"));
            assert!(snap.contains_text("All"));
            assert!(snap.contains_text("Apps"));
            assert!(snap.contains_text("Logins"));
            assert!(snap.contains_text("github-ci-pat"));
            if size.y >= 700.0 {
                assert!(snap.contains_text("ssh-bastion-key"));
            }
            assert!(snap.contains_text("Delivered 2 receivers for github-ci-pat."));

            // Single-row filter chip invariant: all visible chips share the same vertical row.
            assert!(
                !snap.chip_rects.is_empty(),
                "populated {theme_name}/{vp_name} expected filter chip rects"
            );
            let first_y = snap.chip_rects[0].center().y;
            for r in &snap.chip_rects {
                assert!(
                    (r.center().y - first_y).abs() <= 2.0,
                    "filter chip wrapped to a second row on {theme_name}/{vp_name}: {r:?} vs y={first_y}"
                );
            }

            // 3. S1b Filtered subset (active tag filter + overflow popover open).
            state.tag_filter = Some("prod".to_owned());
            state.tag_overflow_open = true;
            let snap = run_home_frame(&ctx, size, pref, &mut state, &mut home_state, &ready_outer());
            assert!(snap.primary_cta_rects.len() <= 1);
            assert!(snap.contains_text("ssh-bastion-key"));
            assert!(snap.contains_text("grafana-api-key"));
            assert!(!snap.contains_text("aws-staging-deploy"));

            // 4. S1b Empty filtered state + Clear filters.
            state.tag_overflow_open = false;
            state.search_text = "no-such-secret-entry".to_owned();
            let snap = run_home_frame(&ctx, size, pref, &mut state, &mut home_state, &ready_outer());
            assert!(snap.primary_cta_rects.len() <= 1);
            assert!(snap.contains_text("No matching entries"));
            if size.y >= 700.0 {
                assert!(snap.contains_text("Clear filters"));
            }
        }
    }

    assert_fonts_no_tofu(&ctx, "PinVault Unlock Settings Настройки Хранилище 0123456789");
}

#[test]
fn filter_and_search_changes_reset_scroll_offset_and_clamp_focus() {
    let ctx = Context::default();
    let mut state = populated_state();
    // Add enough entries so the list overflows vertically at 720x540.
    for idx in 0..16 {
        state.entries.push(make_entry(
            &format!("service-token-{idx:02}"),
            "Automated service deployment credential",
            "token",
            &["ops"],
            &[("deploy-cli", "deploy-cli login")],
        ));
    }
    let mut home_state = HomeListState::new();
    let outer = ready_outer();
    let size = Vec2::new(720.0, 540.0);

    // Initial render settles state.
    let _ = run_home_frame(&ctx, size, ThemePreference::Light, &mut state, &mut home_state, &outer);

    // Simulate deep scroll and focus near the end of the unfiltered list.
    home_state.scroll_offset = 240.0;
    home_state.focused_index = Some(state.entries.len() - 1);

    // Narrow to a 2-item tag filter ("prod": ssh-bastion-key, grafana-api-key).
    state.tag_filter = Some("prod".to_owned());
    let _ = run_home_frame(&ctx, size, ThemePreference::Light, &mut state, &mut home_state, &outer);

    assert_eq!(
        home_state.scroll_offset, 0.0,
        "scrollOffset must reset to 0 when tag filter changes"
    );
    let prod_count = state.filtered_entries().len();
    assert_eq!(prod_count, 2);
    assert_eq!(
        home_state.focused_index,
        Some(prod_count - 1),
        "focus must clamp to [0, count - 1] on tag filter change"
    );

    // Now search for a term matching 0 entries.
    home_state.scroll_offset = 120.0;
    state.search_text = "unmatched-filter-query".to_owned();
    let _ = run_home_frame(&ctx, size, ThemePreference::Light, &mut state, &mut home_state, &outer);

    assert_eq!(
        home_state.scroll_offset, 0.0,
        "scrollOffset must reset to 0 when search text changes"
    );
    assert_eq!(
        home_state.focused_index, None,
        "focus must clear to None when filtered count is 0"
    );

    // Clear search -> focus returns within [0, count - 1].
    state.search_text.clear();
    let _ = run_home_frame(&ctx, size, ThemePreference::Light, &mut state, &mut home_state, &outer);
    assert_eq!(home_state.scroll_offset, 0.0);
    assert!(
        home_state.focused_index.is_some_and(|i| i < prod_count),
        "focus must be clamped within [0, count - 1] after clearing search"
    );
}

#[test]
fn escape_closes_inspector_clears_viewed_secret_and_preserves_search_text() {
    let ctx = Context::default();
    let mut state = populated_state();
    state.inspector_open = true;
    state.search_text = "keep".to_owned();
    state.viewed_secret = Some(ViewedSecretState {
        entry_name: "ssh-bastion-key".to_owned(),
        format: EntryFormat::PinVault4,
        secret_utf8: Some(Zeroizing::new("fixture-secret-value".to_owned())),
        secret_len: 20,
        secrets: Vec::new(),
        note: Zeroizing::new(String::new()),
        receiver_count: 1,
        receiver_command: Zeroizing::new("ssh-add -".to_owned()),
        verified_receivers: Vec::new(),
        revealed: true,
        expires_at: Instant::now() + Duration::from_secs(30),
    });

    let mut home_state = HomeListState::new();
    let outer = ready_outer();
    let size = Vec2::new(1024.0, 720.0);

    // Settle initial frame before sending Escape.
    let _ = run_home_frame(
        &ctx,
        size,
        ThemePreference::Light,
        &mut state,
        &mut home_state,
        &outer,
    );

    let mut input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
        ..Default::default()
    };
    input.events.push(Event::Key {
        key: Key::Escape,
        physical_key: Some(Key::Escape),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    });
    let mut dialog_focus_armed = false;
    let _ = ctx.run(input, |ctx| {
        let p = apply_kit_theme(ctx, ThemePreference::Light);
        render_home_screen(
            ctx,
            &mut state,
            &mut home_state,
            &p,
            &outer,
            &mut dialog_focus_armed,
        );
    });

    assert!(
        !state.inspector_open,
        "Escape must close the open inspector drawer"
    );
    assert!(
        state.viewed_secret.is_none(),
        "Escape must clear viewed_secret when closing the inspector"
    );
    assert_eq!(
        state.search_text, "keep",
        "Escape closing inspector must not fall through to clear search_text"
    );
}

#[allow(clippy::too_many_arguments)]
fn run_home_with_events(
    ctx: &Context,
    size: Vec2,
    pref: ThemePreference,
    state: &mut VaultUiState,
    home_state: &mut HomeListState,
    outer_status: &OuterLayerStatus,
    dialog_focus_armed: &mut bool,
    events: Vec<Event>,
) -> egui::FullOutput {
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    let p: Palette = apply_kit_theme(ctx, pref);
    ctx.run(
        RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        },
        |ctx| {
            render_home_screen(ctx, state, home_state, &p, outer_status, dialog_focus_armed);
        },
    )
}

fn find_unclipped_text_rects(
    shapes: &[ClippedShape],
    needle: &str,
    screen: Rect,
    eps: f32,
) -> Vec<Rect> {
    let mut rects = Vec::new();
    walk_shapes(shapes, &mut |clip, shape| {
        if let Shape::Text(text_shape) = shape {
            if text_shape.galley.text().trim() == needle {
                let v = shape.visual_bounding_rect();
                if v.is_finite()
                    && v.width() > 0.0
                    && v.height() > 0.0
                    && clip.is_finite()
                    && v.min.x >= screen.min.x - eps
                    && v.max.x <= screen.max.x + eps
                    && v.min.y >= screen.min.y - eps
                    && v.max.y <= screen.max.y + eps
                    && v.min.x >= clip.min.x - eps
                    && v.max.x <= clip.max.x + eps
                    && v.min.y >= clip.min.y - eps
                    && v.max.y <= clip.max.y + eps
                {
                    rects.push(v);
                }
            }
        }
    });
    rects
}

fn find_a11y_rect(ctx: &Context, label: &str) -> Option<Rect> {
    recorded_a11y_controls(ctx)
        .into_iter()
        .find(|(name, _)| name == label)
        .map(|(_, rect)| rect)
}

fn assert_rect_inside_screen(rect: Rect, screen: Rect, eps: f32, label: &str) {
    assert!(
        rect.is_finite()
            && rect.width() > 0.0
            && rect.height() > 0.0
            && rect.min.x >= screen.min.x - eps
            && rect.max.x <= screen.max.x + eps
            && rect.min.y >= screen.min.y - eps
            && rect.max.y <= screen.max.y + eps,
        "{label} rect {rect:?} overflows screen {screen:?}"
    );
}

#[test]
fn home_populated_header_order_unlock_all_and_icon_only_add() {
    let outer = ready_outer();
    for size in [Vec2::new(1280.0, 800.0), Vec2::new(720.0, 540.0)] {
        let ctx = Context::default();
        let mut state = populated_state();
        let mut home_state = HomeListState::new();
        let screen = Rect::from_min_size(Pos2::ZERO, size);

        let snap = run_home_frame(
            &ctx,
            size,
            ThemePreference::Light,
            &mut state,
            &mut home_state,
            &outer,
        );
        assert_eq!(
            snap.primary_cta_rects.len(),
            1,
            "expected strictly 1 Primary CTA on populated Home at {size:?}, got {}",
            snap.primary_cta_rects.len()
        );

        let mut dialog_focus_armed = false;
        let output = run_home_with_events(
            &ctx,
            size,
            ThemePreference::Light,
            &mut state,
            &mut home_state,
            &outer,
            &mut dialog_focus_armed,
            Vec::new(),
        );
        assert_no_clipped_shapes(&output.shapes, screen, 2.0);

        let pin_vault_rect = *find_unclipped_text_rects(&output.shapes, "pin-vault", screen, 2.0)
            .first()
            .unwrap_or_else(|| panic!("missing visible \"pin-vault\" label at {size:?}"));

        let unlock_all_rect = *find_unclipped_text_rects(&output.shapes, "Unlock all", screen, 2.0)
            .first()
            .unwrap_or_else(|| {
                panic!("missing visible unclipped \"Unlock all\" control at {size:?}")
            });

        assert!(
            find_unclipped_text_rects(&output.shapes, "Add", screen, 2.0).is_empty(),
            "header Add button at {size:?} must be icon-only with no visible \"Add\" text label"
        );

        let add_btn_rect = find_a11y_rect(&ctx, "Add").unwrap_or_else(|| {
            panic!("missing icon-only accessible \"Add\" button at {size:?}")
        });
        assert_rect_inside_screen(add_btn_rect, screen, 2.0, "Add icon button");

        let settings_btn_rect = find_a11y_rect(&ctx, "Settings").unwrap_or_else(|| {
            panic!("missing icon-only accessible \"Settings\" button at {size:?}")
        });
        assert_rect_inside_screen(settings_btn_rect, screen, 2.0, "Settings icon button");

        // All header controls sit on the same top header row.
        let header_y = pin_vault_rect.center().y;
        for (name, rect) in [
            ("Unlock all", unlock_all_rect),
            ("Add", add_btn_rect),
            ("Settings", settings_btn_rect),
        ] {
            assert!(
                (rect.center().y - header_y).abs() <= 8.0,
                "{name} ({rect:?}) is not aligned on the top header row with pin-vault ({pin_vault_rect:?}) at {size:?}"
            );
        }

        // Strict horizontal left-to-right order: pin-vault < Unlock all < Add < Settings.
        assert!(
            pin_vault_rect.max.x <= unlock_all_rect.min.x,
            "expected pin-vault ({pin_vault_rect:?}) < Unlock all ({unlock_all_rect:?}) at {size:?}"
        );
        assert!(
            unlock_all_rect.max.x <= add_btn_rect.min.x,
            "expected Unlock all ({unlock_all_rect:?}) < Add ({add_btn_rect:?}) at {size:?}"
        );
        assert!(
            add_btn_rect.max.x <= settings_btn_rect.min.x,
            "expected Add ({add_btn_rect:?}) < Settings ({settings_btn_rect:?}) at {size:?}"
        );
    }
}

#[test]
fn clicking_unlock_all_opens_unlock_dialog_with_all_scope() {
    let outer = ready_outer();
    for size in [Vec2::new(1280.0, 800.0), Vec2::new(720.0, 540.0)] {
        let ctx = Context::default();
        let mut state = populated_state();
        let mut home_state = HomeListState::new();
        let screen = Rect::from_min_size(Pos2::ZERO, size);
        let mut dialog_focus_armed = false;

        let _ = run_home_with_events(
            &ctx,
            size,
            ThemePreference::Light,
            &mut state,
            &mut home_state,
            &outer,
            &mut dialog_focus_armed,
            Vec::new(),
        );
        let settled = run_home_with_events(
            &ctx,
            size,
            ThemePreference::Light,
            &mut state,
            &mut home_state,
            &outer,
            &mut dialog_focus_armed,
            Vec::new(),
        );

        let target = find_unclipped_text_rects(&settled.shapes, "Unlock all", screen, 2.0)
            .first()
            .unwrap_or_else(|| {
                panic!("missing clickable \"Unlock all\" control on populated Home at {size:?}")
            })
            .center();

        let _ = run_home_with_events(
            &ctx,
            size,
            ThemePreference::Light,
            &mut state,
            &mut home_state,
            &outer,
            &mut dialog_focus_armed,
            vec![
                Event::PointerMoved(target),
                Event::PointerButton {
                    pos: target,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        let _ = run_home_with_events(
            &ctx,
            size,
            ThemePreference::Light,
            &mut state,
            &mut home_state,
            &outer,
            &mut dialog_focus_armed,
            vec![Event::PointerButton {
                pos: target,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );

        assert!(
            matches!(
                state.active_dialog,
                ActiveDialog::Unlock {
                    scope: UnlockScope::All,
                    ..
                }
            ),
            "clicking \"Unlock all\" at {size:?} must open ActiveDialog::Unlock with UnlockScope::All"
        );
        assert!(
            dialog_focus_armed,
            "clicking \"Unlock all\" at {size:?} must set dialog_focus_armed = true"
        );
    }
}

#[test]
fn clicking_accessible_add_opens_add_entry_dialog() {
    let outer = ready_outer();
    for size in [Vec2::new(1280.0, 800.0), Vec2::new(720.0, 540.0)] {
        let ctx = Context::default();
        let mut state = populated_state();
        let mut home_state = HomeListState::new();
        let mut dialog_focus_armed = false;

        let _ = run_home_with_events(
            &ctx,
            size,
            ThemePreference::Light,
            &mut state,
            &mut home_state,
            &outer,
            &mut dialog_focus_armed,
            Vec::new(),
        );
        let _ = run_home_with_events(
            &ctx,
            size,
            ThemePreference::Light,
            &mut state,
            &mut home_state,
            &outer,
            &mut dialog_focus_armed,
            Vec::new(),
        );

        let target = find_a11y_rect(&ctx, "Add")
            .unwrap_or_else(|| {
                panic!("missing icon-only accessible \"Add\" button at {size:?}")
            })
            .center();

        let _ = run_home_with_events(
            &ctx,
            size,
            ThemePreference::Light,
            &mut state,
            &mut home_state,
            &outer,
            &mut dialog_focus_armed,
            vec![
                Event::PointerMoved(target),
                Event::PointerButton {
                    pos: target,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        let _ = run_home_with_events(
            &ctx,
            size,
            ThemePreference::Light,
            &mut state,
            &mut home_state,
            &outer,
            &mut dialog_focus_armed,
            vec![Event::PointerButton {
                pos: target,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );

        assert!(
            matches!(state.active_dialog, ActiveDialog::AddEntry(_)),
            "clicking accessible \"Add\" at {size:?} must open ActiveDialog::AddEntry"
        );
        assert!(
            dialog_focus_armed,
            "clicking accessible \"Add\" at {size:?} must set dialog_focus_armed = true"
        );
    }
}

#[test]
fn home_empty_onboarding_hides_unlock_all_and_add_controls() {
    let outer = ready_outer();
    for size in [Vec2::new(1280.0, 800.0), Vec2::new(720.0, 540.0)] {
        let ctx = Context::default();
        let mut state = empty_state();
        assert!(state.entries.is_empty());
        let mut home_state = HomeListState::new();
        let screen = Rect::from_min_size(Pos2::ZERO, size);
        let mut dialog_focus_armed = false;

        let output = run_home_with_events(
            &ctx,
            size,
            ThemePreference::Light,
            &mut state,
            &mut home_state,
            &outer,
            &mut dialog_focus_armed,
            Vec::new(),
        );
        assert!(
            find_unclipped_text_rects(&output.shapes, "Unlock all", screen, 2.0).is_empty(),
            "empty onboarding Home at {size:?} must not render \"Unlock all\""
        );
        assert!(
            find_unclipped_text_rects(&output.shapes, "Add", screen, 2.0).is_empty(),
            "empty onboarding Home at {size:?} must not render \"Add\""
        );
        assert!(
            find_a11y_rect(&ctx, "Add").is_none(),
            "empty onboarding Home at {size:?} must not render accessible \"Add\" button"
        );
    }
}