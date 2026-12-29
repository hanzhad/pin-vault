use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Once};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use pin_vault_core::delivery::{DeliveryEvent, DeliveryOptions};
use pin_vault_core::meta::{
    DeliveryPayloadMode, EntryFormat, EntryMetadata, ReceiverMetadata, SecretBinding,
    SecretMetadata, ATTR_LOGIN, ATTR_SERVICE, DEFAULT_SECRET_KEY,
};
use pin_vault_core::model::{DecryptedRecord, ReceiverSpec, SecretItem};
use pin_vault_core::storage::{encrypt_and_store_record, ensure_vault_dir};
use pin_vault_core::{CoreError, OuterLayer, PinBuffer, SecretBytes};
use pin_vault_gui::state::VaultUiState;
use pin_vault_gui::worker::{
    spawn_reveal_entry, spawn_unlock_entries, CapturedOutputBuffer, UnlockEntryStatus,
    UnlockRequest, WorkerHandle, WorkerResult, WorkerUpdate,
};
use zeroize::Zeroizing;

static INIT_FAST_KDF: Once = Once::new();
static NEXT_VAULT_ID: AtomicU64 = AtomicU64::new(1);

struct PassThroughOuter;

impl OuterLayer for PassThroughOuter {
    fn wrap(&self, data: &[u8]) -> Result<Vec<u8>, CoreError> {
        Ok(data.to_vec())
    }

    fn unwrap(&self, data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
        Ok(Zeroizing::new(data.to_vec()))
    }

    fn layer_name(&self) -> &'static str {
        "pass-through"
    }
}

struct TempVault {
    dir: PathBuf,
}

