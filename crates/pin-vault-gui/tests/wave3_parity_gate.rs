//! Wave 3 unified table-driven parity gate checking all 8 invariants from
//! `anti-slop-archetypes.md` across `screen x state x theme` in `< 1 s`.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::epaint::ClippedShape;
use eframe::egui::{Context, FontFamily, FontId, Pos2, RawInput, Rect, Shadow, Shape, Vec2};
use pin_vault_core::delivery::{DeliveryOutputChunk, OutputStream};
use pin_vault_core::meta::{EntryMetadata, ReceiverMetadata, VaultEntryInfo};
use pin_vault_core::{CoreError, EntryFormat, OuterLayer, SecretBytes};
use pin_vault_gui::app::FrameLayoutReport;
use pin_vault_gui::errors::OuterLayerStatus;
use pin_vault_gui::kit::primitives::recorded_a11y_controls;
use pin_vault_gui::kit::tokens::{
    apply_kit_theme, contrast_ratio, font_family_medium, Palette, ThemePreference, CHIP_HEIGHT,
    CONTROL_HEIGHT, MASTER_LIST_WIDTH,
};
use pin_vault_gui::screens::home::{render_home_screen, HomeListState};
use pin_vault_gui::screens::inspector::render_entry_inspector;
use pin_vault_gui::screens::modals_entry::render_entry_modals;
use pin_vault_gui::screens::modals_unlock::render_unlock_or_view_modal;
use pin_vault_gui::screens::prompts::{render_logon_unlock_ui, render_prompt_pin_ui};
use pin_vault_gui::screens::settings::render_vault_settings_panel;
use pin_vault_gui::state::{
    ActiveDialog, DialogStep, LogonDeliveryStatus, LogonPhase, LogonState, PinPromptState,
    SecretDeliverer, StatusBanner, UnlockScope, VaultUiState, ViewedSecretState,
    SECRET_AUTO_CLEAR_DURATION,
};
use zeroize::Zeroizing;

