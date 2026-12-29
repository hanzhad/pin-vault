//! Acceptance tests for multi-credential login groups in `pin-vault-gui`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use egui::epaint::ClippedShape;
use egui::{Context, Pos2, RawInput, Rect, Shape, Vec2};
use pin_vault_core::memory::{PinBuffer, SecretBytes};
use pin_vault_core::meta::{
    EntryFormat, EntryMetadata, MetaStore, SecretMetadata, ATTR_LOGIN, ATTR_SERVICE,
    DEFAULT_SECRET_KEY,
};
use pin_vault_core::model::{DecryptedRecord, SecretItem};
use pin_vault_core::storage::{decrypt_entry_record, encrypt_and_store_record};
use pin_vault_core::{CoreError, OuterLayer};
use pin_vault_gui::errors::OuterLayerStatus;
use pin_vault_gui::kit::primitives::recorded_a11y_controls;
use pin_vault_gui::kit::tokens::{apply_kit_theme, Palette, ThemePreference};
use pin_vault_gui::screens::home::{render_home_screen, HomeListState, MasterFilter};
use pin_vault_gui::screens::inspector::render_entry_inspector;
use pin_vault_gui::state::{
    ActiveDialog, AddEntryMode, DialogStep, HomeTab, LoginCredDraft, SecretDraft, VaultUiState,
};
use zeroize::Zeroizing;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct NoopOuterLayer;

impl OuterLayer for NoopOuterLayer {
    fn wrap(&self, plaintext: &[u8]) -> Result<Vec<u8>, CoreError> {
        Ok(plaintext.to_vec())
    }

    fn unwrap(&self, wrapped: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
        Ok(Zeroizing::new(wrapped.to_vec()))
    }

