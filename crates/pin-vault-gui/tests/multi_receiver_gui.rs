use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use eframe::egui;
use pin_vault_core::meta::{EntryMetadata, MetaStore};
use pin_vault_core::storage::ensure_vault_dir;
use pin_vault_core::{
    decrypt_entry, encrypt_and_store_entry_receivers, CoreError, OuterLayer, PinBuffer,
    ReceiverSpec, SecretBytes,
};
use pin_vault_gui::app::{FrameLayoutReport, ManagerApp};
use pin_vault_gui::state::{
    ActiveDialog, ReceiverDraft, SecretDeliverer, ThemePreference, VaultUiState,
};
use zeroize::Zeroizing;

static NEXT_VAULT_ID: AtomicU64 = AtomicU64::new(1);

const RECT_TOLERANCE: f32 = 0.5;
const OVERLAP_EPSILON: f32 = 0.5;
const MANAGER_SIZES: [(f32, f32); 2] = [(700.0, 440.0), (960.0, 620.0)];
const THEMES: [ThemePreference; 2] = [ThemePreference::Dark, ThemePreference::Light];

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
            "pv-multi-gui-{label}-{}-{id}-{nanos}",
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
        Ok(data.iter().map(|b| b ^ 0x5A).collect())
    }

    fn unwrap(&self, data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
        Ok(Zeroizing::new(data.iter().map(|b| b ^ 0x5A).collect()))
    }

    fn layer_name(&self) -> &'static str {
        "mock-outer"
    }
}

#[derive(Default)]
struct NoopDeliverer;

impl SecretDeliverer for NoopDeliverer {
    fn deliver(
        &self,
        _entry_name: &str,
        _argv: &[String],
        _secret: &SecretBytes,
    ) -> Result<(), CoreError> {
        Ok(())
    }
}

fn sample_receiver_argv(index: usize) -> Vec<String> {
    #[cfg(windows)]
    {
        let subcmd = match index {
            0 => "more",
            1 => "rem",
            _ => "ver",
        };
        vec![
            r"C:\Windows\System32\cmd.exe".to_string(),
            "/c".to_string(),
            subcmd.to_string(),
        ]
    }
    #[cfg(not(windows))]
    {
        let subcmd = match index {
            0 => "cat",
            1 => "true",
            _ => ":",
        };
        vec!["/bin/sh".to_string(), "-c".to_string(), subcmd.to_string()]
    }
}

fn sample_receiver_cmd(index: usize) -> String {
    sample_receiver_argv(index).join(" ")
}

fn seed_multi_receiver_entry(
    dir: &Path,
    name: &str,
    pin: &str,
    secret: &[u8],
    receivers: &[ReceiverSpec],
    note: &str,
    tags: &[&str],
) {
    let pin_buf = PinBuffer::from_string(pin.to_string());
    let sec = SecretBytes::new(secret.to_vec()).unwrap();
    let meta = EntryMetadata::new_v2(
        !receivers.is_empty(),
        Some("token".into()),
        Some("Multi-receiver test entry".into()),
        tags.iter().map(|t| (*t).to_string()).collect(),
        Some("secret on stdin".into()),
        receivers.first().map(|r| r.target.clone()),
    )
    .unwrap();
    encrypt_and_store_entry_receivers(dir, name, &pin_buf, receivers, &sec, note, &meta, &MockOuter)
        .unwrap();
}

fn raw_input(width: f32, height: f32) -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(width, height),
        )),
        ..Default::default()
    }
}

fn rect_inside(inner: egui::Rect, outer: egui::Rect, tol: f32) -> bool {
    inner.min.x >= outer.min.x - tol
        && inner.min.y >= outer.min.y - tol
        && inner.max.x <= outer.max.x + tol
        && inner.max.y <= outer.max.y + tol
}

fn rects_strictly_overlap(a: egui::Rect, b: egui::Rect) -> bool {
    let inter = a.intersect(b);
    inter.width() > OVERLAP_EPSILON && inter.height() > OVERLAP_EPSILON
}

