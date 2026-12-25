//! Headless snapshot, geometry, and invariant tests for Zone B `screens/inspector.rs` (S2a & S2b).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use egui::epaint::ClippedShape;
use egui::{Context, FontFamily, FontId, Pos2, RawInput, Rect, Shape, Vec2};
use pin_vault_core::meta::{EntryFormat, ReceiverMetadata, VaultEntryInfo};
use pin_vault_gui::kit::tokens::{
    apply_kit_theme, font_family_medium, Palette, ThemePreference, CONTROL_HEIGHT,
    MODAL_MAX_WIDTH, MODAL_MIN_WIDTH,
};
use pin_vault_gui::screens::inspector::{render_entry_inspector, InspectorOutcome};
use pin_vault_gui::state::{
    VaultUiState, VerifiedReceiverDisplay, ViewedSecretState,
    SECRET_AUTO_CLEAR_DURATION,
};
use zeroize::Zeroizing;

struct InspectorSnapshot {
    rendered_texts: Vec<String>,
    primary_cta_rects: Vec<Rect>,
    outcome: InspectorOutcome,
    elapsed_ms: f64,
}

impl InspectorSnapshot {
    fn contains_text(&self, needle: &str) -> bool {
        self.rendered_texts.iter().any(|t| t.contains(needle))
    }

    fn has_exact_text(&self, needle: &str) -> bool {
        self.rendered_texts.iter().any(|t| t == needle)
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
        assert!(!text.contains("DEMO"), "rendered text contains DEMO slop: {text:?}");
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
                    "font `{name}` rendered .notdef tofu (glyph_id == 0) for {ch:?}"
                );
            }
        }
    });
}

fn run_inspector_frame(
    ctx: &Context,
    size: Vec2,
    pref: ThemePreference,
    state: &mut VaultUiState,
    now: Instant,
) -> InspectorSnapshot {
    run_inspector_frame_with_scroll(ctx, size, pref, state, now, 0.0)
}

fn run_inspector_frame_with_scroll(
    ctx: &Context,
    size: Vec2,
    pref: ThemePreference,
    state: &mut VaultUiState,
    now: Instant,
    scroll_delta_y: f32,
) -> InspectorSnapshot {
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    let palette: Palette = apply_kit_theme(ctx, pref);
    let mut focus_armed = false;
    let mut outcome = InspectorOutcome::default();

    for pass in 0..2 {
        let mut events = Vec::new();
        if pass == 1 && scroll_delta_y != 0.0 {
            let center = screen.center();
            events.push(egui::Event::PointerMoved(center));
            events.push(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: Vec2::new(0.0, scroll_delta_y),
                modifiers: egui::Modifiers::NONE,
            });
        }
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE.fill(palette.surface))
                    .show(ctx, |ui| {
                        ui.label("Vault workspace");
                    });
                outcome = render_entry_inspector(ctx, state, &palette, now, &mut focus_armed);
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
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE.fill(palette.surface))
                .show(ctx, |ui| {
                    ui.label("Vault workspace");
                });
            outcome = render_entry_inspector(ctx, state, &palette, now, &mut focus_armed);
        },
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

    InspectorSnapshot {
        rendered_texts,
        primary_cta_rects,
        outcome,
        elapsed_ms,
    }
}

fn empty_state() -> VaultUiState {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target");
    VaultUiState::load(dir).expect("load empty ui state")
}

fn receiver_entry() -> VaultEntryInfo {
    VaultEntryInfo {
        name: "github-ci-pat".to_owned(),
        format: Some("pin-vault4".to_owned()),
        receiver_present: Some(true),
        receiver_command: Some("gh auth login --with-token".to_owned()),
        kind: Some("token".to_owned()),
        description: Some("GitHub Actions runner token".to_owned()),
        tags: vec!["ci".to_owned(), "ops".to_owned()],
        expects: Some("GitHub PAT with repo scope".to_owned()),
        receiver_target: Some("runner-vps".to_owned()),
        receivers: vec![
            ReceiverMetadata {
                target: "runner-vps".to_owned(),
                command: "gh auth login --with-token".to_owned(),
                tags: vec!["ci".to_owned()],
                binding: Default::default(),
                payload_mode: Default::default(),
            },
            ReceiverMetadata {
                target: "local-docker".to_owned(),
                command: "docker login ghcr.io -u ci-bot --password-stdin".to_owned(),
                tags: vec!["local".to_owned()],
                binding: Default::default(),
                payload_mode: Default::default(),
            },
        ],
    }
}

fn secret_only_entry() -> VaultEntryInfo {
    VaultEntryInfo {
        name: "ssh-bastion-key".to_owned(),
        format: Some("pin-vault4".to_owned()),
        receiver_present: Some(false),
        receiver_command: None,
        kind: Some("ssh-key".to_owned()),
        description: Some("Production bastion passphrase".to_owned()),
        tags: vec!["ssh".to_owned()],
        expects: None,
        receiver_target: None,
        receivers: Vec::new(),
    }
}

