use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, Event, PointerButton, Pos2, RawInput, Rect, Vec2};
use pin_vault_core::meta::{ReceiverMetadata, VaultEntryInfo};
use pin_vault_core::EntryFormat;
use pin_vault_gui::app::FrameLayoutReport;
use pin_vault_gui::inspector_ui::render_entry_inspector_panel;
use pin_vault_gui::state::{
    ActiveDialog, ThemePreference, UnlockScope, VaultUiState, VerifiedReceiverDisplay,
    ViewedSecretState, SECRET_AUTO_CLEAR_DURATION,
};
use pin_vault_gui::theme::{apply_theme, configure_system_fonts, ThemePalette};
use zeroize::Zeroizing;

fn make_state(entries: Vec<VaultEntryInfo>) -> VaultUiState {
    let mut state = VaultUiState::load(PathBuf::from("/tmp/pv-wave2b-nonexistent")).unwrap();
    state.selected_entry = entries.first().map(|e| e.name.clone());
    state.entries = entries;
    state.inspector_open = true;
    state
}

fn multi_receiver_entry() -> VaultEntryInfo {
    VaultEntryInfo {
        name: "github-pat".to_string(),
        format: Some("v4".to_string()),
        receiver_present: Some(true),
        receiver_command: Some("runner-ctl load".to_string()),
        kind: Some("token".to_string()),
        description: Some("Personal access token for CI runners".to_string()),
        tags: vec!["prod".to_string(), "ci".to_string()],
        expects: Some("PAT".to_string()),
        receiver_target: Some("runner".to_string()),
        receivers: vec![
            ReceiverMetadata {
                target: "runner".to_string(),
                command: "runner-ctl auth --stdin".to_string(),
                tags: vec!["ci".to_string(), "linux".to_string()],
            },
            ReceiverMetadata {
                target: "gh-cli".to_string(),
                command: "gh auth login --with-token".to_string(),
                tags: vec!["dev".to_string()],
            },
        ],
    }
}

fn secret_only_entry() -> VaultEntryInfo {
    VaultEntryInfo {
        name: "recovery-code".to_string(),
        format: Some("v4".to_string()),
        receiver_present: Some(false),
        receiver_command: None,
        kind: Some("password".to_string()),
        description: Some("Backup recovery phrase".to_string()),
        tags: vec!["backup".to_string()],
        expects: None,
        receiver_target: None,
        receivers: Vec::new(),
    }
}

fn collect_texts_and_colors(shapes: &[egui::epaint::ClippedShape]) -> Vec<(String, Color32)> {
    let mut out = Vec::new();
    fn visit(shape: &egui::epaint::Shape, out: &mut Vec<(String, Color32)>) {
        match shape {
            egui::epaint::Shape::Text(t) => {
                let text = t.galley.text().to_string();
                let color = t
                    .galley
                    .job
                    .sections
                    .first()
                    .map(|s| s.format.color)
                    .unwrap_or(t.fallback_color);
                out.push((text, color));
            }
            egui::epaint::Shape::Vec(v) => {
                for s in v {
                    visit(s, out);
                }
            }
            _ => {}
        }
    }
    for cs in shapes {
        visit(&cs.shape, &mut out);
    }
    out
}

fn has_rect_fill(shapes: &[egui::epaint::ClippedShape], target: Color32) -> bool {
    fn visit(shape: &egui::epaint::Shape, target: Color32) -> bool {
        match shape {
            egui::epaint::Shape::Rect(r) => r.fill == target,
            egui::epaint::Shape::Vec(v) => v.iter().any(|s| visit(s, target)),
            _ => false,
        }
    }
    shapes.iter().any(|cs| visit(&cs.shape, target))
}