fn control_group(label: &str) -> &'static str {
    if label.starts_with("header:") {
        "header"
    } else if label.starts_with("banner:") {
        "banner"
    } else if label.starts_with("sidebar:") {
        "sidebar"
    } else if label.starts_with("modal:") {
        "modal"
    } else {
        "central"
    }
}

fn assert_manager_layout(report: &FrameLayoutReport, label: &str) {
    assert!(
        report.clipped_or_empty_controls.is_empty(),
        "[{label}] clipped_or_empty_controls not empty: {:?}",
        report.clipped_or_empty_controls
    );

    let mut grouped: BTreeMap<&'static str, Vec<(&str, egui::Rect)>> = BTreeMap::new();
    for (ctrl_label, rect) in &report.interactive_rects {
        assert!(
            rect.width() > 0.0 && rect.height() > 0.0,
            "[{label}] interactive control '{ctrl_label}' has non-positive size: {rect:?}"
        );
        grouped
            .entry(control_group(ctrl_label))
            .or_default()
            .push((ctrl_label.as_str(), *rect));
    }

    for (group, items) in grouped {
        for i in 0..items.len() {
            for j in (i + 1)..items.len() {
                let (name_a, rect_a) = items[i];
                let (name_b, rect_b) = items[j];
                assert!(
                    !rects_strictly_overlap(rect_a, rect_b),
                    "[{label}] overlapping controls in '{group}': '{name_a}' ({rect_a:?}) vs '{name_b}' ({rect_b:?})"
                );
            }
        }
    }

    let header = report.header_rect.expect("missing header_rect");
    let central = report.central_rect.expect("missing central_rect");
    assert!(rect_inside(header, report.screen_rect, RECT_TOLERANCE));
    assert!(rect_inside(central, report.screen_rect, RECT_TOLERANCE));
    assert!(!rects_strictly_overlap(header, central));
    if let Some(sidebar) = report.sidebar_rect {
        assert!(rect_inside(sidebar, report.screen_rect, RECT_TOLERANCE));
        assert!(!rects_strictly_overlap(sidebar, central));
        assert!(!rects_strictly_overlap(header, sidebar));
    }
}

#[test]
fn multi_receiver_headless_render_and_receiver_tag_filtering() {
    let vault = TempVault::new("render-filter");
    let receivers = vec![
        ReceiverSpec::new(
            "ci-runner".into(),
            sample_receiver_argv(0),
            vec!["ci".into()],
        )
        .unwrap(),
        ReceiverSpec::new(
            "deploy-bot".into(),
            sample_receiver_argv(1),
            vec!["deploy".into()],
        )
        .unwrap(),
    ];
    seed_multi_receiver_entry(
        vault.path(),
        "shared-pat",
        "vault-pin-123",
        b"ghp_multi_receiver_secret",
        &receivers,
        "shared note",
        &["prod"],
    );
    seed_multi_receiver_entry(
        vault.path(),
        "other-entry",
        "vault-pin-123",
        b"other-secret",
        &[],
        "",
        &["db"],
    );

    let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    let shared = state
        .entries
        .iter()
        .find(|e| e.name == "shared-pat")
        .unwrap();
    assert!(shared.matches_tag("deploy"));
    assert!(state.available_tags().contains(&"deploy".to_string()));
    assert_eq!(state.tag_match_count("deploy"), 1);

    state.tag_filter = Some("deploy".to_string());
    let filtered = state.filtered_entries();
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].name, "shared-pat");

    state.tag_filter = None;
    state.select_entry(Some("shared-pat".to_string()));

    let now = Instant::now();
    let mut app = ManagerApp::new_headless(state, Box::new(MockOuter), Box::new(NoopDeliverer));
    let ctx = egui::Context::default();
    pin_vault_gui::kit::tokens::ensure_fonts_installed(&ctx);
    for theme in THEMES {
        app.state.theme = theme;
        for (w, h) in MANAGER_SIZES {
            let mut report = FrameLayoutReport::default();
            for pass in 0..2 {
                let _ = ctx.run(raw_input(w, h), |ctx| {
                    report = app.render_manager_frame(ctx, now);
                });
                assert_manager_layout(&report, &format!("multi-recv {theme:?} {w}x{h} p={pass}"));
            }
        }
    }
}

