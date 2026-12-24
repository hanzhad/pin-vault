use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui;
use pin_vault_core::delivery::{DeliveryEvent, DeliveryOptions, OutputStream};
use pin_vault_core::meta::EntryMetadata;
use pin_vault_core::storage::ensure_vault_dir;
use pin_vault_core::{CoreError, OuterLayer, PinBuffer, ReceiverSpec, SecretBytes};
use pin_vault_gui::kit::primitives::{
    collapsible_output_box, filter_chip, indeterminate_bar, primary_button, status_badge,
    tactile_pin_field, tonal_button, BadgeTone, OutputFilter, OutputLine,
};
use pin_vault_gui::kit::tokens::{apply_kit_theme, ThemePreference};
use pin_vault_gui::worker::{
    spawn_delete_entry, spawn_repin_all, spawn_reveal_entry, spawn_save_entry,
    spawn_unlock_entries, spawn_verify_pin, CapturedOutputBuffer, SaveEntryRequest,
    UnlockEntryStatus, UnlockRequest, WorkerHandle, WorkerResult, WorkerUpdate,
};
use zeroize::Zeroizing;

static NEXT_VAULT_ID: AtomicU64 = AtomicU64::new(1);

struct TempVault {
    dir: PathBuf,
}

impl TempVault {
    fn new(label: &str) -> Self {
        let id = NEXT_VAULT_ID.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "pv-slice2b-{label}-{}-{id}-{nanos}",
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

struct MockOuter;

impl OuterLayer for MockOuter {
    fn wrap(&self, data: &[u8]) -> Result<Vec<u8>, CoreError> {
        Ok(data.to_vec())
    }

    fn unwrap(&self, data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
        Ok(Zeroizing::new(data.to_vec()))
    }

    fn layer_name(&self) -> &'static str {
        "MockOuter"
    }
}

fn collect_updates(handle: &mut WorkerHandle) -> (Vec<WorkerUpdate>, WorkerResult) {
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut updates = Vec::new();
    while Instant::now() < deadline {
        for upd in handle.poll() {
            if let WorkerUpdate::Finished(res) = upd {
                return (updates, res);
            }
            updates.push(upd);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("worker timed out before finishing");
}

fn run_frame(ctx: &egui::Context, mut draw: impl FnMut(&mut egui::Ui)) {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(800.0, 600.0),
        )),
        ..Default::default()
    };
    let _ = ctx.run(input, |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            draw(ui);
        });
    });
}

#[test]
fn m3_widgets_render_cleanly_in_light_and_dark() {
    let ctx = egui::Context::default();
    let mut pin = "123456".to_string();
    let mut show_pin = false;
    let mut filter = OutputFilter::All;
    let mut expanded = true;
    let lines = vec![
        OutputLine {
            label: "api · wsl".to_string(),
            stream: OutputStream::Stdout,
            text: Zeroizing::new("ready".to_string()),
        },
        OutputLine {
            label: "api · wsl".to_string(),
            stream: OutputStream::Stderr,
            text: Zeroizing::new("warn: retry".to_string()),
        },
    ];

    for pref in [ThemePreference::Light, ThemePreference::Dark] {
        let palette = apply_kit_theme(&ctx, pref);
        run_frame(&ctx, |ui| {
            assert!(primary_button(ui, &palette, "Unlock all", true).rect.height() >= 36.0);
            assert!(tonal_button(ui, &palette, "+ Add", true).rect.height() >= 36.0);
            assert!(filter_chip(ui, &palette, "All", true).rect.height() >= 28.0);
            assert!(filter_chip(ui, &palette, "ci", false).rect.height() >= 28.0);
            assert!(status_badge(ui, &palette, "Ready", BadgeTone::Success).rect.width() > 0.0);
            assert!(status_badge(ui, &palette, "Failed", BadgeTone::Error).rect.width() > 0.0);
            let pin_resp = tactile_pin_field(
                ui,
                &palette,
                egui::Id::new("slice2b_pin"),
                &mut pin,
                &mut show_pin,
                "Vault PIN",
                true,
                false,
            );
            assert!(pin_resp.rect.width() > 0.0);
            indeterminate_bar(ui, &palette, false);
            indeterminate_bar(ui, &palette, true);
            let copied = collapsible_output_box(
                ui,
                &palette,
                egui::Id::new("slice2b_output"),
                "Output",
                &lines,
                &mut filter,
                &mut expanded,
            );
            assert!(copied.is_none());
        });
    }
}