fn run_frame(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    pref: ThemePreference,
    now: Instant,
    size: Vec2,
    as_drawer: bool,
    events: Vec<Event>,
) -> (FrameLayoutReport, ThemePalette, egui::FullOutput) {
    let mut raw = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
        events,
        ..Default::default()
    };
    raw.focused = true;
    let mut report = FrameLayoutReport::new(Rect::from_min_size(Pos2::ZERO, size));
    let mut dialog_focus_armed = false;
    let mut palette = ThemePalette::light();
    let output = ctx.run(raw, |ctx| {
        configure_system_fonts(ctx);
        palette = apply_theme(ctx, pref);
        render_entry_inspector_panel(
            ctx,
            state,
            &palette,
            now,
            &mut dialog_focus_armed,
            as_drawer,
            &mut report,
        );
    });
    (report, palette, output)
}

fn find_control(report: &FrameLayoutReport, name: &str) -> Rect {
    report
        .interactive_rects
        .iter()
        .find(|(n, _)| n == name)
        .unwrap_or_else(|| {
            let names: Vec<&str> = report.interactive_rects.iter().map(|(n, _)| n.as_str()).collect();
            panic!("control `{name}` not found in {names:?}")
        })
        .1
}

fn has_control(report: &FrameLayoutReport, name: &str) -> bool {
    report.interactive_rects.iter().any(|(n, _)| n == name)
}