fn sample_viewed_secret(now: Instant, revealed: bool) -> ViewedSecretState {
    ViewedSecretState {
        entry_name: "github-ci-pat".to_owned(),
        format: EntryFormat::PinVault4,
        secret_utf8: Some(Zeroizing::new("ghp_test_token_1234".to_owned())),
        secret_len: 19,
        secrets: Vec::new(),
        note: Zeroizing::new("Rotate every 90 days.".to_owned()),
        receiver_count: 1,
        receiver_command: Zeroizing::new("gh auth login --with-token".to_owned()),
        verified_receivers: vec![VerifiedReceiverDisplay {
            target: "runner-vps".to_owned(),
            tags: vec!["ci".to_owned()],
            command: Zeroizing::new("gh auth login --with-token".to_owned()),
        }],
        revealed,
        expires_at: now + Duration::from_secs(24),
    }
}

#[test]
fn inspector_populated_with_receivers_across_themes_and_viewports() {
    let now = Instant::now();

    for (theme_name, pref) in [("light", ThemePreference::Light), ("dark", ThemePreference::Dark)] {
        for (vp_name, size) in [
            ("1280x800", Vec2::new(1280.0, 800.0)),
            ("720x540", Vec2::new(720.0, 540.0)),
        ] {
            let ctx = Context::default();
            let mut state = empty_state();
            state.entries = vec![receiver_entry()];
            state.selected_entry = Some("github-ci-pat".to_owned());
            state.inspector_open = true;

            let snap = run_inspector_frame(&ctx, size, pref, &mut state, now);

            assert!(snap.outcome.rendered, "{theme_name}/{vp_name} must render inspector");
            let rect = snap.outcome.rect.expect("modal rect");
            assert!(
                rect.width() >= MODAL_MIN_WIDTH && rect.width() <= MODAL_MAX_WIDTH + 1.0,
                "{theme_name}/{vp_name} modal width {} out of [420, 580]",
                rect.width()
            );
            assert!(
                snap.primary_cta_rects.len() <= 1,
                "{theme_name}/{vp_name} expected <= 1 Primary CTA, got {}",
                snap.primary_cta_rects.len()
            );
            assert_eq!(
                snap.primary_cta_rects.len(),
                1,
                "{theme_name}/{vp_name} expected 1 Primary CTA (Send to apps)"
            );
            assert!(snap.contains_text("github-ci-pat"));
            assert!(snap.contains_text("GitHub Actions runner token"));
            assert!(snap.contains_text("token"));
            assert!(snap.contains_text("ci"));
            assert!(snap.contains_text("ops"));
            assert!(snap.contains_text("Send to apps"));
            assert!(snap.contains_text("Connected apps"));
            assert!(snap.contains_text("runner-vps"));
            assert!(snap.contains_text("Send"));
            assert!(
                !snap.has_exact_text("Details"),
                "{theme_name}/{vp_name} must not render duplicate bottom Details card"
            );

            // Scroll down inside the centered floating sheet to verify lower connected app rows.
            let scrolled =
                run_inspector_frame_with_scroll(&ctx, size, pref, &mut state, now, -420.0);
            assert!(
                scrolled.contains_text("local-docker"),
                "{theme_name}/{vp_name} scrolled missing local-docker; texts={:?}",
                scrolled.rendered_texts
            );
            assert!(
                !scrolled.has_exact_text("Details"),
                "{theme_name}/{vp_name} scrolled must not render duplicate bottom Details card"
            );
            assert_fonts_no_tofu(&ctx, "github-ci-pat Send to apps Connected apps — · •");
            assert!(
                snap.elapsed_ms < 25.0,
                "{theme_name}/{vp_name} frame took {:.2} ms",
                snap.elapsed_ms
            );
        }
    }
}

#[test]
fn inspector_secret_only_renders_view_secret_as_sole_primary_cta() {
    let ctx = Context::default();
    let now = Instant::now();

    for (theme_name, pref) in [("light", ThemePreference::Light), ("dark", ThemePreference::Dark)] {
        for (vp_name, size) in [
            ("1280x800", Vec2::new(1280.0, 800.0)),
            ("720x540", Vec2::new(720.0, 540.0)),
        ] {
            let mut state = empty_state();
            state.entries = vec![secret_only_entry()];
            state.selected_entry = Some("ssh-bastion-key".to_owned());
            state.inspector_open = true;

            let snap = run_inspector_frame(&ctx, size, pref, &mut state, now);

            assert!(snap.outcome.rendered, "{theme_name}/{vp_name} must render inspector");
            assert!(
                snap.primary_cta_rects.len() <= 1,
                "{theme_name}/{vp_name} expected <= 1 Primary CTA, got {}",
                snap.primary_cta_rects.len()
            );
            assert!(snap.contains_text("ssh-bastion-key"));
            assert!(snap.contains_text("Production bastion passphrase"));
            assert!(snap.contains_text("ssh-key"));
            assert!(snap.contains_text("Value"));
            assert!(snap.contains_text("30s auto-clear"));
            assert!(!snap.contains_text("Send to apps"));
            assert!(
                !snap.has_exact_text("Details"),
                "{theme_name}/{vp_name} must not render duplicate bottom Details card"
            );
        }
    }
}