struct MockOuter;
impl OuterLayer for MockOuter {
    fn wrap(&self, data: &[u8]) -> Result<Vec<u8>, CoreError> {
        Ok(data.to_vec())
    }
    fn unwrap(&self, data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
        Ok(Zeroizing::new(data.to_vec()))
    }
    fn layer_name(&self) -> &'static str {
        "dpapi"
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

fn ready_outer() -> OuterLayerStatus {
    OuterLayerStatus {
        layer_name: "dpapi".to_owned(),
        ready: true,
        custom_wrapper_configured: false,
        summary: "Device protection ready.".to_owned(),
        guidance: None,
    }
}

fn unready_outer() -> OuterLayerStatus {
    OuterLayerStatus {
        layer_name: "headless-linux".to_owned(),
        ready: false,
        custom_wrapper_configured: false,
        summary: "Set PIN_VAULT_WRAP to enable outer encryption.".to_owned(),
        guidance: Some("Export PIN_VAULT_WRAP before creating secrets.".to_owned()),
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

fn assert_no_clipped_shapes(shapes: &[ClippedShape], screen: Rect, label: &str) {
    let eps = 2.0;
    walk_shapes(shapes, &mut |clip, shape| {
        if matches!(shape, Shape::Mesh(_) | Shape::Noop | Shape::Callback(_)) {
            return;
        }
        if let Shape::Rect(r) = shape {
            if r.blur_width > 0.0 {
                return;
            }
        }
        let v = shape.visual_bounding_rect();
        if !v.is_finite() || v.width() <= 0.0 || v.height() <= 0.0 || !clip.is_finite() {
            return;
        }
        assert!(
            v.min.x >= screen.min.x - eps && v.max.x <= screen.max.x + eps,
            "[{label}] shape {v:?} overflows screen horizontally {screen:?}"
        );
        let unscrolled =
            (clip.min.y - screen.min.y).abs() <= eps && (clip.max.y - screen.max.y).abs() <= eps;
        if unscrolled {
            assert!(
                v.min.y >= screen.min.y - eps && v.max.y <= screen.max.y + eps,
                "[{label}] unscrolled shape {v:?} overflows screen vertically {screen:?}"
            );
        }
    });
}

fn assert_clean_copy(texts: &[String], label: &str) {
    for text in texts {
        for ch in text.chars() {
            let code = ch as u32;
            assert!(
                !(0x2190..=0x2BFF).contains(&code) && code != 0x203A,
                "[{label}] forbidden dingbat U+{code:04X} in {text:?}"
            );
        }
        assert!(!text.contains("DEMO"), "[{label}] DEMO slop in {text:?}");
        assert!(
            !text.contains("Encrypted on disk"),
            "[{label}] placeholder slop in {text:?}"
        );
        assert!(
            !text.contains("nonexistent"),
            "[{label}] placeholder path slop in {text:?}"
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
        for (name, fid) in &families {
            let font = locked.fonts.font(fid);
            for ch in sample.chars().filter(|c| !c.is_whitespace()) {
                assert!(
                    font.has_glyph(ch),
                    "font `{name}` rendered .notdef tofu for {ch:?}"
                );
            }
        }
    });
}

struct GateFrame {
    texts: Vec<String>,
    primary_ctas: Vec<Rect>,
    chip_rects: Vec<Rect>,
    a11y_controls: Vec<(String, Rect)>,
}

fn run_gate_frame(
    ctx: &Context,
    size: Vec2,
    pref: ThemePreference,
    label: &str,
    mut draw: impl FnMut(&Context, &Palette),
) -> GateFrame {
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

    assert_no_clipped_shapes(&output.shapes, screen, label);

    let mut texts = Vec::new();
    let mut primary_ctas = Vec::new();
    let mut chip_rects = Vec::new();
    walk_shapes(&output.shapes, &mut |_clip, shape| match shape {
        Shape::Text(t) => {
            let s = t.galley.text().trim();
            if !s.is_empty() {
                texts.push(s.to_owned());
            }
        }
        Shape::Rect(r) if r.blur_width == 0.0 => {
            if (r.fill == palette.primary || r.fill == palette.primary_container)
                && (r.rect.height() - CONTROL_HEIGHT).abs() <= 2.0
                && r.rect.width() >= CONTROL_HEIGHT
            {
                primary_ctas.push(r.rect);
            }
            let in_filter_region = if size.x >= 860.0 {
                r.rect.max.x <= MASTER_LIST_WIDTH + 2.0 && r.rect.min.y >= 100.0 && r.rect.min.y < 180.0
            } else {
                r.rect.min.y >= 90.0 && r.rect.min.y < 180.0
            };
            if (r.rect.height() - CHIP_HEIGHT).abs() <= 2.0
                && r.rect.width() >= 28.0
                && in_filter_region
            {
                chip_rects.push(r.rect);
            }
        }
        _ => {}
    });

    assert_clean_copy(&texts, label);
    let a11y_controls = recorded_a11y_controls(ctx);
    GateFrame {
        texts,
        primary_ctas,
        chip_rects,
        a11y_controls,
    }
}

fn make_sample_entries() -> Vec<VaultEntryInfo> {
    let mut entries = Vec::new();
    let specs = [
        ("github-ci-pat", "token", "CI automation token", &["ci", "prod"][..], 2),
        ("docker-registry", "api-key", "Container registry key", &["deploy", "ops"][..], 1),
        ("ssh-deploy-key", "ssh-key", "Release host key", &["infra", "ssh"][..], 1),
        ("backup-passphrase", "password", "Encrypted archive key", &["backup", "vault"][..], 0),
        ("npm-publish-tok", "token", "Package publish token", &["release"][..], 1),
        ("sentry-auth-tok", "api-key", "Release sourcemaps", &["monitoring"][..], 0),
    ];
    for (name, kind, desc, tags, recv_count) in specs {
        let mut receivers = Vec::new();
        for idx in 0..recv_count {
            receivers.push(ReceiverMetadata {
                target: format!("target-{idx}"),
                command: format!("/usr/local/bin/receiver-{idx} --stdin"),
                tags: vec!["auto".to_owned()],
                binding: Default::default(),
                payload_mode: Default::default(),
            });
        }
        let meta = EntryMetadata::new_v2(
            recv_count > 0,
            Some(kind.to_owned()),
            Some(desc.to_owned()),
            tags.iter().map(|t| (*t).to_owned()).collect(),
            Some("UTF-8 secret".to_owned()),
            receivers.first().map(|r| r.command.clone()),
        )
        .unwrap();
        entries.push(VaultEntryInfo {
            name: name.to_owned(),
            format: Some("v2".to_owned()),
            kind: meta.kind,
            description: meta.description,
            tags: meta.tags,
            expects: meta.expects,
            receiver_present: meta.receiver_present,
            receiver_command: meta.receiver_command,
            receiver_target: receivers.first().map(|r| r.target.clone()),
            receivers,
        });
    }
    entries
}

fn empty_state() -> VaultUiState {
    let dir = std::env::temp_dir().join(format!("pv-wave3-gate-{}", std::process::id()));
    let _ = fs::create_dir_all(&dir);
    VaultUiState::load(dir).expect("load empty temp vault")
}

fn make_populated_state() -> VaultUiState {
    let mut state = empty_state();
    state.entries = make_sample_entries();
    state.select_entry(Some("github-ci-pat".to_owned()));
    state
}

fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(entries) = fs::read_dir(dir) {
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                collect_rs(&p, out);
            } else if p.extension().and_then(|s| s.to_str()) == Some("rs") {
                out.push(p);
            }
        }
    }
}

