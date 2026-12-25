//! Headless snapshot, geometry, and accessibility tests for Wave 2 Unlock and View Secret modals.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use egui::epaint::ClippedShape;
use egui::{Context, Event, Key, Modifiers, Pos2, RawInput, Rect, Shape, Vec2};
use pin_vault_core::delivery::{DeliveryOutputChunk, OutputStream};
use pin_vault_core::meta::{ReceiverMetadata, VaultEntryInfo};
use pin_vault_core::{CoreError, OuterLayer, SecretBytes};
use pin_vault_gui::kit::tokens::{apply_kit_theme, Palette, ThemePreference, CONTROL_HEIGHT};
use pin_vault_gui::screens::modals_unlock::{
    render_unlock_modal, render_unlock_or_view_modal, render_view_secret_modal,
};
use pin_vault_gui::state::{
    ActiveDialog, LogonDeliveryStatus, SecretDeliverer, UnlockScope, VaultUiState,
};
use pin_vault_gui::worker::{UnlockBatchResult, UnlockEntryOutcome, UnlockEntryStatus};
use zeroize::Zeroizing;

struct StubOuterLayer;

impl OuterLayer for StubOuterLayer {
    fn layer_name(&self) -> &'static str {
        "stub"
    }

    fn wrap(&self, data: &[u8]) -> Result<Vec<u8>, CoreError> {
        Ok(data.to_vec())
    }

    fn unwrap(&self, data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
        Ok(Zeroizing::new(data.to_vec()))
    }
}

struct StubDeliverer;

impl SecretDeliverer for StubDeliverer {
    fn deliver(
        &self,
        _entry_name: &str,
        _argv: &[String],
        _secret: &SecretBytes,
    ) -> Result<(), CoreError> {
        Ok(())
    }
}

struct ModalSnapshot {
    rendered_texts: Vec<String>,
    primary_cta_rects: Vec<Rect>,
    has_vector_close_icon: bool,
    elapsed_ms: f64,
}

impl ModalSnapshot {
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
            "rendered text contains placeholder slop: {text:?}"
        );
        assert!(
            !text.contains("Encrypted on disk"),
            "rendered text contains placeholder slop: {text:?}"
        );
    }
}

fn has_crossing_close_segments(segments: &[[Pos2; 2]]) -> bool {
    for (idx, a) in segments.iter().enumerate() {
        let da = a[1] - a[0];
        if da.x.abs() < 4.0 || da.y.abs() < 4.0 {
            continue;
        }
        let center_a = Pos2::new((a[0].x + a[1].x) * 0.5, (a[0].y + a[1].y) * 0.5);
        for b in &segments[idx + 1..] {
            let db = b[1] - b[0];
            if db.x.abs() < 4.0 || db.y.abs() < 4.0 {
                continue;
            }
            let center_b = Pos2::new((b[0].x + b[1].x) * 0.5, (b[0].y + b[1].y) * 0.5);
            let opposite_slope = (da.x * da.y) * (db.x * db.y) < 0.0;
            if opposite_slope && center_a.distance(center_b) < 2.0 {
                return true;
            }
        }
    }
    false
}