fn ok_receiver_argv() -> Vec<String> {
    #[cfg(unix)]
    {
        vec![
            "sh".to_string(),
            "-c".to_string(),
            "cat >/dev/null; printf 'worker-out\\n'; printf 'worker-err\\n' >&2".to_string(),
        ]
    }
    #[cfg(windows)]
    {
        vec![
            "cmd".to_string(),
            "/C".to_string(),
            "set /p _= & echo worker-out& echo worker-err 1>&2".to_string(),
        ]
    }
}

fn fail_receiver_argv() -> Vec<String> {
    #[cfg(unix)]
    {
        vec![
            "sh".to_string(),
            "-c".to_string(),
            "cat >/dev/null; printf 'receiver-failed\\n' >&2; exit 1".to_string(),
        ]
    }
    #[cfg(windows)]
    {
        vec![
            "cmd".to_string(),
            "/C".to_string(),
            "set /p _= & echo receiver-failed 1>&2 & exit /b 1".to_string(),
        ]
    }
}

#[test]
fn worker_runs_vault_lifecycle_and_streams_delivery_events() {
    let vault = TempVault::new("worker-lifecycle");
    let outer: Arc<dyn OuterLayer> = Arc::new(MockOuter);
    let pin = PinBuffer::new(b"123456".to_vec());

    let receivers = vec![
        ReceiverSpec {
            target: "failing".to_string(),
            argv: fail_receiver_argv(),
            tags: vec!["ci".to_string()],
        },
        ReceiverSpec {
            target: "healthy".to_string(),
            argv: ok_receiver_argv(),
            tags: vec!["ci".to_string()],
        },
    ];
    let mut save_handle = spawn_save_entry(
        SaveEntryRequest {
            vault_dir: vault.path().to_path_buf(),
            name: "ci-token".to_string(),
            pin: pin.clone(),
            receivers,
            secret: SecretBytes::new(b"secret-payload\n".to_vec()).unwrap(),
            note: Zeroizing::new("internal note".to_string()),
            meta: EntryMetadata::new_v2(
                true,
                None,
                Some("CI token".to_string()),
                Vec::new(),
                None,
                None,
            )
            .unwrap(),
        },
        Arc::clone(&outer),
        None,
    );
    let (_, save_res) = collect_updates(&mut save_handle);
    assert!(matches!(save_res, WorkerResult::Save(Ok(()))));

    let mut verify_ok = spawn_verify_pin(
        vault.path().to_path_buf(),
        vec!["ci-token".to_string()],
        pin.clone(),
        Arc::clone(&outer),
        None,
    );
    let (_, verify_res) = collect_updates(&mut verify_ok);
    assert!(matches!(verify_res, WorkerResult::VerifyPin(Ok(ref n)) if n == "ci-token"));

    let bad_pin = PinBuffer::new(b"000000".to_vec());
    let mut verify_bad = spawn_verify_pin(
        vault.path().to_path_buf(),
        vec!["ci-token".to_string()],
        bad_pin,
        Arc::clone(&outer),
        None,
    );
    let (_, bad_res) = collect_updates(&mut verify_bad);
    assert!(matches!(
        bad_res,
        WorkerResult::VerifyPin(Err(CoreError::AuthFailed(_)))
    ));

    let mut reveal_handle = spawn_reveal_entry(
        vault.path().to_path_buf(),
        "ci-token".to_string(),
        pin.clone(),
        Arc::clone(&outer),
        None,
    );
    let (_, reveal_res) = collect_updates(&mut reveal_handle);
    match reveal_res {
        WorkerResult::Reveal(Ok(rec)) => {
            assert_eq!(rec.secrets[0].value.as_bytes(), b"secret-payload\n");
            assert_eq!(rec.note.as_str(), "internal note");
        }
        other => panic!("expected Reveal(Ok), got {other:?}"),
    }

    let mut unlock_handle = spawn_unlock_entries(
        UnlockRequest {
            vault_dir: vault.path().to_path_buf(),
            entry_names: vec!["ci-token".to_string()],
            pin: pin.clone(),
            targets: Vec::new(),
            tags: Vec::new(),
            options: DeliveryOptions::gui(),
        },
        Arc::clone(&outer),
        None,
    );
    let (updates, unlock_res) = collect_updates(&mut unlock_handle);

    let mut started_targets = Vec::new();
    let mut output_buf = CapturedOutputBuffer::new();
    let mut finished_count = 0usize;
    for upd in &updates {
        if let WorkerUpdate::Delivery(ev) = upd {
            match ev {
                DeliveryEvent::Started { target, .. } => started_targets.push(target.clone()),
                DeliveryEvent::Output(chunk) => output_buf.push_chunk(chunk),
                DeliveryEvent::Finished { .. } => finished_count += 1,
                DeliveryEvent::OutputTruncated { .. } => {}
            }
        }
    }
    assert_eq!(started_targets, vec!["failing", "healthy"]);
    assert_eq!(finished_count, 2);
    assert!(output_buf.has_stderr());
    let joined = output_buf.to_copy_text();
    assert!(joined.contains("worker-out"), "missing stdout in {}", joined.as_str());
    assert!(joined.contains("worker-err"), "missing stderr in {}", joined.as_str());

    match unlock_res {
        WorkerResult::Unlock(Ok(batch)) => {
            assert_eq!(batch.outcomes.len(), 1);
            assert!(matches!(batch.outcomes[0].status, UnlockEntryStatus::Failed(_)));
            assert_eq!(batch.outcomes[0].receivers.len(), 2);
            assert!(batch.outcomes[0].receivers[0].result.is_err());
            assert!(batch.outcomes[0].receivers[1].result.is_ok());
            assert!(batch.has_failures());
        }
        other => panic!("expected Unlock(Ok), got {other:?}"),
    }

    let new_pin = PinBuffer::new(b"654321".to_vec());
    let mut repin_handle = spawn_repin_all(
        vault.path().to_path_buf(),
        pin,
        new_pin.clone(),
        Arc::clone(&outer),
        None,
    );
    let (_, repin_res) = collect_updates(&mut repin_handle);
    assert!(matches!(repin_res, WorkerResult::Repin(Ok(1))));

    let mut delete_handle = spawn_delete_entry(
        vault.path().to_path_buf(),
        "ci-token".to_string(),
        new_pin,
        Arc::clone(&outer),
        None,
    );
    let (_, delete_res) = collect_updates(&mut delete_handle);
    assert!(matches!(delete_res, WorkerResult::Delete(Ok(()))));
}