#[test]
fn inspector_viewed_secret_masked_and_revealed_across_themes_and_viewports() {
    let now = Instant::now();

    for (theme_name, pref) in [("light", ThemePreference::Light), ("dark", ThemePreference::Dark)] {
        for (vp_name, size) in [
            ("1280x800", Vec2::new(1280.0, 800.0)),
            ("720x540", Vec2::new(720.0, 540.0)),
        ] {
            let ctx = Context::default();
            // Masked S2b state.
            let mut state_masked = empty_state();
            state_masked.entries = vec![receiver_entry()];
            state_masked.selected_entry = Some("github-ci-pat".to_owned());
            state_masked.inspector_open = true;
            state_masked.viewed_secret = Some(sample_viewed_secret(now, false));

            let masked = run_inspector_frame(&ctx, size, pref, &mut state_masked, now);

            assert!(masked.outcome.rendered);
            assert!(
                masked.primary_cta_rects.len() <= 1,
                "{theme_name}/{vp_name} masked expected <= 1 Primary CTA, got {}",
                masked.primary_cta_rects.len()
            );
            assert!(masked.contains_text("Values"));
            assert!(masked.contains_text("Unlocked"));
            assert!(masked.contains_text("24s"));
            assert!(masked.contains_text("••••••••••••••••••••••••"));
            assert!(
                !masked.contains_text("ghp_test_token_1234"),
                "{theme_name}/{vp_name} masked view must not leak plaintext"
            );
            assert!(
                !masked.has_exact_text("Details"),
                "{theme_name}/{vp_name} masked must not render duplicate Details card"
            );

            // Scroll down inside the floating sheet to verify note block and connected apps.
            let masked_scrolled =
                run_inspector_frame_with_scroll(&ctx, size, pref, &mut state_masked, now, -320.0);
            assert!(
                masked_scrolled.contains_text("Note") || masked.contains_text("Note"),
                "{theme_name}/{vp_name} scrolled missing Note; texts={:?}",
                masked_scrolled.rendered_texts
            );
            assert!(
                masked_scrolled.contains_text("Rotate every 90 days.")
                    || masked.contains_text("Rotate every 90 days.")
            );
            assert!(
                !masked_scrolled.has_exact_text("Details"),
                "{theme_name}/{vp_name} masked scrolled must not render duplicate Details card"
            );

            // Revealed S2b state with active clipboard countdown pill (fresh Context to reset scroll).
            let ctx_rev = Context::default();
            let mut state_revealed = empty_state();
            state_revealed.entries = vec![receiver_entry()];
            state_revealed.selected_entry = Some("github-ci-pat".to_owned());
            state_revealed.inspector_open = true;
            state_revealed.viewed_secret = Some(sample_viewed_secret(now, true));
            state_revealed.clipboard_dirty = true;
            state_revealed.clipboard_clear_at = Some(now + SECRET_AUTO_CLEAR_DURATION - Duration::from_secs(12));

            let revealed = run_inspector_frame(&ctx_rev, size, pref, &mut state_revealed, now);

            assert!(revealed.outcome.rendered);
            assert!(
                revealed.primary_cta_rects.len() <= 1,
                "{theme_name}/{vp_name} revealed expected <= 1 Primary CTA, got {}",
                revealed.primary_cta_rects.len()
            );
            assert!(revealed.contains_text("ghp_test_token_1234"));
            let revealed_scrolled = run_inspector_frame_with_scroll(
                &ctx_rev,
                size,
                pref,
                &mut state_revealed,
                now,
                -180.0,
            );
            assert!(
                revealed.contains_text("Copied · clipboard clears in 18s")
                    || revealed_scrolled.contains_text("Copied · clipboard clears in 18s"),
                "{theme_name}/{vp_name} missing clipboard countdown pill; top={:?}, scrolled={:?}",
                revealed.rendered_texts,
                revealed_scrolled.rendered_texts
            );
            assert!(
                !revealed.has_exact_text("Details") && !revealed_scrolled.has_exact_text("Details"),
                "{theme_name}/{vp_name} revealed must not render duplicate Details card"
            );
        }
    }
}

#[test]
fn inspector_closed_renders_nothing() {
    let ctx = Context::default();
    let now = Instant::now();
    let mut state = empty_state();
    state.entries = vec![receiver_entry()];
    state.selected_entry = Some("github-ci-pat".to_owned());
    state.inspector_open = false;
    state.viewed_secret = None;

    let snap = run_inspector_frame(&ctx, Vec2::new(1280.0, 800.0), ThemePreference::Light, &mut state, now);
    assert!(!snap.outcome.rendered);
    assert!(!snap.contains_text("github-ci-pat"));
}