fn click_events(pos: Pos2) -> Vec<Event> {
    vec![
        Event::PointerMoved(pos),
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

#[test]
fn s2a_locked_multi_receiver_details_and_responsive_layout() {
    let now = Instant::now();
    for pref in [ThemePreference::Light, ThemePreference::Dark] {
        let ctx = egui::Context::default();
        let mut state = make_state(vec![multi_receiver_entry()]);

        let (rep, _, out) = run_frame(
            &ctx,
            &mut state,
            pref,
            now,
            Vec2::new(1280.0, 800.0),
            true,
            vec![],
        );

        let sidebar = rep.sidebar_rect.expect("wide drawer must set sidebar_rect");
        assert!(
            (sidebar.width() - 420.0).abs() <= 1.0,
            "expected 420 px drawer width, got {}",
            sidebar.width()
        );
        assert!(has_control(&rep, "detail:Unlock & deliver"));
        assert!(has_control(&rep, "detail:View secret"));
        assert!(has_control(&rep, "detail:more"));
        assert!(has_control(&rep, "inspector:close"));

        let texts: Vec<String> = collect_texts_and_colors(&out.shapes)
            .into_iter()
            .map(|(t, _)| t)
            .collect();
        let joined = texts.join("\n");
        assert!(joined.contains("github-pat"), "missing entry name");
        assert!(joined.contains("Receivers"), "missing Receivers heading");
        assert!(joined.contains("Details"), "missing Details heading");
        assert!(joined.contains("runner"), "missing runner target");
        assert!(joined.contains("gh-cli"), "missing gh-cli target");
        assert!(joined.contains("runner-ctl auth --stdin"), "missing command");
        assert!(
            joined.contains("Verified from encrypted file on unlock"),
            "missing verification caption"
        );
        assert!(joined.contains("Expects: PAT"), "missing expects caption");
        assert!(
            !joined.contains("Encrypted on disk") && !joined.contains("Locked on disk"),
            "filler text must not appear: {joined}"
        );

        let deliver_rect = find_control(&rep, "receiver:deliver:runner");
        let (_, _, hover_out) = run_frame(
            &ctx,
            &mut state,
            pref,
            now,
            Vec2::new(1280.0, 800.0),
            true,
            vec![Event::PointerMoved(deliver_rect.center())],
        );
        let hover_joined: String = collect_texts_and_colors(&hover_out.shapes)
            .into_iter()
            .map(|(t, _)| t)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            hover_joined.contains("Deliver"),
            "hovering receiver must reveal inline Deliver action"
        );

        run_frame(
            &ctx,
            &mut state,
            pref,
            now,
            Vec2::new(1280.0, 800.0),
            true,
            click_events(deliver_rect.center()),
        );
        match &state.active_dialog {
            ActiveDialog::Unlock { scope, .. } => {
                assert_eq!(
                    *scope,
                    UnlockScope::EntryTarget {
                        entry: "github-pat".to_string(),
                        target: "runner".to_string(),
                    }
                );
            }
            _ => panic!("expected EntryTarget unlock dialog"),
        }
    }

    let ctx_compact = egui::Context::default();
    let mut state_compact = make_state(vec![multi_receiver_entry()]);
    let (compact_rep, _, compact_out) = run_frame(
        &ctx_compact,
        &mut state_compact,
        ThemePreference::Light,
        now,
        Vec2::new(760.0, 600.0),
        false,
        vec![],
    );
    assert!(compact_rep.central_rect.is_some());
    let compact_text: String = collect_texts_and_colors(&compact_out.shapes)
        .into_iter()
        .map(|(t, _)| t)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(compact_text.contains("Back"), "compact view needs Back action");
    let back_rect = find_control(&compact_rep, "inspector:close");
    run_frame(
        &ctx_compact,
        &mut state_compact,
        ThemePreference::Light,
        now,
        Vec2::new(760.0, 600.0),
        false,
        click_events(back_rect.center()),
    );
    assert!(!state_compact.inspector_open);
}

#[test]
fn s2a_secret_only_and_more_menu_actions() {
    let now = Instant::now();
    let ctx = egui::Context::default();
    let mut state = make_state(vec![secret_only_entry()]);

    let (rep0, _, out0) = run_frame(
        &ctx,
        &mut state,
        ThemePreference::Light,
        now,
        Vec2::new(1280.0, 800.0),
        true,
        vec![],
    );
    assert!(has_control(&rep0, "detail:View secret"));
    assert!(has_control(&rep0, "detail:more"));
    assert!(!has_control(&rep0, "detail:Unlock & deliver"));

    let text0: String = collect_texts_and_colors(&out0.shapes)
        .into_iter()
        .map(|(t, _)| t)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text0.contains("Secret only — no delivery command configured."));

    let more_pos = find_control(&rep0, "detail:more").center();
    run_frame(
        &ctx,
        &mut state,
        ThemePreference::Light,
        now,
        Vec2::new(1280.0, 800.0),
        true,
        click_events(more_pos),
    );
    let (rep_menu, _, out_menu) = run_frame(
        &ctx,
        &mut state,
        ThemePreference::Light,
        now,
        Vec2::new(1280.0, 800.0),
        true,
        vec![],
    );
    assert!(has_control(&rep_menu, "menu:Edit"));
    assert!(has_control(&rep_menu, "menu:Verify & unlock"));
    assert!(has_control(&rep_menu, "menu:Delete"));
    let menu_text: String = collect_texts_and_colors(&out_menu.shapes)
        .into_iter()
        .map(|(t, _)| t)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(menu_text.contains("Edit entry"));
    assert!(menu_text.contains("Delete entry"));

    let edit_pos = find_control(&rep_menu, "menu:Edit").center();
    run_frame(
        &ctx,
        &mut state,
        ThemePreference::Light,
        now,
        Vec2::new(1280.0, 800.0),
        true,
        click_events(edit_pos),
    );
    assert!(matches!(state.active_dialog, ActiveDialog::UpdateEntry(_)));

    state.active_dialog = ActiveDialog::None;
    run_frame(
        &ctx,
        &mut state,
        ThemePreference::Light,
        now,
        Vec2::new(1280.0, 800.0),
        true,
        click_events(more_pos),
    );
    let (rep_menu2, _, _) = run_frame(
        &ctx,
        &mut state,
        ThemePreference::Light,
        now,
        Vec2::new(1280.0, 800.0),
        true,
        vec![],
    );
    let del_pos = find_control(&rep_menu2, "menu:Delete").center();
    run_frame(
        &ctx,
        &mut state,
        ThemePreference::Light,
        now,
        Vec2::new(1280.0, 800.0),
        true,
        click_events(del_pos),
    );
    assert!(matches!(state.active_dialog, ActiveDialog::RemoveEntry { .. }));
}