#[test]
fn worker_unlock_continues_after_auth_failed_once_an_entry_decrypted() {
    let vault = TempVault::new("worker-mixed-pin");
    let outer: Arc<dyn OuterLayer> = Arc::new(MockOuter);
    let pin_a = PinBuffer::new(b"123456".to_vec());
    let pin_b = PinBuffer::new(b"654321".to_vec());

    for (name, pin) in [("first", &pin_a), ("second", &pin_b), ("third", &pin_a)] {
        let mut h = spawn_save_entry(
            SaveEntryRequest {
                vault_dir: vault.path().to_path_buf(),
                name: name.to_string(),
                pin: pin.clone(),
                receivers: vec![ReceiverSpec {
                    target: "ok".to_string(),
                    argv: ok_receiver_argv(),
                    tags: Vec::new(),
                }],
                secret: SecretBytes::new(b"val\n".to_vec()).unwrap(),
                note: Zeroizing::new(String::new()),
                meta: EntryMetadata::new_v2(true, None, None, Vec::new(), None, None).unwrap(),
            },
            Arc::clone(&outer),
            None,
        );
        let (_, res) = collect_updates(&mut h);
        assert!(matches!(res, WorkerResult::Save(Ok(()))));
    }

    let mut unlock = spawn_unlock_entries(
        UnlockRequest {
            vault_dir: vault.path().to_path_buf(),
            entry_names: vec![
                "first".to_string(),
                "second".to_string(),
                "third".to_string(),
            ],
            pin: pin_a,
            targets: Vec::new(),
            tags: Vec::new(),
            options: DeliveryOptions::gui(),
        },
        Arc::clone(&outer),
        None,
    );
    let (_, res) = collect_updates(&mut unlock);
    match res {
        WorkerResult::Unlock(Ok(batch)) => {
            assert_eq!(batch.outcomes.len(), 3);
            assert_eq!(batch.outcomes[0].entry, "first");
            assert_eq!(batch.outcomes[0].status, UnlockEntryStatus::Delivered);
            assert_eq!(batch.outcomes[1].entry, "second");
            assert!(matches!(batch.outcomes[1].status, UnlockEntryStatus::Failed(_)));
            assert_eq!(batch.outcomes[2].entry, "third");
            assert_eq!(batch.outcomes[2].status, UnlockEntryStatus::Delivered);
            assert_eq!(batch.delivered_count(), 2);
            assert_eq!(batch.failed_count(), 1);
        }
        other => panic!("expected Unlock(Ok), got {other:?}"),
    }
}
