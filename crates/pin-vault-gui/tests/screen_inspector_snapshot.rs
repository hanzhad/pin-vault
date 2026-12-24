//! Headless snapshot, geometry, and invariant tests for Zone B `screens/inspector.rs` (S2a & S2b).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use egui::epaint::ClippedShape;
use egui::{Context, Event, FontFamily, FontId, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape, Vec2};
use pin_vault_core::meta::{EntryFormat, ReceiverMetadata, VaultEntryInfo};
use pin_vault_gui::kit::tokens::{
    apply_kit_theme, font_family_medium, Palette, ThemePreference, CONTROL_HEIGHT,
    MODAL_MAX_WIDTH, MODAL_MIN_WIDTH,
};
use pin_vault_gui::screens::inspector::{render_entry_inspector, InspectorOutcome};
use pin_vault_gui::state::{
    ActiveDialog, UnlockScope, VaultUiState, VerifiedReceiverDisplay, ViewedSecretState,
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
                "{theme_name}/{vp_name} expected 1 Primary CTA (Unlock & deliver)"
            );
            assert!(snap.contains_text("github-ci-pat"));
            assert!(snap.contains_text("GitHub Actions runner token"));
            assert!(snap.contains_text("token"));
            assert!(snap.contains_text("ci"));
            assert!(snap.contains_text("ops"));
            assert!(snap.contains_text("Unlock & deliver"));
            assert!(snap.contains_text("View secret"));
            assert!(snap.contains_text("Receivers"));
            assert!(snap.contains_text("2 targets"));
            assert!(snap.contains_text("runner-vps"));
            assert!(snap.contains_text("Deliver"));
            assert!(snap.contains_text("gh auth login --with-token"));
            assert!(
                !snap.has_exact_text("Details"),
                "{theme_name}/{vp_name} must not render duplicate bottom Details card"
            );

            // Scroll down inside the centered ModalSheet to verify lower receiver cards and captions.
            let scrolled =
                run_inspector_frame_with_scroll(&ctx, size, pref, &mut state, now, -420.0);
            assert!(
                scrolled.contains_text("local-docker"),
                "{theme_name}/{vp_name} scrolled missing local-docker; texts={:?}",
                scrolled.rendered_texts
            );
            assert!(scrolled.contains_text("Verified from encrypted file on unlock"));
            assert!(scrolled.contains_text("Expects: GitHub PAT with repo scope"));
            assert!(
                !scrolled.has_exact_text("Details"),
                "{theme_name}/{vp_name} scrolled must not render duplicate bottom Details card"
            );
            assert_fonts_no_tofu(&ctx, "github-ci-pat Unlock & deliver Verified — · •");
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
            assert_eq!(
                snap.primary_cta_rects.len(),
                1,
                "{theme_name}/{vp_name} expected 1 Primary CTA (View secret), got {}",
                snap.primary_cta_rects.len()
            );
            assert!(snap.contains_text("ssh-bastion-key"));
            assert!(snap.contains_text("Production bastion passphrase"));
            assert!(snap.contains_text("ssh-key"));
            assert!(snap.contains_text("View secret"));
            assert!(!snap.contains_text("Unlock & deliver"));
            assert!(snap.contains_text("Secret only — no delivery command configured."));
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
            assert!(masked.contains_text("Decrypted secret"));
            assert!(masked.contains_text("Clear now"));
            assert!(masked.contains_text("Auto-clears in 24s"));
            assert!(masked.contains_text("•••••••••••• (19 bytes)"));
            assert!(
                !masked.contains_text("ghp_test_token_1234"),
                "{theme_name}/{vp_name} masked view must not leak plaintext"
            );
            assert!(
                !masked.has_exact_text("Details"),
                "{theme_name}/{vp_name} masked must not render duplicate Details card"
            );

            // Scroll down inside the ModalSheet to verify encrypted note and AEAD-verified receivers.
            let masked_scrolled =
                run_inspector_frame_with_scroll(&ctx, size, pref, &mut state_masked, now, -320.0);
            assert!(
                masked_scrolled.contains_text("Encrypted note"),
                "{theme_name}/{vp_name} scrolled missing Encrypted note; texts={:?}",
                masked_scrolled.rendered_texts
            );
            assert!(masked_scrolled.contains_text("Rotate every 90 days."));
            assert!(masked_scrolled.contains_text("Verified receivers"));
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
    assert!(
        snap.contains_text("View secret"),
        "secret-only inspector must render View secret CTA"
    );
    assert!(
        snap.contains_text("Verify & unlock"),
        "secret-only inspector must render Verify & unlock directly in the action row without opening More actions"
    );
    assert_eq!(
        snap.primary_cta_rects.len(),
        1,
        "View secret must remain the sole Primary CTA in secret-only inspector"
    );

    // Find the rendered center of the "Verify & unlock" button label and click it directly.
    let mut dialog_focus_armed = false;
    let out = ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            ..Default::default()
        },
        |ctx| {
            let p = apply_kit_theme(ctx, ThemePreference::Light);
            let _ = render_entry_inspector(ctx, &mut state, &p, now, &mut dialog_focus_armed);
        },
    );
    let mut verify_center: Option<Pos2> = None;
    walk_shapes(&out.shapes, &mut |_clip, shape| {
        if let Shape::Text(ts) = shape {
            if ts.galley.text().contains("Verify & unlock") {
                verify_center = Some(ts.visual_bounding_rect().center());
            }
        }
    });
    let click_pos = verify_center.expect("Verify & unlock button rect must be rendered");

    for pressed in [true, false] {
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            ..Default::default()
        };
        input.events.push(Event::PointerMoved(click_pos));
        input.events.push(Event::PointerButton {
            pos: click_pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        let _ = ctx.run(input, |ctx| {
            let p = apply_kit_theme(ctx, ThemePreference::Light);
            let _ = render_entry_inspector(ctx, &mut state, &p, now, &mut dialog_focus_armed);
        });
    }

    assert!(
        matches!(
            state.active_dialog,
            ActiveDialog::Unlock {
                scope: UnlockScope::Selected(ref name),
                ..
            } if name == "ssh-bastion-key"
        ),
        "clicking Verify & unlock must open ActiveDialog::Unlock for the selected entry"
    );
}