#[test]
fn secret_only_inspector_promotes_verify_and_unlock_to_action_row() {
    use pin_vault_gui::kit::primitives::recorded_a11y_controls;
    let ctx = Context::default();
    let now = Instant::now();
    let size = Vec2::new(1024.0, 720.0);
    let mut state = empty_state();
    state.entries = vec![secret_only_entry()];
    state.selected_entry = Some("ssh-bastion-key".to_owned());
    state.inspector_open = true;
    state.viewed_secret = None;

    let snap = run_inspector_frame(&ctx, size, ThemePreference::Light, &mut state, now);
    assert!(snap.outcome.rendered);
    assert!(snap.contains_text("Value"), "secret-only inspector must render Value section");
    assert!(snap.primary_cta_rects.len() <= 1);

    let controls = recorded_a11y_controls(&ctx);
    let (_, reveal_rect) = controls
        .iter()
        .find(|(label, _)| label == "Reveal value")
        .expect("secret-only inspector must expose accessible Reveal value control");
    let pos = reveal_rect.center();

    let mut focus_armed = false;
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    let palette = apply_kit_theme(&ctx, ThemePreference::Light);
    let _ = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            events: vec![
                eframe::egui::Event::PointerMoved(pos),
                eframe::egui::Event::PointerButton {
                    pos,
                    button: eframe::egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: eframe::egui::Modifiers::NONE,
                },
                eframe::egui::Event::PointerButton {
                    pos,
                    button: eframe::egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: eframe::egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        },
        |ctx| {
            let _ = render_entry_inspector(ctx, &mut state, &palette, now, &mut focus_armed);
        },
    );

    assert!(
        matches!(state.active_dialog, pin_vault_gui::state::ActiveDialog::ViewSecretPrompt { .. }),
        "clicking Reveal value on locked secret-only entry must open ViewSecretPrompt"
    );
    assert!(focus_armed);
}

#[test]
fn login_inspector_stacks_service_and_login_copy_fields_full_width() {
    use std::collections::BTreeMap;

    use egui::CornerRadius;
    use pin_vault_core::meta::{EntryMetadata, ATTR_LOGIN, ATTR_SERVICE};
    use pin_vault_gui::kit::tokens::{RADIUS_MD, RADIUS_XL, SPACE_LG};
    use pin_vault_gui::screens::inspector::render_inline_entry_inspector;

    const SERVICE: &str = "github.enterprise.example.com";
    const LOGIN: &str = "alexandra.verylong.enterprise.email@example.com";

    let ctx = Context::default();
    let now = Instant::now();
    let size = Vec2::new(1280.0, 800.0);
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    let palette = apply_kit_theme(&ctx, ThemePreference::Light);

    let mut state = empty_state();
    state.entries = vec![VaultEntryInfo {
        name: "github-enterprise-login".to_owned(),
        format: Some("pin-vault4".to_owned()),
        receiver_present: Some(false),
        receiver_command: None,
        kind: Some("login".to_owned()),
        description: None,
        tags: vec![],
        expects: None,
        receiver_target: None,
        receivers: vec![],
    }];
    let mut attributes = BTreeMap::new();
    attributes.insert(ATTR_SERVICE.to_owned(), SERVICE.to_owned());
    attributes.insert(ATTR_LOGIN.to_owned(), LOGIN.to_owned());
    state.entry_meta.insert(
        "github-enterprise-login".to_owned(),
        EntryMetadata {
            schema: 3,
            format: Some("pin-vault4".to_owned()),
            receiver_present: Some(false),
            receiver_command: None,
            kind: Some("login".to_owned()),
            description: None,
            tags: vec![],
            expects: None,
            receiver_target: None,
            secrets: vec![],
            attributes,
            receivers: vec![],
        },
    );
    state.selected_entry = Some("github-enterprise-login".to_owned());
    state.inspector_open = true;

    let mut focus_armed = false;
    let mut out = egui::FullOutput::default();
    for _ in 0..3 {
        out = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE.fill(palette.surface))
                    .show(ctx, |ui| {
                        let _ = render_inline_entry_inspector(
                            ctx,
                            ui,
                            &mut state,
                            &palette,
                            now,
                            &mut focus_armed,
                        );
                    });
            },
        );
    }

    assert_no_clipped_shapes(&out.shapes, screen, 2.0);

    let mut card_rect = None;
    let mut field_rects = Vec::new();
    let mut texts: Vec<(Rect, String)> = Vec::new();
    walk_shapes(&out.shapes, &mut |_clip, shape| match shape {
        Shape::Rect(r) if r.blur_width == 0.0 => {
            if r.fill == palette.focus_card_fill()
                && r.corner_radius == CornerRadius::same(RADIUS_XL)
                && r.rect.width() > 260.0
            {
                card_rect = Some(r.rect);
            } else if r.fill == palette.field_fill()
                && r.corner_radius == CornerRadius::same(RADIUS_MD)
            {
                field_rects.push(r.rect);
            }
        }
        Shape::Text(t) => {
            texts.push((t.visual_bounding_rect(), t.galley.text().trim().to_owned()));
        }
        _ => {}
    });

    let card = card_rect.expect("detail focus card rect must be rendered");
    let service_text_pos = texts
        .iter()
        .find(|(_, s)| s == SERVICE)
        .map(|(r, _)| r.center())
        .expect("Service value must be rendered");
    let login_text_pos = texts
        .iter()
        .find(|(_, s)| s == LOGIN)
        .map(|(r, _)| r.center())
        .expect("Login value must be rendered");

    let service_rect = field_rects
        .iter()
        .copied()
        .find(|r| r.contains(service_text_pos))
        .expect("Service copy field rect must contain Service text");
    let login_rect = field_rects
        .iter()
        .copied()
        .find(|r| r.contains(login_text_pos))
        .expect("Login copy field rect must contain Login text");

    assert!(
        service_rect.max.x <= card.max.x + 2.0 && login_rect.max.x <= card.max.x + 2.0,
        "copy fields overflow detail card horizontally: card={card:?}, service={service_rect:?}, login={login_rect:?}"
    );
    assert!(
        login_rect.min.y >= service_rect.max.y - 2.0,
        "Service and Login copy fields must stack vertically, not side-by-side: service={service_rect:?}, login={login_rect:?}"
    );
    assert!(
        (service_rect.min.x - login_rect.min.x).abs() <= 2.0
            && (service_rect.max.x - login_rect.max.x).abs() <= 2.0,
        "Service and Login copy fields must share full-width left/right edges: service={service_rect:?}, login={login_rect:?}"
    );
    let expected_inner_w = card.width() - SPACE_LG * 2.0;
    assert!(
        (service_rect.width() - expected_inner_w).abs() <= 4.0
            && (login_rect.width() - expected_inner_w).abs() <= 4.0,
        "Service and Login copy fields must span full card inner width ({expected_inner_w:.1}): service_w={:.1}, login_w={:.1}",
        service_rect.width(),
        login_rect.width()
    );
}


