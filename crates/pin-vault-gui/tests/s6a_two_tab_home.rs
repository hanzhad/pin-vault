//! Behavioral tests for Slice 6a: two-tab Home IA, global search, and login/composite inspectors.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use egui::epaint::ClippedShape;
use egui::{Context, Event, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape, Vec2};
use pin_vault_core::meta::{
    DeliveryPayloadMode, EntryMetadata, ReceiverMetadata, SecretBinding, SecretMetadata,
    ATTR_LOGIN, ATTR_SERVICE,
};
use pin_vault_gui::errors::OuterLayerStatus;
use pin_vault_gui::kit::tokens::{apply_kit_theme, Palette, ThemePreference};
use pin_vault_gui::screens::home::{render_home_screen, HomeListState};
use pin_vault_gui::screens::inspector::render_entry_inspector;
use pin_vault_gui::state::VaultUiState;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TempVault {
    dir: PathBuf,
}

impl TempVault {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock after epoch")
            .as_nanos();
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "pv-s6a-{label}-{}-{nanos}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp vault dir");
        Self { dir }
    }

    fn path(&self) -> &Path {
        &self.dir
    }

    fn write_entry(&self, name: &str, meta: &EntryMetadata) {
        let bin_path = self.dir.join(format!("{name}.bin"));
        let meta_path = self.dir.join(format!("{name}.meta"));
        fs::write(&bin_path, b"PVLT\x04placeholder").expect("write dummy bin file");
        let bytes = meta.to_json_bytes().expect("serialize schema-3 metadata");
        fs::write(&meta_path, bytes).expect("write meta file");
    }
}

impl Drop for TempVault {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn ready_outer() -> OuterLayerStatus {
    OuterLayerStatus {
        layer_name: "local-test".to_owned(),
        ready: true,
        custom_wrapper_configured: false,
        summary: "Outer layer ready".to_owned(),
        guidance: None,
    }
}

fn secret_meta(key: &str) -> SecretMetadata {
    SecretMetadata {
        key: key.to_owned(),
        kind: None,
        description: None,
        tags: Vec::new(),
        expects: None,
    }
}

fn receiver_meta(target: &str, command: &str, binding: SecretBinding) -> ReceiverMetadata {
    ReceiverMetadata {
        target: target.to_owned(),
        command: command.to_owned(),
        tags: Vec::new(),
        binding,
        payload_mode: DeliveryPayloadMode::Auto,
    }
}

fn make_meta(
    description: &str,
    secrets: Vec<SecretMetadata>,
    attributes: BTreeMap<String, String>,
    receivers: Vec<ReceiverMetadata>,
) -> EntryMetadata {
    let has_receivers = !receivers.is_empty();
    let first_target = receivers.first().map(|r| r.target.clone());
    let first_cmd = receivers.first().map(|r| r.command.clone());
    EntryMetadata {
        schema: 3,
        format: Some("pin-vault4".to_owned()),
        receiver_present: Some(has_receivers),
        receiver_command: first_cmd,
        kind: None,
        description: Some(description.to_owned()),
        tags: Vec::new(),
        expects: None,
        receiver_target: first_target,
        secrets,
        attributes,
        receivers,
    }
}

fn populate_mixed_vault(vault: &TempVault) {
    // Pure secret entry (no attributes, 1 secret, no receivers).
    vault.write_entry(
        "api-token",
        &make_meta(
            "Standalone API token",
            vec![secret_meta("default")],
            BTreeMap::new(),
            Vec::new(),
        ),
    );

    // Composite secret entry (no attributes, 2 secrets, 2 receivers).
    vault.write_entry(
        "ci-runners",
        &make_meta(
            "Shared CI runner credentials",
            vec![secret_meta("api-key"), secret_meta("deploy-token")],
            BTreeMap::new(),
            vec![
                receiver_meta(
                    "host-eu",
                    "ssh host-eu deploy",
                    SecretBinding::Keys(vec!["api-key".to_owned()]),
                ),
                receiver_meta(
                    "host-us",
                    "ssh host-us deploy",
                    SecretBinding::All,
                ),
            ],
        ),
    );

    // Pure login entry with both service and login attributes.
    let mut both_attrs = BTreeMap::new();
    both_attrs.insert(ATTR_SERVICE.to_owned(), "git.example.test".to_owned());
    both_attrs.insert(ATTR_LOGIN.to_owned(), "alice-work".to_owned());
    vault.write_entry(
        "github-work",
        &make_meta(
            "Work repository account",
            vec![secret_meta("password")],
            both_attrs,
            Vec::new(),
        ),
    );

    // Login entry with service attribute only.
    let mut service_only = BTreeMap::new();
    service_only.insert(ATTR_SERVICE.to_owned(), "docs.example.test".to_owned());
    vault.write_entry(
        "docs-portal",
        &make_meta(
            "Internal docs site",
            vec![secret_meta("default")],
            service_only,
            Vec::new(),
        ),
    );

    // Login entry with login attribute only.
    let mut login_only = BTreeMap::new();
    login_only.insert(ATTR_LOGIN.to_owned(), "ops-admin".to_owned());
    vault.write_entry(
        "console-login",
        &make_meta(
            "Console operator account",
            vec![secret_meta("default")],
            login_only,
            Vec::new(),
        ),
    );

    // Hybrid CLI entry: has service/login attributes AND a receiver.
    let mut hybrid_attrs = BTreeMap::new();
    hybrid_attrs.insert(ATTR_SERVICE.to_owned(), "cli.example.test".to_owned());
    hybrid_attrs.insert(ATTR_LOGIN.to_owned(), "svc-user".to_owned());
    vault.write_entry(
        "hybrid-cli",
        &make_meta(
            "CLI account with delivery receiver",
            vec![secret_meta("default")],
            hybrid_attrs,
            vec![receiver_meta(
                "deploy-bot",
                "deploy-bot login",
                SecretBinding::Keys(vec!["default".to_owned()]),
            )],
        ),
    );
}

#[derive(Default)]
struct CapturedFrame {
    items: Vec<(String, Rect)>,
}

impl CapturedFrame {
    fn contains_text(&self, needle: &str) -> bool {
        self.items.iter().any(|(text, _)| text.contains(needle))
    }