fn run_modal_frame(
    ctx: &Context,
    size: Vec2,
    pref: ThemePreference,
    events: Vec<Event>,
    mut draw: impl FnMut(&Context, &Palette),
) -> ModalSnapshot {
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
    let output = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        },
        |ctx| draw(ctx, &palette),
    );
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;

    assert_no_clipped_shapes(&output.shapes, screen, 2.0);

    let mut rendered_texts = Vec::new();
    let mut primary_cta_rects = Vec::new();
    let mut line_segments = Vec::new();
    walk_shapes(&output.shapes, &mut |_clip, shape| match shape {
        Shape::Text(text_shape) => {
            let s = text_shape.galley.text().trim();
            if !s.is_empty() {
                rendered_texts.push(s.to_owned());
            }
        }
        Shape::LineSegment { points, .. } => {
            line_segments.push(*points);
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

    ModalSnapshot {
        rendered_texts,
        primary_cta_rects,
        has_vector_close_icon: has_crossing_close_segments(&line_segments),
        elapsed_ms,
    }
}

fn fixture_entries() -> Vec<VaultEntryInfo> {
    vec![
        VaultEntryInfo {
            name: "github-ci-pat".to_owned(),
            format: Some("pin-vault4".to_owned()),
            kind: Some("token".to_owned()),
            description: Some("CI automation token".to_owned()),
            tags: vec!["prod".to_owned(), "ci".to_owned()],
            expects: None,
            receiver_present: Some(true),
            receiver_command: Some("gh auth login --with-token".to_owned()),
            receiver_target: Some("gh-cli".to_owned()),
            receivers: vec![
                ReceiverMetadata {
                    target: "gh-cli".to_owned(),
                    command: "gh auth login --with-token".to_owned(),
                    tags: vec!["ci".to_owned()],
                    binding: Default::default(),
                    payload_mode: Default::default(),
                },
                ReceiverMetadata {
                    target: "docker".to_owned(),
                    command: "docker login --password-stdin".to_owned(),
                    tags: vec!["prod".to_owned()],
                    binding: Default::default(),
                    payload_mode: Default::default(),
                },
            ],
        },
        VaultEntryInfo {
            name: "registry-publish-token".to_owned(),
            format: Some("pin-vault4".to_owned()),
            kind: Some("api-key".to_owned()),
            description: Some("Package registry key".to_owned()),
            tags: vec!["prod".to_owned(), "release".to_owned()],
            expects: None,
            receiver_present: Some(true),
            receiver_command: Some("cargo login".to_owned()),
            receiver_target: Some("cargo-reg".to_owned()),
            receivers: vec![ReceiverMetadata {
                target: "cargo-reg".to_owned(),
                command: "cargo login".to_owned(),
                tags: vec!["release".to_owned()],
                binding: Default::default(),
                payload_mode: Default::default(),
            }],
        },
    ]
}

fn fixture_state() -> VaultUiState {
    let vault_dir: PathBuf = std::env::temp_dir().join("pin-vault-gui-unlock-modal-fixtures");
    let mut state = VaultUiState::load(vault_dir).expect("load fixture vault state");
    state.entries = fixture_entries();
    state.selected_entry = Some("github-ci-pat".to_owned());
    state
}

struct ScopeCase {
    name: &'static str,
    scope: UnlockScope,
    title: &'static str,
    subtitle: &'static str,
    cta: &'static str,
    extra_copy: Option<&'static str>,
}

#[test]
fn unlock_modal_input_across_all_scopes_and_themes() {
    let scopes = [
        ScopeCase {
            name: "all",
            scope: UnlockScope::All,
            title: "Unlock & send to apps",
            subtitle: "Pipe unlocked values directly to connected apps without using the clipboard.",
            cta: "Unlock & send",
            extra_copy: Some("All with apps"),
        },
        ScopeCase {
            name: "by-tag",
            scope: UnlockScope::ByTag,
            title: "Unlock & send to apps",
            subtitle: "Send unlocked values for entries that match a tag.",
            cta: "Unlock & send",
            extra_copy: Some("Matches: 2 entries"),
        },
        ScopeCase {
            name: "by-target",
            scope: UnlockScope::ByTarget,
            title: "Unlock & send to apps",
            subtitle: "Send unlocked values to a specific connected app.",
            cta: "Unlock & send",
            extra_copy: Some("Matches: 1 entry"),
        },
        ScopeCase {
            name: "selected",
            scope: UnlockScope::Selected("github-ci-pat".to_owned()),
            title: "Unlock \"github-ci-pat\"",
            subtitle: "Pipe this unlocked value directly to its connected apps without using the clipboard.",
            cta: "Unlock & send",
            extra_copy: None,
        },
        ScopeCase {
            name: "entry-target",
            scope: UnlockScope::EntryTarget {
                entry: "github-ci-pat".to_owned(),
                target: "gh-cli".to_owned(),
            },
            title: "Send \"github-ci-pat\" to gh-cli",
            subtitle: "Pipe \"github-ci-pat\" directly to \"gh-cli\" without using the clipboard.",
            cta: "Unlock & send",
            extra_copy: None,
        },
    ];

    let outer = StubOuterLayer;
    let deliverer = StubDeliverer;

    for (theme_name, pref) in [("light", ThemePreference::Light), ("dark", ThemePreference::Dark)] {
        for (vp_name, size) in [
            ("desktop", Vec2::new(1280.0, 800.0)),
            ("compact", Vec2::new(700.0, 440.0)),
        ] {
            for case in &scopes {
                let ScopeCase {
                    name: scope_name,
                    scope,
                    title: expected_title,
                    subtitle: expected_sub,
                    cta: expected_cta,
                    extra_copy,
                } = case;
                let ctx = Context::default();
                let mut state = fixture_state();
                state.open_unlock_dialog(scope.clone());
                if matches!(scope, UnlockScope::ByTag) {
                    if let ActiveDialog::Unlock {
                        ref mut tag_input, ..
                    } = state.active_dialog
                    {
                        *tag_input = "prod".to_owned();
                    }
                }
                if matches!(scope, UnlockScope::ByTarget) {
                    state.unlock_live.target_input = "gh-cli".to_owned();
                }

                let mut focus_armed = false;
                let snap = run_modal_frame(&ctx, size, pref, Vec::new(), |ctx, p| {
                    render_unlock_modal(
                        ctx,
                        &mut state,
                        p,
                        &outer,
                        &deliverer,
                        false,
                        &mut focus_armed,
                    );
                });

                assert!(
                    snap.has_vector_close_icon,
                    "{theme_name}/{vp_name}/{scope_name}: missing vector Close icon"
                );
                assert!(
                    snap.contains_text(expected_title),
                    "{theme_name}/{vp_name}/{scope_name}: missing title {expected_title:?} in {:?}",
                    snap.rendered_texts
                );
                assert!(
                    snap.contains_text(expected_sub),
                    "{theme_name}/{vp_name}/{scope_name}: missing subtitle {expected_sub:?}"
                );
                assert!(
                    snap.contains_text(expected_cta),
                    "{theme_name}/{vp_name}/{scope_name}: missing Primary CTA {expected_cta:?}"
                );
                if let Some(extra) = extra_copy {
                    assert!(
                        snap.contains_text(extra),
                        "{theme_name}/{vp_name}/{scope_name}: missing scope copy {extra:?}"
                    );
                }
                assert!(
                    snap.primary_cta_rects.len() <= 1,
                    "{theme_name}/{vp_name}/{scope_name}: expected <= 1 Primary CTA, got {}",
                    snap.primary_cta_rects.len()
                );
                if vp_name == "desktop" {
                    assert_eq!(
                        snap.primary_cta_rects.len(),
                        1,
                        "{theme_name}/{vp_name}/{scope_name}: expected 1 enabled Primary CTA"
                    );
                }
                assert!(
                    snap.elapsed_ms < 25.0,
                    "{theme_name}/{vp_name}/{scope_name}: frame took {:.2} ms",
                    snap.elapsed_ms
                );
            }
        }
    }
}

#[test]
fn unlock_modal_busy_state_renders_live_delivery_and_blocks_escape() {
    let outer = StubOuterLayer;
    let deliverer = StubDeliverer;

    for (theme_name, pref) in [("light", ThemePreference::Light), ("dark", ThemePreference::Dark)] {
        let ctx = Context::default();
        let mut state = fixture_state();
        state.set_async_outer(Arc::new(StubOuterLayer));
        state.open_unlock_dialog(UnlockScope::All);
        if let ActiveDialog::Unlock { ref mut pin, .. } = state.active_dialog {
            *pin = Zeroizing::new("123456".to_owned());
        }
        assert!(state.start_unlock_async(None), "async unlock should start");
        assert!(state.is_dialog_busy(), "dialog must be busy");

        state
            .unlock_live
            .upsert_status("gh-cli".to_owned(), LogonDeliveryStatus::Delivered);
        state
            .unlock_live
            .upsert_status("docker".to_owned(), LogonDeliveryStatus::Delivering);

        let mut focus_armed = false;
        let esc_event = vec![Event::Key {
            key: Key::Escape,
            physical_key: Some(Key::Escape),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }];
        let snap = run_modal_frame(&ctx, Vec2::new(960.0, 620.0), pref, esc_event, |ctx, p| {
            render_unlock_modal(
                ctx,
                &mut state,
                p,
                &outer,
                &deliverer,
                false,
                &mut focus_armed,
            );
        });

        assert!(
            matches!(state.active_dialog, ActiveDialog::Unlock { .. }),
            "{theme_name}: Escape must be blocked while Unlock modal is busy"
        );
        assert!(snap.has_vector_close_icon, "{theme_name}: missing Close icon");
        assert!(snap.contains_text("Unlock & send to apps"));
        assert!(snap.contains_text("Sending..."));
        assert!(snap.rendered_texts.iter().any(|t| t == "Decrypting..."), "{theme_name}: expected exact Decrypting... submit button; texts={:?}", snap.rendered_texts);
        assert!(snap.contains_text("gh-cli"));
        assert!(snap.contains_text("Sent"));
        assert!(snap.contains_text("docker"));
        assert!(snap.contains_text("Running..."));
        assert!(
            snap.primary_cta_rects.len() <= 1,
            "{theme_name}: expected <= 1 Primary CTA while busy"
        );
    }
}

#[test]
fn unlock_modal_summary_renders_badges_rows_and_output_box() {
    let outer = StubOuterLayer;
    let deliverer = StubDeliverer;

    for (theme_name, pref) in [("light", ThemePreference::Light), ("dark", ThemePreference::Dark)] {
        for size in [Vec2::new(1280.0, 800.0), Vec2::new(700.0, 440.0)] {
            let ctx = Context::default();
            let mut state = fixture_state();
            state.open_unlock_dialog(UnlockScope::All);
            state.unlock_live.summary = Some(UnlockBatchResult {
                outcomes: vec![
                    UnlockEntryOutcome {
                        entry: "github-ci-pat".to_owned(),
                        status: UnlockEntryStatus::Delivered,
                        receivers: Vec::new(),
                    },
                    UnlockEntryOutcome {
                        entry: "ssh-backup-key".to_owned(),
                        status: UnlockEntryStatus::Skipped,
                        receivers: Vec::new(),
                    },
                    UnlockEntryOutcome {
                        entry: "registry-publish-token".to_owned(),
                        status: UnlockEntryStatus::Failed("receiver exit 1".to_owned()),
                        receivers: Vec::new(),
                    },
                ],
            });
            state
                .unlock_live
                .upsert_status("github-ci-pat".to_owned(), LogonDeliveryStatus::Delivered);
            state
                .unlock_live
                .upsert_status("ssh-backup-key".to_owned(), LogonDeliveryStatus::Skipped);
            state.unlock_live.upsert_status(
                "registry-publish-token".to_owned(),
                LogonDeliveryStatus::Failed("receiver exit 1".to_owned()),
            );
            state.unlock_live.output.push_chunk(&DeliveryOutputChunk {
                entry: "github-ci-pat".to_owned(),
                target: "gh-cli".to_owned(),
                stream: OutputStream::Stdout,
                data: Zeroizing::new(b"Token accepted\n".to_vec()),
            });
            state.unlock_live.output.push_chunk(&DeliveryOutputChunk {
                entry: "registry-publish-token".to_owned(),
                target: "cargo-reg".to_owned(),
                stream: OutputStream::Stderr,
                data: Zeroizing::new(b"Registry auth rejected\n".to_vec()),
            });
            // Default collapsed output state: badges, delivery rows, output header, and Done CTA.
            state.unlock_live.output_expanded = false;
            let mut focus_armed = false;
            let collapsed = run_modal_frame(&ctx, size, pref, Vec::new(), |ctx, p| {
                render_unlock_modal(
                    ctx,
                    &mut state,
                    p,
                    &outer,
                    &deliverer,
                    false,
                    &mut focus_armed,
                );
            });

            assert!(
                collapsed.has_vector_close_icon,
                "{theme_name}: missing Close icon"
            );
            assert!(collapsed.contains_text("Unlock summary"));
            assert!(collapsed.contains_text("Review delivery outcomes for each connected app."));
            assert!(collapsed.contains_text("Sent 1"));
            assert!(collapsed.contains_text("Skipped 1"));
            assert!(collapsed.contains_text("Failed 1"));
            assert!(collapsed.contains_text("github-ci-pat"));
            assert!(collapsed.contains_text("Show output"));
            if size.y >= 700.0 {
                assert!(collapsed.contains_text("Done"));
            }
            if size.y >= 700.0 {
                assert_eq!(
                    collapsed.primary_cta_rects.len(),
                    1,
                    "{theme_name}: summary expected exactly 1 Primary CTA"
                );
            } else {
                assert!(collapsed.primary_cta_rects.len() <= 1);
            }

            // Expanded output state: All/Errors filter chips, Copy output, and captured lines.
            state.unlock_live.output_expanded = true;
            let expanded = run_modal_frame(&ctx, size, pref, Vec::new(), |ctx, p| {
                render_unlock_modal(
                    ctx,
                    &mut state,
                    p,
                    &outer,
                    &deliverer,
                    false,
                    &mut focus_armed,
                );
            });

            assert!(expanded.has_vector_close_icon, "{theme_name}: missing Close icon");
            assert!(expanded.contains_text("Show output"));

            if size.y >= 700.0 {
                assert!(expanded.contains_text("Copy output"));
                assert!(expanded.contains_text("Token accepted"));
                assert!(expanded.contains_text("Registry auth rejected"));
            }
            assert!(
                expanded.primary_cta_rects.len() <= 1,
                "{theme_name}: expanded summary expected <= 1 Primary CTA"
            );
        }
    }
}

#[test]
fn view_secret_modal_input_busy_and_escape_behavior_across_themes() {
    let outer = StubOuterLayer;
    let deliverer = StubDeliverer;
    let now = Instant::now();

    for (theme_name, pref) in [("light", ThemePreference::Light), ("dark", ThemePreference::Dark)] {
        for size in [Vec2::new(1280.0, 800.0), Vec2::new(700.0, 440.0)] {
            let ctx = Context::default();
            let mut state = fixture_state();
            state.open_view_secret_prompt();
            if let ActiveDialog::ViewSecretPrompt { ref mut error, .. } = state.active_dialog {
                *error = Some("Incorrect PIN.".to_owned());
            }

            let mut focus_armed = false;
            let snap = run_modal_frame(&ctx, size, pref, Vec::new(), |ctx, p| {
                render_view_secret_modal(ctx, &mut state, p, &outer, now, false, &mut focus_armed);
            });

            assert!(snap.has_vector_close_icon, "{theme_name}: missing Close icon");
            assert!(snap.contains_text("View \"github-ci-pat\""));
            assert!(snap.contains_text("Enter your vault PIN to reveal this value."));
            assert!(snap.contains_text("Revealed values clear automatically after 30 seconds."));
            assert!(snap.contains_text("Incorrect PIN."));
            assert!(snap.rendered_texts.iter().any(|t| t == "Decrypt"), "{theme_name}: expected exact Decrypt submit button; texts={:?}", snap.rendered_texts);
            assert!(
                snap.contains_text("Cancel"),
                "{theme_name}/{size:?}: missing Cancel; texts={:?}, primary_ctas={:?}, shapes={}",
                snap.rendered_texts,
                snap.primary_cta_rects,
                snap.elapsed_ms
            );
            assert_eq!(
                snap.primary_cta_rects.len(),
                1,
                "{theme_name}: View Secret input expected 1 Primary CTA"
            );
        }

        // Escape closes when idle.
        {
            let ctx = Context::default();
            let mut state = fixture_state();
            state.open_view_secret_prompt();
            let mut focus_armed = false;
            let esc_event = vec![Event::Key {
                key: Key::Escape,
                physical_key: Some(Key::Escape),
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }];
            let _ = run_modal_frame(&ctx, Vec2::new(960.0, 620.0), pref, esc_event, |ctx, p| {
                render_unlock_or_view_modal(
                    ctx,
                    &mut state,
                    p,
                    &outer,
                    &deliverer,
                    now,
                    false,
                    &mut focus_armed,
                );
            });
            assert!(
                matches!(state.active_dialog, ActiveDialog::None),
                "{theme_name}: Escape should close idle View Secret modal"
            );
        }

        // Busy state renders progress and blocks Escape.
        {
            let ctx = Context::default();
            let mut state = fixture_state();
            state.set_async_outer(Arc::new(StubOuterLayer));
            state.open_view_secret_prompt();
            if let ActiveDialog::ViewSecretPrompt { ref mut pin, .. } = state.active_dialog {
                *pin = Zeroizing::new("123456".to_owned());
            }
            assert!(state.start_reveal_async(None), "async reveal should start");
            assert!(state.is_dialog_busy(), "reveal dialog must be busy");

            let mut focus_armed = false;
            let esc_event = vec![Event::Key {
                key: Key::Escape,
                physical_key: Some(Key::Escape),
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }];
            let snap = run_modal_frame(&ctx, Vec2::new(960.0, 620.0), pref, esc_event, |ctx, p| {
                render_view_secret_modal(ctx, &mut state, p, &outer, now, false, &mut focus_armed);
            });

            assert!(
                matches!(state.active_dialog, ActiveDialog::ViewSecretPrompt { .. }),
                "{theme_name}: Escape must be blocked while View Secret modal is busy"
            );
            assert!(snap.has_vector_close_icon, "{theme_name}: missing Close icon");
            assert!(snap.contains_text("View \"github-ci-pat\""));
            assert!(snap.contains_text("Decrypting..."));
            assert!(snap.contains_text("Decrypting github-ci-pat..."));
            assert!(
                snap.primary_cta_rects.len() <= 1,
                "{theme_name}: View Secret busy expected <= 1 Primary CTA"
            );
        }
    }
}