#[test]
fn login_inspector_keeps_24_char_non_ascii_login_side_by_side() {
    use std::collections::BTreeMap;

    use egui::CornerRadius;
    use pin_vault_core::meta::{EntryMetadata, ATTR_LOGIN, ATTR_SERVICE};
    use pin_vault_gui::kit::tokens::{RADIUS_MD, RADIUS_XL};
    use pin_vault_gui::screens::inspector::render_inline_entry_inspector;

    const SERVICE: &str = "github.com";
    const LOGIN: &str = "caf\u{00e9}-r\u{00e9}sum\u{00e9}s@example.com";
    assert_eq!(LOGIN.chars().count(), 24);
    assert!(LOGIN.len() > 24);

    let ctx = Context::default();
    let now = Instant::now();
    let size = Vec2::new(1280.0, 800.0);
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    let palette = apply_kit_theme(&ctx, ThemePreference::Light);

    let mut state = empty_state();
    state.entries = vec![VaultEntryInfo {
        name: "cafe-login".to_owned(),
        format: Some("pin-vault4".to_owned()),
        receiver_present: Some(false),
        receiver_command: None,
        kind: Some("login".to_owned()),
        description: None,
        tags: vec![],
        expects: None,
        receiver_target: None,
        receivers: vec![],
    }];
    let mut attributes = BTreeMap::new();
    attributes.insert(ATTR_SERVICE.to_owned(), SERVICE.to_owned());
    attributes.insert(ATTR_LOGIN.to_owned(), LOGIN.to_owned());
    state.entry_meta.insert(
        "cafe-login".to_owned(),
        EntryMetadata {
            schema: 3,
            format: Some("pin-vault4".to_owned()),
            receiver_present: Some(false),
            receiver_command: None,
            kind: Some("login".to_owned()),
            description: None,
            tags: vec![],
            expects: None,
            receiver_target: None,
            secrets: vec![],
            attributes,
            receivers: vec![],
        },
    );
    state.selected_entry = Some("cafe-login".to_owned());
    state.inspector_open = true;

    let mut focus_armed = false;
    let mut out = egui::FullOutput::default();
    for _ in 0..3 {
        out = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE.fill(palette.surface))
                    .show(ctx, |ui| {
                        let _ = render_inline_entry_inspector(
                            ctx,
                            ui,
                            &mut state,
                            &palette,
                            now,
                            &mut focus_armed,
                        );
                    });
            },
        );
    }

    assert_no_clipped_shapes(&out.shapes, screen, 2.0);

    let mut card_rect = None;
    let mut field_rects = Vec::new();
    let mut texts: Vec<(Rect, String)> = Vec::new();
    walk_shapes(&out.shapes, &mut |_clip, shape| match shape {
        Shape::Rect(r) if r.blur_width == 0.0 => {
            if r.fill == palette.focus_card_fill()
                && r.corner_radius == CornerRadius::same(RADIUS_XL)
                && r.rect.width() > 260.0
            {
                card_rect = Some(r.rect);
            } else if r.fill == palette.field_fill()
                && r.corner_radius == CornerRadius::same(RADIUS_MD)
            {
                field_rects.push(r.rect);
            }
        }
        Shape::Text(t) => {
            texts.push((t.visual_bounding_rect(), t.galley.text().trim().to_owned()));
        }
        _ => {}
    });

    let card = card_rect.expect("detail focus card rect must be rendered");
    let service_text_pos = texts
        .iter()
        .find(|(_, s)| s == SERVICE)
        .map(|(r, _)| r.center())
        .expect("Service value must be rendered");
    let login_text_pos = texts
        .iter()
        .find(|(_, s)| s == LOGIN)
        .map(|(r, _)| r.center())
        .expect("Login value must be rendered");

    let service_rect = field_rects
        .iter()
        .copied()
        .find(|r| r.contains(service_text_pos))
        .expect("Service copy field rect must contain Service text");
    let login_rect = field_rects
        .iter()
        .copied()
        .find(|r| r.contains(login_text_pos))
        .expect("Login copy field rect must contain Login text");

    assert!(
        service_rect.max.x <= card.max.x + 2.0 && login_rect.max.x <= card.max.x + 2.0,
        "copy fields overflow detail card horizontally: card={card:?}, service={service_rect:?}, login={login_rect:?}"
    );
    assert!(
        (service_rect.min.y - login_rect.min.y).abs() <= 2.0,
        "24-char non-ASCII Service and Login copy fields must share top Y row: service={service_rect:?}, login={login_rect:?}"
    );
    assert!(
        login_rect.min.x > service_rect.max.x,
        "24-char non-ASCII Login copy field must appear to the right of Service: service={service_rect:?}, login={login_rect:?}"
    );
}