    fn layer_name(&self) -> &'static str {
        "test-noop"
    }
}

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
            "pv-login-groups-{label}-{}-{nanos}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp vault dir");
        Self { dir }
    }

    fn path(&self) -> &Path {
        &self.dir
    }

    fn write_meta_entry(&self, name: &str, meta: &EntryMetadata) {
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

fn secret_meta_with_attrs(key: &str, service: Option<&str>, login: Option<&str>) -> SecretMetadata {
    let mut attributes = BTreeMap::new();
    if let Some(svc) = service {
        attributes.insert(ATTR_SERVICE.to_owned(), svc.to_owned());
    }
    if let Some(lgn) = login {
        attributes.insert(ATTR_LOGIN.to_owned(), lgn.to_owned());
    }
    SecretMetadata {
        key: key.to_owned(),
        kind: None,
        description: None,
        tags: Vec::new(),
        expects: None,
        attributes,
    }
}

fn make_meta(
    description: &str,
    secrets: Vec<SecretMetadata>,
    root_attributes: BTreeMap<String, String>,
) -> EntryMetadata {
    EntryMetadata {
        schema: 3,
        format: Some("pin-vault4".to_owned()),
        receiver_present: Some(false),
        receiver_command: None,
        kind: None,
        description: Some(description.to_owned()),
        tags: Vec::new(),
        expects: None,
        receiver_target: None,
        secrets,
        attributes: root_attributes,
        receivers: Vec::new(),
    }
}

fn seed_encrypted_entry(
    vault_dir: &Path,
    name: &str,
    pin_str: &str,
    secrets: Vec<(&str, &str)>,
    meta: EntryMetadata,
) {
    let outer = NoopOuterLayer;
    let pin = PinBuffer::new(pin_str.as_bytes().to_vec());
    let record = DecryptedRecord {
        format: EntryFormat::PinVault4,
        secrets: secrets
            .into_iter()
            .map(|(k, v)| SecretItem {
                key: k.to_owned(),
                value: SecretBytes::new(v.as_bytes().to_vec()).expect("valid secret bytes"),
                note: Zeroizing::new(String::new()),
            })
            .collect(),
        receivers: Vec::new(),
        note: Zeroizing::new(String::new()),
    };
    encrypt_and_store_record(vault_dir, name, &pin, &record, &meta, &outer)
        .expect("seed encrypted entry");
}

#[derive(Default)]
struct CapturedFrame {
    items: Vec<(String, Rect)>,
}

impl CapturedFrame {
    fn contains_text(&self, needle: &str) -> bool {
        self.items.iter().any(|(text, _)| text.contains(needle))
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
) -> CapturedFrame {
    let size = Vec2::new(1280.0, 884.0);
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    let p: Palette = apply_kit_theme(ctx, ThemePreference::Light);
    let mut focus_armed = false;

    for _ in 0..2 {
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                render_home_screen(ctx, state, home_state, &p, outer, &mut focus_armed);
            },
        );
    }

    let output = ctx.run(
        RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |ctx| {
            render_home_screen(ctx, state, home_state, &p, outer, &mut focus_armed);
        },
    );

    let mut frame = CapturedFrame::default();
    collect_text_items(&output.shapes, &mut frame.items);
    frame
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
fn draft_structs_expose_expected_fields_and_defaults() {
    let secret = SecretDraft::default();
    assert!(secret.key.is_empty());
    assert!(secret.service.is_empty());
    assert!(secret.login.is_empty());
    assert!(secret.value.is_empty());
    assert!(!secret.revealed);

    let cred = LoginCredDraft::default();
    assert_eq!(cred.original_key, None);
    assert!(cred.key.is_empty());
    assert!(cred.service.is_empty());
    assert!(cred.login.is_empty());
    assert!(cred.new_password.is_empty());
    assert!(!cred.revealed);
}

#[test]
fn is_login_entry_and_search_match_per_secret_attributes() {
    let vault = TempVault::new("route-search");

    // Legacy single login with root attributes only.
    let mut root_attrs = BTreeMap::new();
    root_attrs.insert(ATTR_SERVICE.to_owned(), "legacy.example.test".to_owned());
    root_attrs.insert(ATTR_LOGIN.to_owned(), "legacy@example.test".to_owned());
    vault.write_meta_entry(
        "legacy-login",
        &make_meta(
            "Legacy account",
            vec![secret_meta_with_attrs(DEFAULT_SECRET_KEY, None, None)],
            root_attrs,
        ),
    );

    // Multi-credential login group with per-secret attributes only.
    vault.write_meta_entry(
        "cloud-group",
        &make_meta(
            "Cloud accounts",
            vec![
                secret_meta_with_attrs("prod", Some("prod.example.test"), Some("ops-prod@example.test")),
                secret_meta_with_attrs("billing", Some("billing.example.com"), Some("finance-bot@example.com")),
            ],
            BTreeMap::new(),
        ),
    );

    // Single per-secret service-only login entry.
    vault.write_meta_entry(
        "service-only",
        &make_meta(
            "Portal site",
            vec![secret_meta_with_attrs("main", Some("portal.example.test"), None)],
            BTreeMap::new(),
        ),
    );

    // Single per-secret login-only entry.
    vault.write_meta_entry(
        "login-only",
        &make_meta(
            "Console operator",
            vec![secret_meta_with_attrs("main", None, Some("operator@example.test"))],
            BTreeMap::new(),
        ),
    );

    // Plain secret entry without login or service attributes.
    vault.write_meta_entry(
        "plain-secret",
        &make_meta(
            "Standalone value",
            vec![secret_meta_with_attrs(DEFAULT_SECRET_KEY, None, None)],
            BTreeMap::new(),
        ),
    );

    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault state");
    assert!(state.is_login_entry("legacy-login"));
    assert!(state.is_login_entry("cloud-group"));
    assert!(state.is_login_entry("service-only"));
    assert!(state.is_login_entry("login-only"));
    assert!(!state.is_login_entry("plain-secret"));

    let (secrets_count, logins_count) = state.tab_counts();
    assert_eq!(secrets_count, 1);
    assert_eq!(logins_count, 4);

    // Search matches second credential's service attribute.
    state.search_text = "billing.example.com".to_owned();
    let by_service: Vec<&str> = state
        .filtered_entries()
        .into_iter()
        .map(|e| e.name.as_str())
        .collect();
    assert_eq!(by_service, vec!["cloud-group"]);

    // Search matches second credential's login attribute.
    state.search_text = "finance-bot@example.com".to_owned();
    let by_login: Vec<&str> = state
        .filtered_entries()
        .into_iter()
        .map(|e| e.name.as_str())
        .collect();
    assert_eq!(by_login, vec!["cloud-group"]);
}

#[test]
fn home_subtitle_shows_count_for_login_group_and_preserves_single_login() {
    let vault = TempVault::new("home-subtitles");

    // Multi-credential login group (3 credentials).
    vault.write_meta_entry(
        "team-logins",
        &make_meta(
            "Team logins",
            vec![
                secret_meta_with_attrs("primary", Some("one.example.test"), Some("u1@example.test")),
                secret_meta_with_attrs("secondary", Some("two.example.test"), Some("u2@example.test")),
                secret_meta_with_attrs("audit", Some("three.example.test"), Some("u3@example.test")),
            ],
            BTreeMap::new(),
        ),
    );

    // Single-credential login using per-secret login attribute.
    vault.write_meta_entry(
        "solo-per-secret",
        &make_meta(
            "Solo account",
            vec![secret_meta_with_attrs("web", Some("solo.example.test"), Some("solo@example.test"))],
            BTreeMap::new(),
        ),
    );

    // Single-credential legacy login using root login attribute.
    let mut legacy_attrs = BTreeMap::new();
    legacy_attrs.insert(ATTR_SERVICE.to_owned(), "old.example.com".to_owned());
    legacy_attrs.insert(ATTR_LOGIN.to_owned(), "legacy-user@example.com".to_owned());
    vault.write_meta_entry(
        "solo-legacy",
        &make_meta(
            "Legacy account",
            vec![secret_meta_with_attrs(DEFAULT_SECRET_KEY, None, None)],
            legacy_attrs,
        ),
    );

    // Single-credential login with service attribute only.
    vault.write_meta_entry(
        "solo-service-only",
        &make_meta(
            "Service only",
            vec![secret_meta_with_attrs("web", Some("svc-only.example.test"), None)],
            BTreeMap::new(),
        ),
    );

    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault state");
    let mut home_state = HomeListState::new();
    home_state.master_filter = MasterFilter::Logins;
    let outer = ready_outer();
    let ctx = Context::default();

    let frame = run_home_frame(&ctx, &mut state, &mut home_state, &outer);
    assert!(
        frame.contains_text("3 logins"),
        "expected '3 logins' subtitle for multi-credential login group"
    );
    assert!(
        frame.contains_text("solo@example.test"),
        "expected per-secret login subtitle for single-credential login"
    );
    assert!(
        frame.contains_text("legacy-user@example.com"),
        "expected root login subtitle fallback for legacy single-credential login"
    );
    assert!(
        frame.contains_text("svc-only.example.test"),
        "expected service subtitle fallback when login attribute is absent"
    );
}

#[test]
fn add_login_group_validates_and_persists_schema3_per_secret_attributes() {
    let vault = TempVault::new("add-group");
    let outer = NoopOuterLayer;
    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault state");
    state.active_tab = HomeTab::Logins;
    state.open_add_dialog();

    // Validation: empty extra password must fail.
    {
        let ActiveDialog::AddEntry(form) = &mut state.active_dialog else {
            panic!("expected AddEntry dialog");
        };
        assert_eq!(form.mode, AddEntryMode::Login);
        form.name = "dev-accounts".to_owned();
        form.secret_key = "primary".to_owned();
        form.service = "auth.example.test".to_owned();
        form.login = "alice@example.test".to_owned();
        form.secret = Zeroizing::new("first-pass-1".to_owned());
        form.extra_secrets.push(SecretDraft {
            key: "admin".to_owned(),
            service: "admin.example.test".to_owned(),
            login: "admin@example.com".to_owned(),
            value: Zeroizing::new(String::new()),
            revealed: false,
        });
    }
    assert!(
        state.advance_add_entry().is_err(),
        "empty password in extra login credential must be rejected"
    );

    // Validation: duplicate key must fail.
    {
        let ActiveDialog::AddEntry(form) = &mut state.active_dialog else {
            panic!("expected AddEntry dialog");
        };
        form.extra_secrets[0].key = "primary".to_owned();
        form.extra_secrets[0].value = Zeroizing::new("second-pass-2".to_owned());
    }
    assert!(
        state.advance_add_entry().is_err(),
        "duplicate credential key must be rejected"
    );

    // Validation: invalid attribute value (control character) must fail.
    {
        let ActiveDialog::AddEntry(form) = &mut state.active_dialog else {
            panic!("expected AddEntry dialog");
        };
        form.extra_secrets[0].key = "admin".to_owned();
        form.extra_secrets[0].service = "bad\nservice".to_owned();
    }
    assert!(
        state.advance_add_entry().is_err(),
        "invalid attribute value containing newline must be rejected"
    );

    // Add a third draft and remove it to verify add/remove flow.
    {
        let ActiveDialog::AddEntry(form) = &mut state.active_dialog else {
            panic!("expected AddEntry dialog");
        };
        form.extra_secrets[0].service = "admin.example.test".to_owned();
        form.extra_secrets.push(SecretDraft {
            key: "temp".to_owned(),
            service: "temp.example.test".to_owned(),
            login: "temp@example.test".to_owned(),
            value: Zeroizing::new("temp-pass-3".to_owned()),
            revealed: false,
        });
        assert_eq!(form.extra_secrets.len(), 2);
        form.remove_extra_secret(1);
        assert_eq!(form.extra_secrets.len(), 1);
    }

    state
        .advance_add_entry()
        .expect("valid multi-credential login group should advance to PIN step");
    {
        let ActiveDialog::AddEntry(form) = &mut state.active_dialog else {
            panic!("expected AddEntry dialog");
        };
        assert_eq!(form.step, DialogStep::Pin);
        form.pin = Zeroizing::new("123456".to_owned());
        form.confirm_pin = Zeroizing::new("123456".to_owned());
    }
    state
        .submit_add_entry(&outer)
        .expect("submit multi-credential login group");

    let meta = MetaStore::read_entry_meta(vault.path(), "dev-accounts")
        .expect("read persisted metadata");
    assert_eq!(meta.schema, 3);
    assert_eq!(meta.secrets.len(), 2);

    let primary = meta
        .secrets
        .iter()
        .find(|s| s.key == "primary")
        .expect("primary secret metadata");
    assert_eq!(
        primary.attributes.get(ATTR_SERVICE).map(String::as_str),
        Some("auth.example.test")
    );
    assert_eq!(
        primary.attributes.get(ATTR_LOGIN).map(String::as_str),
        Some("alice@example.test")
    );

    let admin = meta
        .secrets
        .iter()
        .find(|s| s.key == "admin")
        .expect("admin secret metadata");
    assert_eq!(
        admin.attributes.get(ATTR_SERVICE).map(String::as_str),
        Some("admin.example.test")
    );
    assert_eq!(
        admin.attributes.get(ATTR_LOGIN).map(String::as_str),
        Some("admin@example.com")
    );

    let pin = PinBuffer::new(b"123456".to_vec());
    let decrypted = decrypt_entry_record(vault.path(), "dev-accounts", &pin, &outer)
        .expect("decrypt persisted login group");
    assert_eq!(decrypted.secrets.len(), 2);
    assert_eq!(
        decrypted
            .secrets
            .iter()
            .find(|s| s.key == "primary")
            .map(|s| s.value.as_bytes()),
        Some(b"first-pass-1".as_slice())
    );
    assert_eq!(
        decrypted
            .secrets
            .iter()
            .find(|s| s.key == "admin")
            .map(|s| s.value.as_bytes()),
        Some(b"second-pass-2".as_slice())
    );
}

#[test]
fn update_login_group_edits_adds_removes_and_validates_in_single_submit() {
    let vault = TempVault::new("update-group");
    let outer = NoopOuterLayer;

    // Seed legacy single-login entry to verify backward-compatible loading.
    let mut legacy_root = BTreeMap::new();
    legacy_root.insert(ATTR_SERVICE.to_owned(), "mail.example.test".to_owned());
    legacy_root.insert(ATTR_LOGIN.to_owned(), "old@example.test".to_owned());
    seed_encrypted_entry(
        vault.path(),
        "legacy-mail",
        "654321",
        vec![(DEFAULT_SECRET_KEY, "legacy-pass")],
        make_meta(
            "Legacy mail",
            vec![secret_meta_with_attrs(DEFAULT_SECRET_KEY, None, None)],
            legacy_root,
        ),
    );

    // Seed 2-credential login group.
    seed_encrypted_entry(
        vault.path(),
        "corp-logins",
        "654321",
        vec![("web", "web-old-pass"), ("api", "api-old-pass")],
        make_meta(
            "Corp logins",
            vec![
                secret_meta_with_attrs("web", Some("web.example.test"), Some("web@example.test")),
                secret_meta_with_attrs("api", Some("api.example.test"), Some("api@example.test")),
            ],
            BTreeMap::new(),
        ),
    );

    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault state");

    // Check legacy single-login load into UpdateEntryForm.
    state.select_entry(Some("legacy-mail".to_owned()));
    state.open_update_dialog();
    {
        let ActiveDialog::UpdateEntry(form) = &state.active_dialog else {
            panic!("expected UpdateEntry dialog for legacy login");
        };
        assert!(form.is_login_entry);
        assert_eq!(form.login_creds.len(), 1);
        assert_eq!(form.login_creds[0].original_key.as_deref(), Some(DEFAULT_SECRET_KEY));
        assert_eq!(form.login_creds[0].service, "mail.example.test");
        assert_eq!(form.login_creds[0].login, "old@example.test");
        assert!(form.login_creds[0].new_password.is_empty());
    }
    state.close_dialog();

    // Now edit the 2-credential login group.
    state.select_entry(Some("corp-logins".to_owned()));
    state.open_update_dialog();
    let saved = {
        let ActiveDialog::UpdateEntry(form) = &mut state.active_dialog else {
            panic!("expected UpdateEntry dialog for login group");
        };
        assert!(form.is_login_entry);
        assert_eq!(form.login_creds.len(), 2);
        assert_eq!(form.login_creds[0].original_key.as_deref(), Some("web"));
        assert_eq!(form.login_creds[1].original_key.as_deref(), Some("api"));

        // Reject removing all credentials.
        std::mem::take(&mut form.login_creds)
    };
    assert!(
        state.advance_update_entry().is_err(),
        "update must reject empty login_creds"
    );
    {
        let ActiveDialog::UpdateEntry(form) = &mut state.active_dialog else {
            panic!("expected UpdateEntry dialog to remain open");
        };
        form.login_creds = saved;
    }

    {
        let ActiveDialog::UpdateEntry(form) = &mut state.active_dialog else {
            panic!("expected UpdateEntry dialog");
        };
        // Edit existing 'web' attrs and replace password.
        form.login_creds[0].service = "web-v2.example.test".to_owned();
        form.login_creds[0].login = "web-v2@example.test".to_owned();
        form.login_creds[0].new_password = Zeroizing::new("web-new-pass".to_owned());
        // Remove 'api'.
        form.login_creds.remove(1);
        // Add new credential with empty password -> must fail validation.
        form.login_creds.push(LoginCredDraft {
            original_key: None,
            key: "ops".to_owned(),
            service: "ops.example.test".to_owned(),
            login: "ops@example.com".to_owned(),
            new_password: Zeroizing::new(String::new()),
            revealed: false,
        });
    }
    assert!(
        state.advance_update_entry().is_err(),
        "new login credential with empty password must be rejected"
    );

    {
        let ActiveDialog::UpdateEntry(form) = &mut state.active_dialog else {
            panic!("expected UpdateEntry dialog");
        };
        form.login_creds[1].new_password = Zeroizing::new("ops-pass-1".to_owned());
    }
    state
        .advance_update_entry()
        .expect("valid login group update should advance to PIN step");
    {
        let ActiveDialog::UpdateEntry(form) = &mut state.active_dialog else {
            panic!("expected UpdateEntry dialog");
        };
        form.pin = Zeroizing::new("654321".to_owned());
    }
    state
        .submit_update_entry(&outer)
        .expect("submit login group update");

    let meta = MetaStore::read_entry_meta(vault.path(), "corp-logins")
        .expect("read updated metadata");
    assert_eq!(meta.secrets.len(), 2);
    assert!(meta.secrets.iter().all(|s| s.key != "api"));

    let web = meta.secrets.iter().find(|s| s.key == "web").expect("web meta");
    assert_eq!(
        web.attributes.get(ATTR_SERVICE).map(String::as_str),
        Some("web-v2.example.test")
    );
    assert_eq!(
        web.attributes.get(ATTR_LOGIN).map(String::as_str),
        Some("web-v2@example.test")
    );

    let ops = meta.secrets.iter().find(|s| s.key == "ops").expect("ops meta");
    assert_eq!(
        ops.attributes.get(ATTR_SERVICE).map(String::as_str),
        Some("ops.example.test")
    );
    assert_eq!(
        ops.attributes.get(ATTR_LOGIN).map(String::as_str),
        Some("ops@example.com")
    );

    let pin = PinBuffer::new(b"654321".to_vec());
    let decrypted = decrypt_entry_record(vault.path(), "corp-logins", &pin, &outer)
        .expect("decrypt updated login group");
    assert_eq!(decrypted.secrets.len(), 2);
    assert_eq!(
        decrypted
            .secrets
            .iter()
            .find(|s| s.key == "web")
            .map(|s| s.value.as_bytes()),
        Some(b"web-new-pass".as_slice())
    );
    assert_eq!(
        decrypted
            .secrets
            .iter()
            .find(|s| s.key == "ops")
            .map(|s| s.value.as_bytes()),
        Some(b"ops-pass-1".as_slice())
    );
}

#[test]
fn inspector_renders_login_group_cards_locked_and_unlocked_with_per_key_copy() {
    let vault = TempVault::new("inspector-group");
    let outer = NoopOuterLayer;

    seed_encrypted_entry(
        vault.path(),
        "cloud-suite",
        "246810",
        vec![("work", "work-secret-val"), ("staging", "staging-secret-val")],
        make_meta(
            "Cloud suite logins",
            vec![
                secret_meta_with_attrs("work", Some("work.example.test"), Some("alice@example.test")),
                secret_meta_with_attrs("staging", Some("stage.example.com"), Some("stage@example.com")),
            ],
            BTreeMap::new(),
        ),
    );

    let mut legacy_root = BTreeMap::new();
    legacy_root.insert(ATTR_SERVICE.to_owned(), "legacy-app.example.test".to_owned());
    legacy_root.insert(ATTR_LOGIN.to_owned(), "legacy@example.test".to_owned());
    seed_encrypted_entry(
        vault.path(),
        "legacy-single",
        "246810",
        vec![(DEFAULT_SECRET_KEY, "legacy-secret-val")],
        make_meta(
            "Legacy single login",
            vec![secret_meta_with_attrs(DEFAULT_SECRET_KEY, None, None)],
            legacy_root,
        ),
    );

    let mut state = VaultUiState::load(vault.path().to_path_buf()).expect("load vault state");
    let ctx = Context::default();

    // Multi-credential login group while locked.
    state.select_entry(Some("cloud-suite".to_owned()));
    state.inspector_open = true;
    let locked_frame = run_inspector_frame(&ctx, &mut state);
    assert!(locked_frame.contains_text("work"), "expected 'work' key card");
    assert!(locked_frame.contains_text("staging"), "expected 'staging' key card");
    assert!(locked_frame.contains_text("work.example.test"));
    assert!(locked_frame.contains_text("alice@example.test"));
    assert!(locked_frame.contains_text("stage.example.com"));
    assert!(locked_frame.contains_text("stage@example.com"));
    assert!(!locked_frame.contains_text("work-secret-val"));
    assert!(!locked_frame.contains_text("staging-secret-val"));

    // Unlock once with a single PIN and inspect + copy per key.
    let now = Instant::now();
    state.open_view_secret_prompt();
    if let ActiveDialog::ViewSecretPrompt { pin, .. } = &mut state.active_dialog {
        *pin = Zeroizing::new("246810".to_owned());
    } else {
        panic!("expected ViewSecretPrompt dialog");
    }
    state
        .submit_view_secret_prompt(&outer, now)
        .expect("unlock login group with single PIN");

    let unlocked_frame = run_inspector_frame(&ctx, &mut state);
    assert!(unlocked_frame.contains_text("Password"));
    assert_eq!(
        state.copy_viewed_secret_key("work", now).as_deref(),
        Some("work-secret-val")
    );
    assert_eq!(
        state.copy_viewed_secret_key("staging", now).as_deref(),
        Some("staging-secret-val")
    );

    // Legacy single-login rendering remains unchanged.
    state.select_entry(Some("legacy-single".to_owned()));
    state.inspector_open = true;
    let legacy_frame = run_inspector_frame(&ctx, &mut state);
    assert!(legacy_frame.contains_text("Service"));
    assert!(legacy_frame.contains_text("Login"));
    assert!(legacy_frame.contains_text("legacy-app.example.test"));
    assert!(legacy_frame.contains_text("legacy@example.test"));
    let controls = recorded_a11y_controls(&ctx);
    assert!(
        controls.iter().any(|(name, _)| name == "Copy service"),
        "legacy single login must keep 'Copy service' control"
    );
    assert!(
        controls.iter().any(|(name, _)| name == "Copy login"),
        "legacy single login must keep 'Copy login' control"
    );
}