#[test]
fn wave3_parity_gate_all_8_checks_under_1s() {
    let gate_start = Instant::now();
    let now = Instant::now();
    let outer = MockOuter;
    let deliverer = MockDeliverer;

    // =========================================================================
    // CHECK 1: Zone & Kill-List Lock (0 legacy files, 0 Kill-List references)
    // =========================================================================
    let crate_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let src_dir = crate_root.join("src");
    for legacy in [
        "manager_ui.rs",
        "dialogs_ui.rs",
        "s3_dialogs.rs",
        "prompts_ui.rs",
        "widgets.rs",
        "theme.rs",
    ] {
        assert!(
            !src_dir.join(legacy).exists(),
            "Check 1 failed: legacy file src/{legacy} still exists"
        );
    }
    let mut src_files = Vec::new();
    collect_rs(&src_dir, &mut src_files);
    for file in &src_files {
        let content = fs::read_to_string(file).unwrap();
        for forbidden in [
            "crate::theme",
            "crate::widgets",
            "crate::manager_ui",
            "crate::dialogs_ui",
            "crate::s3_dialogs",
            "crate::prompts_ui",
        ] {
            assert!(
                !content.contains(forbidden),
                "Check 1 failed: {} contains Kill List import `{forbidden}`",
                file.display()
            );
        }
    }

    // =========================================================================
    // CHECK 5: Contrast & Elevation (WCAG AA + Light-mode soft shadows)
    // =========================================================================
    for (name, p) in [("light", Palette::light()), ("dark", Palette::dark())] {
        for surf in [
            p.surface,
            p.surface_container_lowest,
            p.surface_container_low,
            p.surface_container,
            p.surface_container_high,
        ] {
            assert!(
                contrast_ratio(p.on_surface, surf) >= 4.5,
                "Check 5 failed: {name} on_surface contrast < 4.5"
            );
            assert!(
                contrast_ratio(p.on_surface_variant, surf) >= 4.5,
                "Check 5 failed: {name} on_surface_variant contrast < 4.5"
            );
        }
        assert!(contrast_ratio(p.on_primary, p.primary) >= 4.5);
        assert!(contrast_ratio(p.on_primary_container, p.primary_container) >= 4.5);
        assert!(contrast_ratio(p.on_success_container, p.success_container) >= 4.5);
        assert!(contrast_ratio(p.on_warning_container, p.warning_container) >= 4.5);
        assert!(contrast_ratio(p.on_error_container, p.error_container) >= 4.5);
        assert!(contrast_ratio(p.outline, p.surface) >= 3.0);
        assert_ne!(
            p.success, p.error,
            "Check 5 failed: error red must never style positive state"
        );
    }
    assert_ne!(
        Palette::light().card_shadow(),
        Shadow::NONE,
        "Check 5 failed: Light-mode cards require soft elevation shadow"
    );
    assert_eq!(
        Palette::dark().card_shadow(),
        Shadow::NONE,
        "Check 5 failed: Dark-mode cards use tonal steps without drop shadow"
    );

    // =========================================================================
    // CHECKS 2, 3, 4, 6, 7 across screen x state x theme
    // =========================================================================
    let ctx = Context::default();
    let themes = [("light", ThemePreference::Light), ("dark", ThemePreference::Dark)];
    let desktop_vps = [
        ("1280x800", Vec2::new(1280.0, 800.0)),
        ("720x540", Vec2::new(720.0, 540.0)),
    ];

    for (theme_name, pref) in themes {
        for (vp_name, vp_size) in desktop_vps {
            // 1) Home: Onboarding (empty vault)
            {
                let mut st = empty_state();
                let mut home_state = HomeListState::new();
                let mut armed = false;
                let frame = run_gate_frame(
                    &ctx,
                    vp_size,
                    pref,
                    &format!("home-onboarding/{theme_name}/{vp_name}"),
                    |ctx, p| {
                        render_home_screen(ctx, &mut st, &mut home_state, p, &ready_outer(), &mut armed);
                    },
                );
                assert_eq!(frame.primary_ctas.len(), 1, "onboarding must have 1 Primary CTA");
                assert!(frame.texts.iter().any(|t| t == "Add first secret"));
            }

            // 2) Home: Populated + single-row filter chip strip + chrome <= 20%
            {
                let mut st = make_populated_state();
                st.status_banner = Some(StatusBanner::success("Delivered 2 receivers."));
                let mut home_state = HomeListState::new();
                let mut armed = false;
                let frame = run_gate_frame(
                    &ctx,
                    vp_size,
                    pref,
                    &format!("home-populated/{theme_name}/{vp_name}"),
                    |ctx, p| {
                        render_home_screen(ctx, &mut st, &mut home_state, p, &ready_outer(), &mut armed);
                    },
                );
                assert_eq!(frame.primary_ctas.len(), 1, "populated home must have 1 Primary CTA");
                // Check 4: single-row filter chips (all chips share same Y row)
                if let Some(first_y) = frame.chip_rects.first().map(|r| r.min.y) {
                    for r in &frame.chip_rects {
                        assert!(
                            (r.min.y - first_y).abs() <= 4.0,
                            "Check 4 failed: filter chips wrapped onto multiple rows on {theme_name}/{vp_name}"
                        );
                    }
                    // Persistent header + filter chrome area <= 20% of 1280x800 desktop viewport.
                    if vp_size.y >= 800.0 {
                        let header_area = vp_size.x * 56.0;
                        let filter_strip_h = (first_y + CHIP_HEIGHT - 56.0).max(0.0);
                        let filter_area = 720.0_f32.min(vp_size.x) * filter_strip_h;
                        let chrome_ratio = (header_area + filter_area) / (vp_size.x * vp_size.y);
                        assert!(
                            chrome_ratio <= 0.20,
                            "Check 4 failed: chrome area ratio {:.1}% > 20%",
                            chrome_ratio * 100.0
                        );
                    }
                }
            }

            // 3) Home: Filtered empty state
            {
                let mut st = make_populated_state();
                st.search_text = "zz-unmatched-query".to_owned();
                let mut home_state = HomeListState::new();
                let mut armed = false;
                let frame = run_gate_frame(
                    &ctx,
                    vp_size,
                    pref,
                    &format!("home-empty-filtered/{theme_name}/{vp_name}"),
                    |ctx, p| {
                        render_home_screen(ctx, &mut st, &mut home_state, p, &ready_outer(), &mut armed);
                    },
                );
                assert_eq!(frame.primary_ctas.len(), 1);
                assert!(frame.texts.iter().any(|t| t == "No matching entries"));
            }

            // 4) Inspector: Populated with receivers + Viewed Secret (0 duplicate Details)
            {
                let mut st = make_populated_state();
                st.inspector_open = true;
                st.viewed_secret = Some(ViewedSecretState {
                    entry_name: "github-ci-pat".to_owned(),
                    format: EntryFormat::PinVault4,
                    secret_utf8: Some(Zeroizing::new("ghp_sample_value".to_owned())),
                    secret_len: 16,
                    secrets: Vec::new(),
                    note: Zeroizing::new("Rotate quarterly".to_owned()),
                    receiver_count: 1,
                    receiver_command: Zeroizing::new("/usr/local/bin/receiver-0".to_owned()),
                    verified_receivers: vec![],
                    revealed: false,
                    expires_at: now + SECRET_AUTO_CLEAR_DURATION,
                });
                let mut armed = false;
                let frame = run_gate_frame(
                    &ctx,
                    vp_size,
                    pref,
                    &format!("inspector-viewed/{theme_name}/{vp_name}"),
                    |ctx, p| {
                        let _ = render_entry_inspector(ctx, &mut st, p, now, &mut armed);
                    },
                );
                assert!(frame.primary_ctas.len() <= 1);
                assert!(
                    frame.a11y_controls.iter().any(|(l, _)| l == "Close dialog"),
                    "Check 3 failed: Inspector missing accessible Close dialog"
                );
                assert!(
                    !frame.texts.iter().any(|t| t == "Details"),
                    "Check 7 failed: Inspector must not render duplicate bottom Details section"
                );
            }

            // 5) Settings: Setup required
            {
                let mut st = make_populated_state();
                let mut armed = false;
                let frame = run_gate_frame(
                    &ctx,
                    vp_size,
                    pref,
                    &format!("settings/{theme_name}/{vp_name}"),
                    |ctx, p| {
                        render_vault_settings_panel(ctx, &mut st, p, &unready_outer(), now, &mut armed);
                    },
                );
                assert!(frame.primary_ctas.len() <= 1);
                assert!(frame.texts.iter().any(|t| t == "Settings & security"));
            }

            // 6) Modals: Add, Update, Remove, Repin, Unlock (input/busy/summary), ViewSecret
            type ModalSetup = (&'static str, Box<dyn FnOnce(&mut VaultUiState)>);
            let modal_cases: Vec<ModalSetup> = vec![
                ("add-form", Box::new(|s| s.open_add_dialog())),
                (
                    "add-pin",
                    Box::new(|s| {
                        s.open_add_dialog();
                        if let ActiveDialog::AddEntry(ref mut f) = s.active_dialog {
                            f.name = "new-key".to_owned();
                            f.secret = Zeroizing::new("secret-val".to_owned());
                            f.step = DialogStep::Pin;
                        }
                    }),
                ),
                ("update-form", Box::new(|s| s.open_update_dialog())),
                ("remove-step1", Box::new(|s| s.open_remove_dialog())),
                ("repin", Box::new(|s| s.open_repin_dialog())),
                (
                    "unlock-input",
                    Box::new(|s| s.open_unlock_dialog(UnlockScope::All)),
                ),
                (
                    "unlock-busy",
                    Box::new(|s| {
                        s.open_unlock_dialog(UnlockScope::All);
                        s.unlock_live.statuses = vec![
                            ("github-ci-pat · target-0".to_owned(), LogonDeliveryStatus::Delivering),
                            ("docker-registry · target-0".to_owned(), LogonDeliveryStatus::Delivered),
                        ];
                    }),
                ),
                ("view-secret", Box::new(|s| s.open_view_secret_prompt())),
            ];

            for (case_name, setup) in modal_cases {
                let mut st = make_populated_state();
                setup(&mut st);
                let mut armed = false;
                let frame = run_gate_frame(
                    &ctx,
                    vp_size,
                    pref,
                    &format!("modal-{case_name}/{theme_name}/{vp_name}"),
                    |ctx, p| {
                        let handled = render_entry_modals(ctx, &mut st, p, &outer, &mut armed);
                        if !handled {
                            render_unlock_or_view_modal(
                                ctx, &mut st, p, &outer, &deliverer, now, false, &mut armed,
                            );
                        }
                    },
                );
                assert!(
                    frame.primary_ctas.len() <= 1,
                    "Check 2 failed on modal-{case_name}/{theme_name}/{vp_name}: {} Primary CTAs",
                    frame.primary_ctas.len()
                );
                assert!(
                    frame.a11y_controls.iter().any(|(l, _)| l == "Close dialog"),
                    "Check 3 failed on modal-{case_name}/{theme_name}/{vp_name}: missing Close dialog"
                );
            }
        }

        // 7) Standalone compact prompts (Mode 2 & Mode 3) at 460x260 and 360x200
        for (vp_name, vp_size) in [
            ("460x260", Vec2::new(460.0, 260.0)),
            ("360x200", Vec2::new(360.0, 200.0)),
        ] {
            let mut prompt_state = PinPromptState::new("Unlock PinVault".to_owned(), Some(3));
            let mut sink = Vec::new();
            let mut focus = false;
            let frame = run_gate_frame(
                &ctx,
                vp_size,
                pref,
                &format!("prompt-pin/{theme_name}/{vp_name}"),
                |ctx, p| {
                    let mut rep = FrameLayoutReport::new(ctx.screen_rect());
                    render_prompt_pin_ui(ctx, &mut prompt_state, p, &mut focus, &mut sink, &mut rep);
                },
            );
            assert_eq!(frame.primary_ctas.len(), 1);
            assert!(frame.texts.iter().any(|t| t == "Unlock"));

            let mut logon_state = LogonState::from_vault_result(
                Err(CoreError::NotFound("Vault directory missing".into())),
                now,
            );
            logon_state.output_buffer.push_chunk(&DeliveryOutputChunk {
                entry: "github-ci-pat".to_owned(),
                target: "gh-cli".to_owned(),
                stream: OutputStream::Stderr,
                data: Zeroizing::new(b"auth failed\n".to_vec()),
            });
            let mut l_focus = false;
            let frame = run_gate_frame(
                &ctx,
                vp_size,
                pref,
                &format!("logon-error/{theme_name}/{vp_name}"),
                |ctx, p| {
                    let mut rep = FrameLayoutReport::new(ctx.screen_rect());
                    render_logon_unlock_ui(
                        ctx,
                        &mut logon_state,
                        p,
                        &mut l_focus,
                        &outer,
                        &deliverer,
                        &mut rep,
                    );
                },
            );
            assert!(frame.primary_ctas.len() <= 1);
            assert!(matches!(logon_state.phase, LogonPhase::Error { .. }));
        }
    }

    // =========================================================================
    // CHECK 6 (Glyphs): 0 .notdef tofu across Latin + Cyrillic + numerals
    // =========================================================================
    assert_fonts_no_tofu(
        &ctx,
        "PinVault Unlock Settings Настройки Хранилище Пароль 0123456789",
    );

    // =========================================================================
    // CHECK 8: Deep-scroll -> filter mutation resets scrollOffset=0 & clamps focus
    // =========================================================================
    {
        let mut st = make_populated_state();
        let mut home_state = HomeListState::new();
        home_state.scroll_offset = 420.0;
        home_state.focused_index = Some(5);

        st.tag_filter = Some("ci".to_owned());
        let changed = home_state.sync_filter_and_clamp(&mut st);
        assert!(changed, "Check 8 failed: filter change must be detected");
        assert_eq!(
            home_state.scroll_offset, 0.0,
            "Check 8 failed: scroll_offset must reset to 0.0 on filter change"
        );
        assert_eq!(
            home_state.focused_index,
            Some(0),
            "Check 8 failed: focused_index must clamp to [0, count - 1]"
        );

        st.search_text = "zz-no-match".to_owned();
        let changed_empty = home_state.sync_filter_and_clamp(&mut st);
        assert!(changed_empty);
        assert_eq!(home_state.scroll_offset, 0.0);
        assert_eq!(home_state.focused_index, None);
    }

    let total_elapsed = gate_start.elapsed();
    assert!(
        total_elapsed < Duration::from_secs(1),
        "Wave 3 parity gate exceeded 1 s budget: {:?}",
        total_elapsed
    );
}