    fn count_text(&self, exact: &str) -> usize {
        self.items
            .iter()
            .filter(|(text, _)| text.trim() == exact)
            .count()
    }

    fn find_rect(&self, needle: &str) -> Option<Rect> {
        self.items
            .iter()
            .find(|(text, _)| text.contains(needle))
            .map(|(_, rect)| *rect)
    }
}

fn collect_text_items(shapes: &[ClippedShape], out: &mut Vec<(String, Rect)>) {
    fn recurse(shape: &Shape, out: &mut Vec<(String, Rect)>) {
        match shape {
            Shape::Vec(children) => {
                for child in children {
                    recurse(child, out);
                }
            }
            Shape::Text(text_shape) => {
                let text = text_shape.galley.job.text.clone();
                if !text.is_empty() {
                    out.push((text, text_shape.visual_bounding_rect()));
                }
            }
            _ => {}
        }
    }
    for ClippedShape { shape, .. } in shapes {
        recurse(shape, out);
    }
}

fn run_home_frame(
    ctx: &Context,
    state: &mut VaultUiState,
    home_state: &mut HomeListState,
    outer: &OuterLayerStatus,
    extra_events: Vec<Event>,
) -> CapturedFrame {
    let size = Vec2::new(1280.0, 884.0);
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    let p: Palette = apply_kit_theme(ctx, ThemePreference::Light);
    let mut focus_armed = false;

    let input = RawInput {
        screen_rect: Some(screen),
        events: extra_events,
        ..Default::default()
    };
    let output = ctx.run(input, |ctx| {
        render_home_screen(ctx, state, home_state, &p, outer, &mut focus_armed);
    });

    let mut frame = CapturedFrame::default();
    collect_text_items(&output.shapes, &mut frame.items);
    frame
}

fn click_point(
    ctx: &Context,
    state: &mut VaultUiState,
    home_state: &mut HomeListState,
    outer: &OuterLayerStatus,
    pos: Pos2,
) -> CapturedFrame {
    let press = vec![
        Event::PointerMoved(pos),
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        },
    ];
    let _ = run_home_frame(ctx, state, home_state, outer, press);
    let release = vec![Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    }];
    let _ = run_home_frame(ctx, state, home_state, outer, release);
    run_home_frame(ctx, state, home_state, outer, Vec::new())
}