#[test]
fn connected_apps_grid_aligns_pairs_and_avoids_send_overlap() {
    use egui::CornerRadius;
    use pin_vault_gui::kit::tokens::RADIUS_MD;
    use pin_vault_gui::screens::inspector::render_inline_entry_inspector;

    let targets = [
        "app-alpha",
        "app-beta",
        "app-gamma-signing",
        "app-delta-personal-signing",
    ];

    let ctx = Context::default();
    let now = Instant::now();
    let size = Vec2::new(1280.0, 800.0);
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    let palette = apply_kit_theme(&ctx, ThemePreference::Light);

    let mut state = empty_state();
    state.entries = vec![VaultEntryInfo {
        name: "signing-pat".to_owned(),
        format: Some("pin-vault4".to_owned()),
        receiver_present: Some(true),
        receiver_command: Some("app-cli auth login --stdin".to_owned()),
        kind: Some("token".to_owned()),
        description: Some("Multi-app signing token".to_owned()),
        tags: vec!["ci".to_owned()],
        expects: None,
        receiver_target: Some(targets[0].to_owned()),
        receivers: targets
            .iter()
            .map(|t| ReceiverMetadata {
                target: (*t).to_owned(),
                command: "app-cli auth login --stdin".to_owned(),
                tags: vec![],
                binding: Default::default(),
                payload_mode: Default::default(),
            })
            .collect(),
    }];
    state.selected_entry = Some("signing-pat".to_owned());
    state.inspector_open = true;

    let mut focus_armed = false;
    let mut out = egui::FullOutput::default();
    for _ in 0..3 {
        out = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE.fill(palette.surface))
                    .show(ctx, |ui| {
                        let _ = render_inline_entry_inspector(
                            ctx,
                            ui,
                            &mut state,
                            &palette,
                            now,
                            &mut focus_armed,
                        );
                    });
            },
        );
    }

    assert_no_clipped_shapes(&out.shapes, screen, 2.0);

    let mut tile_rects = Vec::new();
    let mut send_btn_rects = Vec::new();
    let mut texts: Vec<(Rect, String)> = Vec::new();
    walk_shapes(&out.shapes, &mut |_clip, shape| match shape {
        Shape::Rect(r) if r.blur_width == 0.0 => {
            if r.fill == palette.field_fill()
                && r.corner_radius == CornerRadius::same(RADIUS_MD)
                && r.rect.width() >= 150.0
            {
                tile_rects.push(r.rect);
            } else if r.fill == palette.secondary_container && r.rect.width() >= 36.0 {
                send_btn_rects.push(r.rect);
            }
        }
        Shape::Text(t) => {
            let s = t.galley.text().trim();
            if !s.is_empty() {
                texts.push((t.visual_bounding_rect(), s.to_owned()));
            }
        }
        _ => {}
    });

    // Keep only rects that contain a "Send" label (the 4 connected app tiles).
    let mut app_tiles: Vec<Rect> = tile_rects
        .into_iter()
        .filter(|tile| {
            texts
                .iter()
                .any(|(tr, s)| s == "Send" && tile.contains(tr.center()))
        })
        .collect();
    assert_eq!(
        app_tiles.len(),
        4,
        "expected 4 connected app tiles with Send buttons, found {}",
        app_tiles.len()
    );

    // Sort by row (min.y) then column (min.x).
    app_tiles.sort_by(|a, b| {
        if (a.min.y - b.min.y).abs() > 4.0 {
            a.min.y.total_cmp(&b.min.y)
        } else {
            a.min.x.total_cmp(&b.min.x)
        }
    });

    for (row_idx, pair) in app_tiles.chunks_exact(2).enumerate() {
        let left = pair[0];
        let right = pair[1];
        assert!(
            (left.min.y - right.min.y).abs() <= 1.0,
            "row {row_idx} app tiles must share identical top min.y: left={left:?}, right={right:?}"
        );
        assert!(
            (left.height() - right.height()).abs() <= 1.0,
            "row {row_idx} app tiles must share identical height: left={left:?}, right={right:?}"
        );
        assert!(
            right.min.x > left.max.x,
            "row {row_idx} right tile must sit to the right of left tile: left={left:?}, right={right:?}"
        );
    }

    for (idx, tile) in app_tiles.iter().enumerate() {
        let send_text = texts
            .iter()
            .find(|(tr, s)| s == "Send" && tile.contains(tr.center()))
            .map(|(tr, _)| *tr)
            .unwrap_or_else(|| panic!("tile {idx} missing Send text"));
        let send_btn = send_btn_rects
            .iter()
            .copied()
            .find(|br| br.contains(send_text.center()))
            .unwrap_or(send_text);

        let label_texts: Vec<(Rect, &str)> = texts
            .iter()
            .filter(|(tr, s)| s != "Send" && tile.contains(tr.center()))
            .map(|(tr, s)| (*tr, s.as_str()))
            .collect();
        assert!(
            !label_texts.is_empty(),
            "tile {idx} missing rendered app label"
        );
        for (label_rect, label_str) in label_texts {
            assert!(
                label_rect.max.x <= send_btn.min.x + 0.5,
                "tile {idx} label {label_str:?} ({label_rect:?}) overlaps Send button ({send_btn:?})"
            );
        }
    }
}