#[cfg(all(unix, feature = "test-seams"))]
#[test]
fn multi_receiver_unlock_delivers_to_all_and_continues_after_failure() {
    use pin_vault_gui::state::{CoreSecretDeliverer, UnlockScope};

    let vault = TempVault::new("unlock-fanout");
    let pin = "vault-pin-123";
    let secret = b"fanout-secret-payload";

    let out_a = vault.path().join("out-a.txt");
    let out_c = vault.path().join("out-c.txt");
    let receivers = vec![
        ReceiverSpec::new(
            "first".into(),
            vec![
                "/bin/sh".into(),
                "-c".into(),
                format!("cat > '{}'", out_a.display()),
            ],
            vec!["ci".into()],
        )
        .unwrap(),
        ReceiverSpec::new(
            "failing".into(),
            vec!["/bin/sh".into(), "-c".into(), "exit 7".into()],
            vec!["ci".into()],
        )
        .unwrap(),
        ReceiverSpec::new(
            "third".into(),
            vec![
                "/bin/sh".into(),
                "-c".into(),
                format!("cat > '{}'", out_c.display()),
            ],
            vec!["deploy".into()],
        )
        .unwrap(),
    ];
    seed_multi_receiver_entry(vault.path(), "fanout-svc", pin, secret, &receivers, "", &[]);

    let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    state.open_unlock_dialog(UnlockScope::Selected("fanout-svc".to_string()));
    if let ActiveDialog::Unlock {
        pin: ref mut p, ..
    } = state.active_dialog
    {
        *p = Zeroizing::new(pin.to_string());
    }

    let res = state.submit_unlock_dialog(&MockOuter, &CoreSecretDeliverer);
    assert!(res.is_err(), "partial failure must report an unlock error");
    assert_eq!(fs::read(&out_a).unwrap(), secret);
    assert_eq!(fs::read(&out_c).unwrap(), secret);

    let report = state.unlock_report.as_ref().expect("missing unlock report");
    assert!(report.failure_count() >= 1);
}

#[test]
fn update_entry_secret_rotation_preserves_all_receivers() {
    let vault = TempVault::new("rotate-preserve");
    let pin = "vault-pin-123";
    let receivers = vec![
        ReceiverSpec::new(
            "primary".into(),
            sample_receiver_argv(0),
            vec!["ci".into()],
        )
        .unwrap(),
        ReceiverSpec::new(
            "secondary".into(),
            sample_receiver_argv(1),
            vec!["deploy".into()],
        )
        .unwrap(),
    ];
    seed_multi_receiver_entry(
        vault.path(),
        "rotate-svc",
        pin,
        b"initial-secret",
        &receivers,
        "initial note",
        &["prod"],
    );

    let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();
    state.select_entry(Some("rotate-svc".to_string()));
    state.open_update_dialog();
    if let ActiveDialog::UpdateEntry(ref mut form) = state.active_dialog {
        form.replace_secret = true;
        form.secret = Zeroizing::new("rotated-secret".into());
        form.replace_note = true;
        form.note = Zeroizing::new("rotated note".into());
        form.description = "Rotated multi-receiver entry".into();
    }
    state.advance_update_entry().unwrap();
    if let ActiveDialog::UpdateEntry(ref mut form) = state.active_dialog {
        form.pin = Zeroizing::new(pin.to_string());
    }
    state.submit_update_entry(&MockOuter).unwrap();

    let pin_buf = PinBuffer::from_string(pin.to_string());
    let rec = decrypt_entry(vault.path(), "rotate-svc", &pin_buf, &MockOuter).unwrap();
    assert_eq!(rec.secret.as_bytes(), b"rotated-secret");
    assert_eq!(rec.note.as_str(), "rotated note");
    assert_eq!(rec.receivers.len(), 2);
    assert_eq!(rec.receivers[0].target, "primary");
    assert_eq!(rec.receivers[0].argv, sample_receiver_argv(0));
    assert_eq!(rec.receivers[0].tags, vec!["ci"]);
    assert_eq!(rec.receivers[1].target, "secondary");
    assert_eq!(rec.receivers[1].argv, sample_receiver_argv(1));
    assert_eq!(rec.receivers[1].tags, vec!["deploy"]);

    let meta = MetaStore::read_entry_meta(vault.path(), "rotate-svc").unwrap();
    assert_eq!(meta.description.as_deref(), Some("Rotated multi-receiver entry"));
    assert_eq!(meta.receivers.len(), 2);
    assert_eq!(meta.receivers[0].target, "primary");
    assert_eq!(meta.receivers[1].target, "secondary");
    assert_eq!(meta.receivers[1].tags, vec!["deploy"]);
}