fn run_inspector_frame(ctx: &Context, state: &mut VaultUiState) -> CapturedFrame {
    let size = Vec2::new(1280.0, 884.0);
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    let p: Palette = apply_kit_theme(ctx, ThemePreference::Light);
    let mut focus_armed = false;
    let now = Instant::now();

    for _ in 0..2 {
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let _ = render_entry_inspector(ctx, state, &p, now, &mut focus_armed);
            },
        );
    }

    let output = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |ctx| {
            let _ = render_entry_inspector(ctx, state, &p, now, &mut focus_armed);
        },
    );

    let mut frame = CapturedFrame::default();
    collect_text_items(&output.shapes, &mut frame.items);
    frame
}

#[test]
fn header_bar_includes_add_unlock_all_and_settings() {
    let vault = TempVault::new("header");
    populate_mixed_vault(&vault);
    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault state");
    let mut home_state = HomeListState::new();
    let outer = ready_outer();
    let ctx = Context::default();

    let _ = run_home_frame(&ctx, &mut state, &mut home_state, &outer, Vec::new());
    let snap = run_home_frame(&ctx, &mut state, &mut home_state, &outer, Vec::new());

    assert!(snap.contains_text("Add"), "header must render Add action");
    assert!(
        snap.contains_text("Unlock all"),
        "header must render Unlock all action"
    );
    assert!(
        snap.contains_text("Settings"),
        "header must render Settings action"
    );
}

#[test]
fn two_tabs_route_entries_by_service_or_login_attribute() {
    let vault = TempVault::new("tabs");
    populate_mixed_vault(&vault);
    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault state");
    let mut home_state = HomeListState::new();
    let outer = ready_outer();
    let ctx = Context::default();

    // Settle initial frame on default Secrets tab.
    let _ = run_home_frame(&ctx, &mut state, &mut home_state, &outer, Vec::new());
    let secrets_snap = run_home_frame(&ctx, &mut state, &mut home_state, &outer, Vec::new());

    assert!(
        secrets_snap.contains_text("Secrets"),
        "home screen must render Secrets tab"
    );
    assert!(
        secrets_snap.contains_text("Logins"),
        "home screen must render Logins tab"
    );

    // Secrets tab lists only entries without service/login attributes.
    assert!(secrets_snap.contains_text("api-token"));
    assert!(secrets_snap.contains_text("ci-runners"));
    assert!(
        !secrets_snap.contains_text("github-work"),
        "entry with service and login must not appear in Secrets tab"
    );
    assert!(
        !secrets_snap.contains_text("docs-portal"),
        "entry with service only must not appear in Secrets tab"
    );
    assert!(
        !secrets_snap.contains_text("console-login"),
        "entry with login only must not appear in Secrets tab"
    );
    assert!(
        !secrets_snap.contains_text("hybrid-cli"),
        "hybrid CLI entry with service/login must route to Logins tab"
    );

    // Click Logins tab and verify routing.
    let logins_tab_rect = secrets_snap
        .find_rect("Logins")
        .expect("Logins tab rect must exist");
    let logins_snap = click_point(
        &ctx,
        &mut state,
        &mut home_state,
        &outer,
        logins_tab_rect.center(),
    );

    assert!(logins_snap.contains_text("github-work"));
    assert!(logins_snap.contains_text("docs-portal"));
    assert!(logins_snap.contains_text("console-login"));
    assert!(logins_snap.contains_text("hybrid-cli"));
    assert!(
        !logins_snap.contains_text("api-token"),
        "pure secret must not appear in Logins tab"
    );
    assert!(
        !logins_snap.contains_text("ci-runners"),
        "composite secret must not appear in Logins tab"
    );
}