#[test]
fn narrow_420_inspector_header_stacks_actions_without_overlap() {
    let ctx = Context::default();
    let now = Instant::now();
    let size = Vec2::new(420.0, 640.0);
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    let palette = apply_kit_theme(&ctx, ThemePreference::Light);

    let mut state = empty_state();
    let mut entry = receiver_entry();
    entry.name = "production-release-signing-token".to_owned();
    state.entries = vec![entry];
    state.selected_entry = Some("production-release-signing-token".to_owned());
    state.inspector_open = true;
    let mut viewed = sample_viewed_secret(now, false);
    viewed.entry_name = "production-release-signing-token".to_owned();
    state.viewed_secret = Some(viewed);

    let mut focus_armed = false;
    let mut out = egui::FullOutput::default();
    for _ in 0..3 {
        out = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let _ = render_entry_inspector(ctx, &mut state, &palette, now, &mut focus_armed);
            },
        );
    }

    assert_no_clipped_shapes(&out.shapes, screen, 2.0);

    let mut title_rects = Vec::new();
    let mut unlock_rect = None;
    walk_shapes(&out.shapes, &mut |_clip, shape| {
        if let Shape::Text(t) = shape {
            let s = t.galley.text().trim();
            if s.contains("production-release-signing-token") {
                title_rects.push(t.visual_bounding_rect());
            } else if s == "Unlock" {
                unlock_rect = Some(t.visual_bounding_rect());
            }
        }
    });

    let unlock = unlock_rect.expect("Unlock button text must be rendered at 420x640");
    assert!(!title_rects.is_empty(), "entry title must be rendered at 420x640");
    // The body focus header title (below the modal sheet title bar) must not intersect Unlock.
    let body_title = title_rects
        .into_iter()
        .max_by(|a, b| a.min.y.total_cmp(&b.min.y))
        .unwrap();
    assert!(
        !body_title.intersects(unlock),
        "narrow 420x640 focus header title ({body_title:?}) must not overlap Unlock ({unlock:?})"
    );
}