#[test]
fn s2b_revealed_secret_countdown_warning_copy_and_clear() {
    let base = Instant::now();
    let ctx = egui::Context::default();
    let mut state = make_state(vec![multi_receiver_entry()]);
    state.viewed_secret = Some(ViewedSecretState {
        entry_name: "github-pat".to_string(),
        format: EntryFormat::PinVault4,
        secret_utf8: Some(Zeroizing::new("ghp_demo_token_987654".to_string())),
        secret_len: 21,
        note: Zeroizing::new("Rotate every 90 days".to_string()),
        receiver_count: 1,
        receiver_command: Zeroizing::new("runner-ctl auth --stdin".to_string()),
        verified_receivers: vec![VerifiedReceiverDisplay {
            target: "runner".to_string(),
            tags: vec!["ci".to_string()],
            command: Zeroizing::new("runner-ctl auth --stdin".to_string()),
        }],
        revealed: false,
        expires_at: base + SECRET_AUTO_CLEAR_DURATION,
    });

    // Normal state (> 5 s remaining): 25 s left.
    let t_normal = base + Duration::from_secs(5);
    let (rep_norm, pal_norm, out_norm) = run_frame(
        &ctx,
        &mut state,
        ThemePreference::Dark,
        t_normal,
        Vec2::new(1280.0, 800.0),
        true,
        vec![],
    );
    assert!(!has_control(&rep_norm, "detail:View secret"));
    assert!(has_control(&rep_norm, "viewed:Clear now"));
    assert!(has_control(&rep_norm, "viewed:Reveal"));
    assert!(has_control(&rep_norm, "viewed:Copy"));

    let norm_texts = collect_texts_and_colors(&out_norm.shapes);
    assert!(norm_texts.iter().any(|(t, _)| t.contains("••••••••••••")));
    assert!(norm_texts.iter().any(|(t, _)| t.contains("Rotate every 90 days")));
    assert!(norm_texts.iter().any(|(t, _)| t.contains("Verified receivers")));
    assert!(
        has_rect_fill(&out_norm.shapes, pal_norm.primary),
        "countdown bar > 5s must use primary fill"
    );
    assert!(
        norm_texts
            .iter()
            .any(|(t, c)| t.contains("Clears in") && *c != pal_norm.warning),
        "Clears in label > 5s must not use warning color"
    );

    // Click Reveal -> shows plaintext and flips to Hide.
    let reveal_pos = find_control(&rep_norm, "viewed:Reveal").center();
    run_frame(
        &ctx,
        &mut state,
        ThemePreference::Dark,
        t_normal,
        Vec2::new(1280.0, 800.0),
        true,
        click_events(reveal_pos),
    );
    assert!(state.viewed_secret.as_ref().unwrap().revealed);
    let (rep_rev, _, out_rev) = run_frame(
        &ctx,
        &mut state,
        ThemePreference::Dark,
        t_normal,
        Vec2::new(1280.0, 800.0),
        true,
        vec![],
    );
    assert!(has_control(&rep_rev, "viewed:Hide"));
    let rev_text: String = collect_texts_and_colors(&out_rev.shapes)
        .into_iter()
        .map(|(t, _)| t)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(rev_text.contains("ghp_demo_token_987654"));

    // Click Copy -> shows green Copied state for 2 s, then reverts to Copy.
    let copy_pos = find_control(&rep_rev, "viewed:Copy").center();
    run_frame(
        &ctx,
        &mut state,
        ThemePreference::Dark,
        t_normal,
        Vec2::new(1280.0, 800.0),
        true,
        click_events(copy_pos),
    );
    assert!(state.clipboard_dirty);
    let (_, pal_copied, out_copied) = run_frame(
        &ctx,
        &mut state,
        ThemePreference::Dark,
        t_normal + Duration::from_secs(1),
        Vec2::new(1280.0, 800.0),
        true,
        vec![],
    );
    let copied_texts = collect_texts_and_colors(&out_copied.shapes);
    assert!(copied_texts.iter().any(|(t, _)| t == "Copied"));
    assert!(has_rect_fill(&out_copied.shapes, pal_copied.success_container));

    let (_, _, out_after_2s) = run_frame(
        &ctx,
        &mut state,
        ThemePreference::Dark,
        t_normal + Duration::from_secs(3),
        Vec2::new(1280.0, 800.0),
        true,
        vec![],
    );
    let after_2s_texts = collect_texts_and_colors(&out_after_2s.shapes);
    assert!(after_2s_texts.iter().any(|(t, _)| t == "Copy"));

    // Urgent countdown (<= 5 s remaining): 4 s left.
    let t_urgent = state.viewed_secret.as_ref().unwrap().expires_at - Duration::from_secs(4);
    let (rep_urg, pal_urg, out_urg) = run_frame(
        &ctx,
        &mut state,
        ThemePreference::Dark,
        t_urgent,
        Vec2::new(1280.0, 800.0),
        true,
        vec![],
    );
    let urg_texts = collect_texts_and_colors(&out_urg.shapes);
    assert!(
        has_rect_fill(&out_urg.shapes, pal_urg.warning),
        "countdown bar <= 5s must shift to warning fill"
    );
    assert!(
        urg_texts
            .iter()
            .any(|(t, c)| t.contains("Clears in") && *c == pal_urg.warning),
        "Clears in label <= 5s must shift to warning color"
    );

    // Clear now wipes viewed_secret.
    let clear_pos = find_control(&rep_urg, "viewed:Clear now").center();
    run_frame(
        &ctx,
        &mut state,
        ThemePreference::Dark,
        t_urgent,
        Vec2::new(1280.0, 800.0),
        true,
        click_events(clear_pos),
    );
    assert!(state.viewed_secret.is_none());
}