#[test]
fn global_search_filters_across_both_tabs_regardless_of_active_tab() {
    let vault = TempVault::new("search");
    populate_mixed_vault(&vault);
    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault state");
    let mut home_state = HomeListState::new();
    let outer = ready_outer();
    let ctx = Context::default();

    // Start on Secrets tab and search for a Logins entry.
    state.search_text = "github-work".to_owned();
    let _ = run_home_frame(&ctx, &mut state, &mut home_state, &outer, Vec::new());
    let from_secrets = run_home_frame(&ctx, &mut state, &mut home_state, &outer, Vec::new());

    assert!(
        from_secrets.contains_text("github-work"),
        "global search on Secrets tab must match Logins entries"
    );
    assert!(!from_secrets.contains_text("ci-runners"));

    // Switch to Logins tab and search for a Secrets entry.
    state.search_text.clear();
    let _ = run_home_frame(&ctx, &mut state, &mut home_state, &outer, Vec::new());
    let cleared = run_home_frame(&ctx, &mut state, &mut home_state, &outer, Vec::new());
    let logins_tab_rect = cleared
        .find_rect("Logins")
        .expect("Logins tab rect must exist");
    let _ = click_point(
        &ctx,
        &mut state,
        &mut home_state,
        &outer,
        logins_tab_rect.center(),
    );

    state.search_text = "ci-runners".to_owned();
    let _ = run_home_frame(&ctx, &mut state, &mut home_state, &outer, Vec::new());
    let from_logins = run_home_frame(&ctx, &mut state, &mut home_state, &outer, Vec::new());

    assert!(
        from_logins.contains_text("ci-runners"),
        "global search on Logins tab must match Secrets entries"
    );
    assert!(!from_logins.contains_text("github-work"));
}

#[test]
fn pure_login_inspector_shows_service_login_password_without_receiver_clutter() {
    let vault = TempVault::new("login-inspector");
    populate_mixed_vault(&vault);
    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault state");
    state.select_entry(Some("github-work".to_owned()));
    state.inspector_open = true;

    let ctx = Context::default();
    let snap = run_inspector_frame(&ctx, &mut state);

    assert!(
        snap.contains_text("Site / Service"),
        "Logins inspector must render Site / Service label"
    );
    assert!(
        snap.contains_text("git.example.test"),
        "Logins inspector must render visible service attribute value"
    );
    assert!(
        snap.contains_text("Login / Email"),
        "Logins inspector must render Login / Email label"
    );
    assert!(
        snap.contains_text("alice-work"),
        "Logins inspector must render visible login attribute value"
    );
    assert!(
        snap.count_text("Copy") >= 2,
        "Logins inspector must render Copy actions for service and login"
    );
    assert!(
        snap.contains_text("Password"),
        "Logins inspector must render masked Password action"
    );
    assert!(
        !snap.contains_text("Receivers"),
        "pure Login inspector must omit receiver/CLI clutter"
    );
}

#[test]
fn hybrid_cli_login_inspector_still_renders_receivers_section() {
    let vault = TempVault::new("hybrid-inspector");
    populate_mixed_vault(&vault);
    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault state");
    state.select_entry(Some("hybrid-cli".to_owned()));
    state.inspector_open = true;

    let ctx = Context::default();
    let snap = run_inspector_frame(&ctx, &mut state);

    assert!(snap.contains_text("cli.example.test"));
    assert!(snap.contains_text("svc-user"));
    assert!(
        snap.contains_text("Receivers"),
        "hybrid CLI login entry must still render Receivers section"
    );
    assert!(snap.contains_text("deploy-bot"));
    assert!(snap.contains_text("Deliver"));
}

#[test]
fn composite_secrets_inspector_renders_keys_unlock_all_and_deliver_rows() {
    let vault = TempVault::new("composite-inspector");
    populate_mixed_vault(&vault);
    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault state");
    state.select_entry(Some("ci-runners".to_owned()));
    state.inspector_open = true;

    let ctx = Context::default();
    let snap = run_inspector_frame(&ctx, &mut state);

    assert!(
        snap.contains_text("api-key"),
        "composite inspector must render SecretItem key api-key"
    );
    assert!(
        snap.contains_text("deploy-token"),
        "composite inspector must render SecretItem key deploy-token"
    );
    assert!(
        snap.contains_text("Unlock all"),
        "composite inspector must render per-entity Unlock all action"
    );
    assert!(snap.contains_text("host-eu"));
    assert!(snap.contains_text("host-us"));
    assert!(
        snap.count_text("Deliver") >= 2,
        "composite inspector must render Deliver action for each receiver row"
    );
}