#[test]
fn connected_apps_mixed_ready_and_send_tiles_share_equal_height() {
    use egui::CornerRadius;
    use pin_vault_gui::kit::tokens::RADIUS_MD;
    use pin_vault_gui::screens::inspector::render_inline_entry_inspector;

    let ctx = Context::default();
    let now = Instant::now();
    let size = Vec2::new(1280.0, 800.0);
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    let palette = apply_kit_theme(&ctx, ThemePreference::Light);

    let mut state = empty_state();
    state.entries = vec![VaultEntryInfo {
        name: "mixed-receivers".to_owned(),
        format: Some("pin-vault4".to_owned()),
        receiver_present: Some(true),
        receiver_command: Some("app-cli auth".to_owned()),
        kind: Some("token".to_owned()),
        description: None,
        tags: vec![],
        expects: None,
        receiver_target: None,
        receivers: vec![
            ReceiverMetadata {
                target: String::new(),
                command: "app-cli auth".to_owned(),
                tags: vec![],
                binding: Default::default(),
                payload_mode: Default::default(),
            },
            ReceiverMetadata {
                target: "app-beta".to_owned(),
                command: "beta-cli auth".to_owned(),
                tags: vec![],
                binding: Default::default(),
                payload_mode: Default::default(),
            },
        ],
    }];
    state.selected_entry = Some("mixed-receivers".to_owned());
    state.inspector_open = true;

    let mut focus_armed = false;
    let mut out = egui::FullOutput::default();
    for _ in 0..3 {
        out = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE.fill(palette.surface))
                    .show(ctx, |ui| {
                        let _ = render_inline_entry_inspector(
                            ctx,
                            ui,
                            &mut state,
                            &palette,
                            now,
                            &mut focus_armed,
                        );
                    });
            },
        );
    }

    let mut tiles = Vec::new();
    let mut texts: Vec<(Rect, String)> = Vec::new();
    walk_shapes(&out.shapes, &mut |_clip, shape| match shape {
        Shape::Rect(r) if r.blur_width == 0.0 => {
            if r.fill == palette.field_fill()
                && r.corner_radius == CornerRadius::same(RADIUS_MD)
                && r.rect.width() >= 150.0
            {
                tiles.push(r.rect);
            }
        }
        Shape::Text(t) => {
            texts.push((t.visual_bounding_rect(), t.galley.text().trim().to_owned()));
        }
        _ => {}
    });

    let mut app_tiles: Vec<Rect> = tiles
        .into_iter()
        .filter(|tile| {
            texts
                .iter()
                .any(|(tr, s)| (s == "Ready" || s == "Send") && tile.contains(tr.center()))
        })
        .collect();
    assert_eq!(app_tiles.len(), 2, "expected 2 mixed app tiles (Ready + Send)");
    app_tiles.sort_by(|a, b| a.min.x.total_cmp(&b.min.x));
    assert!(
        (app_tiles[0].min.y - app_tiles[1].min.y).abs() <= 1.0,
        "mixed Ready/Send tiles must share top min.y: {:?}",
        app_tiles
    );
    assert!(
        (app_tiles[0].height() - app_tiles[1].height()).abs() <= 1.0,
        "mixed Ready/Send tiles must share equal height: {:?}",
        app_tiles
    );
}

#[test]
fn inspector_commands_disclosure_reveals_readonly_receiver_commands() {
    use pin_vault_gui::screens::inspector::render_inline_entry_inspector;

    let ctx = Context::default();
    let now = Instant::now();
    let size = Vec2::new(1280.0, 800.0);
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    let palette = apply_kit_theme(&ctx, ThemePreference::Light);

    let mut state = empty_state();
    state.entries = vec![receiver_entry()];
    state.selected_entry = Some("github-ci-pat".to_owned());
    state.inspector_open = true;

    let mut focus_armed = false;
    let mut out = egui::FullOutput::default();
    for _ in 0..2 {
        out = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE.fill(palette.surface))
                    .show(ctx, |ui| {
                        let _ = render_inline_entry_inspector(
                            ctx,
                            ui,
                            &mut state,
                            &palette,
                            now,
                            &mut focus_armed,
                        );
                    });
            },
        );
    }

    let mut cmd_header = None;
    walk_shapes(&out.shapes, &mut |_clip, shape| {
        if let Shape::Text(t) = shape {
            if t.galley.text().trim() == "Commands" {
                cmd_header = Some(t.visual_bounding_rect().center());
            }
        }
    });
    let target = cmd_header.expect("Commands disclosure header must be rendered");

    let _ = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            events: vec![
                egui::Event::PointerMoved(target),
                egui::Event::PointerButton {
                    pos: target,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: target,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE.fill(palette.surface))
                .show(ctx, |ui| {
                    let _ = render_inline_entry_inspector(
                        ctx,
                        ui,
                        &mut state,
                        &palette,
                        now,
                        &mut focus_armed,
                    );
                });
        },
    );

    let expanded = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE.fill(palette.surface))
                .show(ctx, |ui| {
                    let _ = render_inline_entry_inspector(
                        ctx,
                        ui,
                        &mut state,
                        &palette,
                        now,
                        &mut focus_armed,
                    );
                });
        },
    );

    let mut found_cmd = false;
    walk_shapes(&expanded.shapes, &mut |_clip, shape| {
        if let Shape::Text(t) = shape {
            if t.galley.text().contains("gh auth login --with-token") {
                found_cmd = true;
            }
        }
    });
    assert!(
        found_cmd,
        "expanding Commands disclosure must reveal read-only receiver command string"
    );
}