#[test]
fn add_and_remove_receivers_in_gui_forms_persist_to_bin_and_meta() {
    let vault = TempVault::new("add-remove-receivers");
    let pin = "vault-pin-123";
    let mut state = VaultUiState::load(vault.path().to_path_buf()).unwrap();

    // Create a multi-receiver entry through AddEntryForm::receivers.
    state.open_add_dialog();
    if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
        form.name = "multi-app".into();
        form.secret = Zeroizing::new("secret-v1".into());
        form.kind = "token".into();
        form.receivers = vec![
            ReceiverDraft {
                target: "alpha".into(),
                command: sample_receiver_cmd(0),
                tags_csv: "ci".into(),
            },
            ReceiverDraft {
                target: "beta".into(),
                command: sample_receiver_cmd(1),
                tags_csv: "deploy".into(),
            },
        ];
    }
    state.advance_add_entry().unwrap();
    if let ActiveDialog::AddEntry(ref mut form) = state.active_dialog {
        form.pin = Zeroizing::new(pin.to_string());
        form.confirm_pin = Zeroizing::new(pin.to_string());
    }
    state.submit_add_entry(&MockOuter).unwrap();

    let pin_buf = PinBuffer::from_string(pin.to_string());
    let added = decrypt_entry(vault.path(), "multi-app", &pin_buf, &MockOuter).unwrap();
    assert_eq!(added.receivers.len(), 2);
    assert_eq!(added.receivers[0].target, "alpha");
    assert_eq!(added.receivers[1].target, "beta");

    // Update entry: remove first receiver and add a third receiver.
    state.select_entry(Some("multi-app".to_string()));
    state.open_update_dialog();
    if let ActiveDialog::UpdateEntry(ref mut form) = state.active_dialog {
        assert_eq!(form.receivers.len(), 2);
        form.replace_receiver = true;
        form.receivers.remove(0);
        form.receivers.push(ReceiverDraft {
            target: "gamma".into(),
            command: sample_receiver_cmd(2),
            tags_csv: "ops, prod".into(),
        });
    }
    state.advance_update_entry().unwrap();
    if let ActiveDialog::UpdateEntry(ref mut form) = state.active_dialog {
        form.pin = Zeroizing::new(pin.to_string());
    }
    state.submit_update_entry(&MockOuter).unwrap();

    let updated = decrypt_entry(vault.path(), "multi-app", &pin_buf, &MockOuter).unwrap();
    assert_eq!(updated.receivers.len(), 2);
    assert_eq!(updated.receivers[0].target, "beta");
    assert_eq!(updated.receivers[0].argv, sample_receiver_argv(1));
    assert_eq!(updated.receivers[0].tags, vec!["deploy"]);
    assert_eq!(updated.receivers[1].target, "gamma");
    assert_eq!(updated.receivers[1].argv, sample_receiver_argv(2));
    assert_eq!(updated.receivers[1].tags, vec!["ops", "prod"]);

    let meta = MetaStore::read_entry_meta(vault.path(), "multi-app").unwrap();
    assert_eq!(meta.receivers.len(), 2);
    assert_eq!(meta.receivers[0].target, "beta");
    assert_eq!(meta.receivers[1].target, "gamma");
    assert_eq!(meta.receivers[1].tags, vec!["ops", "prod"]);
}