impl TempVault {
    fn new(label: &str) -> Self {
        ensure_fast_kdf();
        let id = NEXT_VAULT_ID.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "pv-v3-gui-{label}-{}-{id}-{nanos}",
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

fn ensure_fast_kdf() {
    INIT_FAST_KDF.call_once(|| {
        std::env::set_var("PIN_VAULT_TEST_KDF", "fast");
    });
}

fn echo_stdin_argv() -> Vec<String> {
    #[cfg(windows)]
    {
        vec![
            r"C:\Windows\System32\cmd.exe".to_owned(),
            "/c".to_owned(),
            "more".to_owned(),
        ]
    }
    #[cfg(not(windows))]
    {
        vec!["/bin/sh".to_owned(), "-c".to_owned(), "cat".to_owned()]
    }
}

fn collect_updates(handle: &mut WorkerHandle) -> (Vec<WorkerUpdate>, WorkerResult) {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut updates = Vec::new();
    while Instant::now() < deadline {
        for upd in handle.poll() {
            if let WorkerUpdate::Finished(res) = upd {
                return (updates, res);
            }
            updates.push(upd);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("worker timed out before finishing");
}

fn store_v3_login_entry(dir: &Path, name: &str, pin: &str, password: &str) {
    let pin_buf = PinBuffer::from_string(pin.to_owned());
    let record = DecryptedRecord {
        format: EntryFormat::PinVault4,
        secrets: vec![SecretItem {
            key: DEFAULT_SECRET_KEY.to_owned(),
            value: SecretBytes::new(password.as_bytes().to_vec()).unwrap(),
            note: Zeroizing::new("login-note".to_owned()),
        }],
        receivers: Vec::new(),
        note: Zeroizing::new("login-entry-note".to_owned()),
    };

    let mut attributes = BTreeMap::new();
    attributes.insert(ATTR_LOGIN.to_owned(), "alice-account".to_owned());
    attributes.insert(ATTR_SERVICE.to_owned(), "portal.example.invalid".to_owned());

    let meta = EntryMetadata {
        schema: 3,
        format: Some(EntryFormat::PinVault4.as_str().to_owned()),
        receiver_present: Some(false),
        receiver_command: None,
        kind: Some("password".to_owned()),
        description: Some("Portal login".to_owned()),
        tags: vec!["login".to_owned()],
        expects: None,
        receiver_target: None,
        secrets: vec![SecretMetadata {
            key: DEFAULT_SECRET_KEY.to_owned(),
            kind: None,
            description: None,
            tags: Vec::new(),
            expects: None,
            attributes: BTreeMap::new(),
        }],
        attributes,
        receivers: Vec::new(),
    };

    encrypt_and_store_record(dir, name, &pin_buf, &record, &meta, &PassThroughOuter).unwrap();
}

fn store_v3_composite_entry(
    dir: &Path,
    name: &str,
    pin: &str,
    unbound_secret: &str,
    bound_secret: &str,
) {
    let pin_buf = PinBuffer::from_string(pin.to_owned());
    let argv = echo_stdin_argv();
    let command = argv.join(" ");
    let record = DecryptedRecord {
        format: EntryFormat::PinVault4,
        secrets: vec![
            SecretItem {
                key: "primary".to_owned(),
                value: SecretBytes::new(unbound_secret.as_bytes().to_vec()).unwrap(),
                note: Zeroizing::new(String::new()),
            },
            SecretItem {
                key: "api_token".to_owned(),
                value: SecretBytes::new(bound_secret.as_bytes().to_vec()).unwrap(),
                note: Zeroizing::new(String::new()),
            },
        ],
        receivers: vec![ReceiverSpec {
            target: "ci-runner".to_owned(),
            argv,
            tags: vec!["ci".to_owned()],
            binding: SecretBinding::Keys(vec!["api_token".to_owned()]),
            payload_mode: DeliveryPayloadMode::Raw,
        }],
        note: Zeroizing::new("composite-entry-note".to_owned()),
    };

    let meta = EntryMetadata {
        schema: 3,
        format: Some(EntryFormat::PinVault4.as_str().to_owned()),
        receiver_present: Some(true),
        receiver_command: Some(command.clone()),
        kind: Some("token".to_owned()),
        description: Some("Composite test entry".to_owned()),
        tags: vec!["ci".to_owned()],
        expects: None,
        receiver_target: Some("ci-runner".to_owned()),
        secrets: vec![
            SecretMetadata {
                key: "primary".to_owned(),
                kind: Some("token".to_owned()),
                description: Some("Primary secret".to_owned()),
                tags: Vec::new(),
                expects: None,
                attributes: BTreeMap::new(),
            },
            SecretMetadata {
                key: "api_token".to_owned(),
                kind: Some("api-key".to_owned()),
                description: Some("API token".to_owned()),
                tags: Vec::new(),
                expects: None,
                attributes: BTreeMap::new(),
            },
        ],
        attributes: BTreeMap::new(),
        receivers: vec![ReceiverMetadata {
            target: "ci-runner".to_owned(),
            command,
            tags: vec!["ci".to_owned()],
            binding: SecretBinding::Keys(vec!["api_token".to_owned()]),
            payload_mode: DeliveryPayloadMode::Raw,
        }],
    };

    encrypt_and_store_record(dir, name, &pin_buf, &record, &meta, &PassThroughOuter).unwrap();
}

#[test]
fn reveal_v3_login_entry_via_worker_and_state_populates_viewed_secret() {
    let vault = TempVault::new("reveal-v3-login");
    let entry_name = "portal-login";
    let pin = "correct-pin-42";
    let password = "v3-login-password-551";

    store_v3_login_entry(vault.path(), entry_name, pin, password);

    let outer: Arc<dyn OuterLayer> = Arc::new(PassThroughOuter);
    let mut handle = spawn_reveal_entry(
        vault.path().to_path_buf(),
        entry_name.to_owned(),
        PinBuffer::from_string(pin.to_owned()),
        Arc::clone(&outer),
        None,
    );
    let (_, result) = collect_updates(&mut handle);
    assert!(
        matches!(result, WorkerResult::Reveal(Ok(_))),
        "expected Reveal(Ok) for v3 Login entry, got {result:?}"
    );

    let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    state.selected_entry = Some(entry_name.to_owned());
    state.open_view_secret_prompt();
    if let pin_vault_gui::state::ActiveDialog::ViewSecretPrompt {
        pin: ref mut pin_field,
        ..
    } = state.active_dialog
    {
        pin_field.push_str(pin);
    } else {
        panic!("expected ViewSecretPrompt dialog");
    }

    let now = Instant::now();
    state
        .submit_view_secret_prompt(outer.as_ref(), now)
        .expect("submit_view_secret_prompt must decrypt v3 Login entry");
    let viewed = state
        .viewed_secret
        .as_ref()
        .expect("viewed_secret must be populated for v3 Login entry");
    assert_eq!(viewed.entry_name, entry_name);
    assert_eq!(
        viewed.secret_utf8.as_ref().map(|s| s.as_str()),
        Some(password)
    );
}

#[test]
fn reveal_v3_composite_entry_succeeds_and_populates_viewed_secret() {
    let vault = TempVault::new("reveal-v3-composite");
    let entry_name = "ci-composite";
    let pin = "correct-pin-42";
    let primary_secret = "primary-secret-value-111";
    let api_token = "api-token-value-222";

    store_v3_composite_entry(vault.path(), entry_name, pin, primary_secret, api_token);

    let outer: Arc<dyn OuterLayer> = Arc::new(PassThroughOuter);
    let mut handle = spawn_reveal_entry(
        vault.path().to_path_buf(),
        entry_name.to_owned(),
        PinBuffer::from_string(pin.to_owned()),
        Arc::clone(&outer),
        None,
    );
    let (_, result) = collect_updates(&mut handle);
    assert!(
        matches!(result, WorkerResult::Reveal(Ok(_))),
        "expected Reveal(Ok) for v3 composite entry, got {result:?}"
    );

    let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    state.selected_entry = Some(entry_name.to_owned());
    state.open_view_secret_prompt();
    if let pin_vault_gui::state::ActiveDialog::ViewSecretPrompt {
        pin: ref mut pin_field,
        ..
    } = state.active_dialog
    {
        pin_field.push_str(pin);
    } else {
        panic!("expected ViewSecretPrompt dialog");
    }

    state
        .submit_view_secret_prompt(outer.as_ref(), Instant::now())
        .expect("submit_view_secret_prompt must decrypt v3 composite entry");
    let viewed = state
        .viewed_secret
        .as_ref()
        .expect("viewed_secret must be populated for v3 composite entry");
    assert_eq!(viewed.entry_name, entry_name);
    assert_eq!(
        viewed.secret_utf8.as_ref().map(|s| s.as_str()),
        Some(primary_secret)
    );
}

#[test]
fn unlock_v3_login_entry_with_no_receivers_returns_skipped() {
    let vault = TempVault::new("unlock-v3-login");
    let entry_name = "portal-login";
    let pin = "correct-pin-42";

    store_v3_login_entry(vault.path(), entry_name, pin, "v3-login-password-663");

    let outer: Arc<dyn OuterLayer> = Arc::new(PassThroughOuter);
    let mut handle = spawn_unlock_entries(
        UnlockRequest {
            vault_dir: vault.path().to_path_buf(),
            entry_names: vec![entry_name.to_owned()],
            pin: PinBuffer::from_string(pin.to_owned()),
            targets: Vec::new(),
            tags: Vec::new(),
            options: DeliveryOptions::gui(),
        },
        outer,
        None,
    );
    let (_, result) = collect_updates(&mut handle);
    match result {
        WorkerResult::Unlock(Ok(batch)) => {
            assert_eq!(batch.outcomes.len(), 1);
            assert_eq!(batch.outcomes[0].entry, entry_name);
            assert_eq!(batch.outcomes[0].status, UnlockEntryStatus::Skipped);
        }
        other => panic!("expected Unlock(Ok(Skipped)) for v3 Login entry, got {other:?}"),
    }
}

#[test]
fn unlock_v3_composite_entry_delivers_bound_secret_without_auth_failed() {
    let vault = TempVault::new("unlock-v3-composite");
    let entry_name = "ci-composite";
    let pin = "correct-pin-42";
    let unbound_secret = "unbound-primary-secret-333";
    let bound_secret = "bound-api-token-444";

    store_v3_composite_entry(vault.path(), entry_name, pin, unbound_secret, bound_secret);

    let outer: Arc<dyn OuterLayer> = Arc::new(PassThroughOuter);
    let mut handle = spawn_unlock_entries(
        UnlockRequest {
            vault_dir: vault.path().to_path_buf(),
            entry_names: vec![entry_name.to_owned()],
            pin: PinBuffer::from_string(pin.to_owned()),
            targets: Vec::new(),
            tags: Vec::new(),
            options: DeliveryOptions::gui(),
        },
        outer,
        None,
    );
    let (updates, result) = collect_updates(&mut handle);

    let mut output_buf = CapturedOutputBuffer::new();
    for upd in &updates {
        if let WorkerUpdate::Delivery(DeliveryEvent::Output(chunk)) = upd {
            output_buf.push_chunk(chunk);
        }
    }
    let captured = output_buf.to_copy_text();

    match result {
        WorkerResult::Unlock(Ok(batch)) => {
            assert_eq!(batch.outcomes.len(), 1);
            assert_eq!(batch.outcomes[0].entry, entry_name);
            assert_eq!(batch.outcomes[0].status, UnlockEntryStatus::Delivered);
            assert!(
                captured.contains(bound_secret),
                "expected bound secret in delivered output, got: {}",
                captured.as_str()
            );
            assert!(
                !captured.contains(unbound_secret),
                "unbound secret must not be delivered, got: {}",
                captured.as_str()
            );
        }
        other => panic!("expected Unlock(Ok(Delivered)) for v3 composite entry, got {other:?}"),
    }
}