#[test]
fn s2b_binary_secret_disables_copy_and_shows_notice() {
    let now = Instant::now();
    let ctx = egui::Context::default();
    let mut state = make_state(vec![secret_only_entry()]);
    state.viewed_secret = Some(ViewedSecretState {
        entry_name: "recovery-code".to_string(),
        format: EntryFormat::PinVault4,
        secret_utf8: None,
        secret_len: 32,
        note: Zeroizing::new(String::new()),
        receiver_count: 0,
        receiver_command: Zeroizing::new(String::new()),
        verified_receivers: Vec::new(),
        revealed: false,
        expires_at: now + SECRET_AUTO_CLEAR_DURATION,
    });

    let (rep, _, out) = run_frame(
        &ctx,
        &mut state,
        ThemePreference::Light,
        now,
        Vec2::new(1280.0, 800.0),
        true,
        vec![],
    );
    let joined: String = collect_texts_and_colors(&out.shapes)
        .into_iter()
        .map(|(t, _)| t)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        joined.contains("Binary secret cannot be copied"),
        "missing binary copy guard notice: {joined}"
    );

    let copy_pos = find_control(&rep, "viewed:Copy").center();
    run_frame(
        &ctx,
        &mut state,
        ThemePreference::Light,
        now,
        Vec2::new(1280.0, 800.0),
        true,
        click_events(copy_pos),
    );
    assert!(!state.clipboard_dirty, "binary secret must never copy");

    let reveal_pos = find_control(&rep, "viewed:Reveal").center();
    run_frame(
        &ctx,
        &mut state,
        ThemePreference::Light,
        now,
        Vec2::new(1280.0, 800.0),
        true,
        click_events(reveal_pos),
    );
    let (_, _, out_rev) = run_frame(
        &ctx,
        &mut state,
        ThemePreference::Light,
        now,
        Vec2::new(1280.0, 800.0),
        true,
        vec![],
    );
    let rev_joined: String = collect_texts_and_colors(&out_rev.shapes)
        .into_iter()
        .map(|(t, _)| t)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(rev_joined.contains("<binary secret: 32 bytes>"));
}
