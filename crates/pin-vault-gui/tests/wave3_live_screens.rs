#[path = "support/raster.rs"]
mod raster;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32};
use pin_vault_core::delivery::{DeliveryOutputChunk, OutputStream};
use pin_vault_core::error::CoreError;
use pin_vault_core::meta::{EntryFormat, ReceiverMetadata, VaultEntryInfo};
use pin_vault_core::outer::OuterLayer;
use pin_vault_core::SecretBytes;
use pin_vault_gui::app::{LogonUnlockApp, ManagerApp, PromptPinApp};
use pin_vault_gui::state::{
    ActiveDialog, AddEntryForm, DialogStep, LogonDeliveryStatus, LogonPhase, LogonState,
    ManagerView, PinPromptState, SecretDeliverer, ThemePreference, UnlockScope, VaultUiState,
    VerifiedReceiverDisplay, ViewedSecretState,
};
use pin_vault_gui::theme::{configure_system_fonts, ThemePalette};
use pin_vault_gui::worker::{UnlockBatchResult, UnlockEntryOutcome, UnlockEntryStatus};
use zeroize::Zeroizing;

struct StaticOuter {
    name: &'static str,
}

impl OuterLayer for StaticOuter {
    fn layer_name(&self) -> &'static str {
        self.name
    }

    fn wrap(&self, plaintext: &[u8]) -> Result<Vec<u8>, CoreError> {
        Ok(plaintext.to_vec())
    }

    fn unwrap(&self, wrapped: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
        Ok(Zeroizing::new(wrapped.to_vec()))
    }
}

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

fn realistic_entries() -> Vec<VaultEntryInfo> {
    vec![
        VaultEntryInfo {
            name: "github-pat".to_string(),
            format: Some("pin-vault4".to_string()),
            receiver_present: Some(true),
            receiver_command: Some("gh auth login --with-token".to_string()),
            kind: Some("token".to_string()),
            description: Some("Personal access token for GitHub CLI and agents".to_string()),
            tags: vec!["prod".to_string(), "git".to_string(), "ci".to_string()],
            expects: None,
            receiver_target: Some("gh-cli".to_string()),
            receivers: vec![
                ReceiverMetadata {
                    target: "gh-cli".to_string(),
                    command: "gh auth login --with-token".to_string(),
                    tags: vec!["local".to_string(), "git".to_string()],
                },
                ReceiverMetadata {
                    target: "wsl-agent".to_string(),
                    command: "wsl.exe -d Ubuntu -- /usr/local/bin/gh-import".to_string(),
                    tags: vec!["wsl".to_string(), "agent".to_string()],
                },
                ReceiverMetadata {
                    target: "ci-runner".to_string(),
                    command: "runner-auth --stdin --scope repo".to_string(),
                    tags: vec!["ci".to_string()],
                },
            ],
        },
        VaultEntryInfo {
            name: "aws-prod-root".to_string(),
            format: Some("pin-vault4".to_string()),
            receiver_present: Some(true),
            receiver_command: Some("aws-vault add prod --stdin".to_string()),
            kind: Some("key".to_string()),
            description: Some("Production AWS deployment credentials".to_string()),
            tags: vec!["prod".to_string(), "aws".to_string(), "infra".to_string()],
            expects: None,
            receiver_target: Some("ci-runner".to_string()),
            receivers: vec![ReceiverMetadata {
                target: "ci-runner".to_string(),
                command: "aws-vault add prod --stdin".to_string(),
                tags: vec!["ci".to_string(), "aws".to_string()],
            }],
        },
        VaultEntryInfo {
            name: "postgres-main".to_string(),
            format: Some("pin-vault4".to_string()),
            receiver_present: Some(false),
            receiver_command: None,
            kind: Some("password".to_string()),
            description: Some("Primary analytics database admin password".to_string()),
            tags: vec!["db".to_string(), "prod".to_string(), "staging".to_string()],
            expects: None,
            receiver_target: None,
            receivers: Vec::new(),
        },
        VaultEntryInfo {
            name: "ssh-deploy-key".to_string(),
            format: Some("pin-vault4".to_string()),
            receiver_present: Some(true),
            receiver_command: Some("ssh-add -".to_string()),
            kind: Some("ssh".to_string()),
            description: Some("Bastion host SSH key for release deploys".to_string()),
            tags: vec!["ssh".to_string(), "infra".to_string(), "local".to_string()],
            expects: None,
            receiver_target: Some("wsl-agent".to_string()),
            receivers: vec![ReceiverMetadata {
                target: "wsl-agent".to_string(),
                command: "ssh-add -".to_string(),
                tags: vec!["ssh".to_string(), "wsl".to_string()],
            }],
        },
    ]
}

fn fixture_vault_dir() -> PathBuf {
    PathBuf::from("/tmp/pin-vault-wave3-nonexistent-fixture")
}

fn empty_manager(pref: ThemePreference) -> ManagerApp {
    let mut state = VaultUiState::load(fixture_vault_dir()).expect("empty vault state");
    state.theme = pref;
    ManagerApp::new_headless(
        state,
        Box::new(StaticOuter { name: "macos-keychain" }),
        Box::new(NoopDeliverer),
    )
}

fn populated_manager(pref: ThemePreference) -> ManagerApp {
    let mut state = VaultUiState::load(fixture_vault_dir()).expect("empty vault state");
    state.entries = realistic_entries();
    state.selected_entry = Some("github-pat".to_string());
    state.theme = pref;
    ManagerApp::new_headless(
        state,
        Box::new(StaticOuter { name: "macos-keychain" }),
        Box::new(NoopDeliverer),
    )
}

fn clear_for(pref: ThemePreference) -> Color32 {
    match pref {
        ThemePreference::Dark => ThemePalette::dark().surface,
        ThemePreference::Light | ThemePreference::System => ThemePalette::light().surface,
    }
}

fn render_and_maybe_dump(
    dump_dir: Option<&PathBuf>,
    filename: &str,
    width: f32,
    height: f32,
    clear: Color32,
    mut ui_fn: impl FnMut(&egui::Context, usize),
) {
    let ctx = egui::Context::default();
    let ppp = if dump_dir.is_some() { 2.0 } else { 1.0 };
    let frame = raster::render_egui_frame(&ctx, width, height, ppp, clear, 4, |c, idx| {
        configure_system_fonts(c);
        ui_fn(c, idx);
    });
    assert_eq!(frame.width, (width * ppp) as usize);
    assert_eq!(frame.height, (height * ppp) as usize);
    let unique_colors = frame
        .rgba
        .chunks_exact(4)
        .step_by(97)
        .map(|px| (px[0], px[1], px[2]))
        .collect::<std::collections::HashSet<_>>();
    assert!(
        unique_colors.len() >= 4,
        "{filename} rendered too few distinct colors ({})",
        unique_colors.len()
    );
    if let Some(dir) = dump_dir {
        frame
            .write_png(&dir.join(filename))
            .unwrap_or_else(|e| panic!("failed to write {filename}: {e}"));
    }
}

fn configure_unlock_output_error(app: &mut ManagerApp) {
    app.state.open_unlock_dialog(UnlockScope::All);
    app.state.unlock_live.upsert_status(
        "github-pat · gh-cli".to_string(),
        LogonDeliveryStatus::Delivered,
    );
    app.state.unlock_live.upsert_status(
        "github-pat · wsl-agent".to_string(),
        LogonDeliveryStatus::Delivered,
    );
    app.state.unlock_live.upsert_status(
        "github-pat · ci-runner".to_string(),
        LogonDeliveryStatus::Failed("exit status 1: runner socket unavailable".to_string()),
    );
    app.state.unlock_live.output.push_chunk(&DeliveryOutputChunk {
        entry: "github-pat".to_string(),
        target: "gh-cli".to_string(),
        stream: OutputStream::Stdout,
        data: Zeroizing::new(b"Logged in to github.com as hanzhad\n".to_vec()),
    });
    app.state.unlock_live.output.push_chunk(&DeliveryOutputChunk {
        entry: "github-pat".to_string(),
        target: "wsl-agent".to_string(),
        stream: OutputStream::Stdout,
        data: Zeroizing::new(b"Synced token into Ubuntu agent keyring\n".to_vec()),
    });
    app.state.unlock_live.output.push_chunk(&DeliveryOutputChunk {
        entry: "github-pat".to_string(),
        target: "ci-runner".to_string(),
        stream: OutputStream::Stderr,
        data: Zeroizing::new(
            b"error: connect /run/runner/auth.sock: connection refused\n".to_vec(),
        ),
    });
    app.state.unlock_live.output_expanded = true;
    app.state.unlock_live.summary = Some(UnlockBatchResult {
        outcomes: vec![
            UnlockEntryOutcome {
                entry: "github-pat · gh-cli".to_string(),
                status: UnlockEntryStatus::Delivered,
                receivers: Vec::new(),
            },
            UnlockEntryOutcome {
                entry: "github-pat · wsl-agent".to_string(),
                status: UnlockEntryStatus::Delivered,
                receivers: Vec::new(),
            },
            UnlockEntryOutcome {
                entry: "github-pat · ci-runner".to_string(),
                status: UnlockEntryStatus::Failed(
                    "exit status 1: runner socket unavailable".to_string(),
                ),
                receivers: Vec::new(),
            },
        ],
    });
}

#[test]
fn wave3_live_screens_rasterize_all_15_views() {
    let dump_dir = std::env::var_os("PIN_VAULT_DUMP_PNG_DIR").map(PathBuf::from);
    let now = Instant::now();

    // 1-2. S1a Empty (Light + Dark, 960x620)
    for (pref, name) in [
        (ThemePreference::Light, "s1a-empty-light.png"),
        (ThemePreference::Dark, "s1a-empty-dark.png"),
    ] {
        let mut app = empty_manager(pref);
        render_and_maybe_dump(dump_dir.as_ref(), name, 960.0, 620.0, clear_for(pref), |ctx, _| {
            let _ = app.render_manager_frame(ctx, now);
        });
    }

    // 3-4. S1b Home (Light + Dark, 1280x800)
    for (pref, name) in [
        (ThemePreference::Light, "s1b-home-light.png"),
        (ThemePreference::Dark, "s1b-home-dark.png"),
    ] {
        let mut app = populated_manager(pref);
        app.state.inspector_open = false;
        render_and_maybe_dump(dump_dir.as_ref(), name, 1280.0, 800.0, clear_for(pref), |ctx, _| {
            let _ = app.render_manager_frame(ctx, now);
        });
    }

    // 5. S1b Home Compact (Light, 720x540)
    {
        let mut app = populated_manager(ThemePreference::Light);
        app.state.inspector_open = false;
        render_and_maybe_dump(
            dump_dir.as_ref(),
            "s1b-home-compact-light.png",
            720.0,
            540.0,
            clear_for(ThemePreference::Light),
            |ctx, _| {
                let _ = app.render_manager_frame(ctx, now);
            },
        );
    }

    // 6. S2a Inspector Locked (Light, 1280x800, multi-receiver entry selected)
    {
        let mut app = populated_manager(ThemePreference::Light);
        app.state.selected_entry = Some("github-pat".to_string());
        app.state.inspector_open = true;
        render_and_maybe_dump(
            dump_dir.as_ref(),
            "s2a-inspector-locked-light.png",
            1280.0,
            800.0,
            clear_for(ThemePreference::Light),
            |ctx, _| {
                let _ = app.render_manager_frame(ctx, now);
            },
        );
    }

    // 7. S2b Inspector Revealed (Dark, 1280x800, <= 5s warning countdown + verified receivers)
    {
        let mut app = populated_manager(ThemePreference::Dark);
        app.state.selected_entry = Some("github-pat".to_string());
        app.state.inspector_open = true;
        app.state.viewed_secret = Some(ViewedSecretState {
            entry_name: "github-pat".to_string(),
            format: EntryFormat::PinVault4,
            secret_utf8: Some(Zeroizing::new("pv_local_fixture_9x2k_example".to_string())),
            secret_len: 29,
            note: Zeroizing::new("Rotate quarterly before release freeze.".to_string()),
            receiver_count: 3,
            receiver_command: Zeroizing::new("gh auth login --with-token".to_string()),
            verified_receivers: vec![
                VerifiedReceiverDisplay {
                    target: "gh-cli".to_string(),
                    tags: vec!["local".to_string(), "git".to_string()],
                    command: Zeroizing::new("gh auth login --with-token".to_string()),
                },
                VerifiedReceiverDisplay {
                    target: "wsl-agent".to_string(),
                    tags: vec!["wsl".to_string(), "agent".to_string()],
                    command: Zeroizing::new(
                        "wsl.exe -d Ubuntu -- /usr/local/bin/gh-import".to_string(),
                    ),
                },
                VerifiedReceiverDisplay {
                    target: "ci-runner".to_string(),
                    tags: vec!["ci".to_string()],
                    command: Zeroizing::new("runner-auth --stdin --scope repo".to_string()),
                },
            ],
            revealed: true,
            expires_at: now + Duration::from_secs(4),
        });
        render_and_maybe_dump(
            dump_dir.as_ref(),
            "s2b-inspector-revealed-dark.png",
            1280.0,
            800.0,
            clear_for(ThemePreference::Dark),
            |ctx, _| {
                let _ = app.render_manager_frame(ctx, now);
            },
        );
    }

    // 8. S3 Add Step 1 (Light, 960x620)
    {
        let mut app = populated_manager(ThemePreference::Light);
        let mut form = AddEntryForm::new();
        form.name = "stripe-webhook".to_string();
        form.secret = Zeroizing::new("whsec_local_fixture_value".to_string());
        form.description = "Webhook signing secret for billing worker".to_string();
        app.state.active_dialog = ActiveDialog::AddEntry(form);
        render_and_maybe_dump(
            dump_dir.as_ref(),
            "s3-add-step1-light.png",
            960.0,
            620.0,
            clear_for(ThemePreference::Light),
            |ctx, _| {
                let _ = app.render_manager_frame(ctx, now);
            },
        );
    }

    // 9. S3 Add Step 2 PIN (Dark, 960x620)
    {
        let mut app = populated_manager(ThemePreference::Dark);
        let mut form = AddEntryForm::new();
        form.step = DialogStep::Pin;
        form.name = "stripe-webhook".to_string();
        form.secret = Zeroizing::new("whsec_local_fixture_value".to_string());
        form.pin = Zeroizing::new("847291".to_string());
        app.state.active_dialog = ActiveDialog::AddEntry(form);
        render_and_maybe_dump(
            dump_dir.as_ref(),
            "s3-add-step2-pin-dark.png",
            960.0,
            620.0,
            clear_for(ThemePreference::Dark),
            |ctx, _| {
                let _ = app.render_manager_frame(ctx, now);
            },
        );
    }

    // 10-11. S4b Unlock Output Error (Light + Dark, 960x620)
    for (pref, name) in [
        (ThemePreference::Light, "s4b-unlock-output-error-light.png"),
        (ThemePreference::Dark, "s4b-unlock-output-error-dark.png"),
    ] {
        let mut app = populated_manager(pref);
        configure_unlock_output_error(&mut app);
        render_and_maybe_dump(dump_dir.as_ref(), name, 960.0, 620.0, clear_for(pref), |ctx, _| {
            let _ = app.render_manager_frame(ctx, now);
        });
    }

    // 12-13. S5 Settings (Light + Dark, 960x620)
    for (pref, name) in [
        (ThemePreference::Light, "s5-settings-light.png"),
        (ThemePreference::Dark, "s5-settings-dark.png"),
    ] {
        let mut app = populated_manager(pref);
        app.state.view = ManagerView::VaultSettings;
        render_and_maybe_dump(dump_dir.as_ref(), name, 960.0, 620.0, clear_for(pref), |ctx, _| {
            let _ = app.render_manager_frame(ctx, now);
        });
    }

    // 14. S6 Prompt PIN (Light, 380x210)
    {
        let mut state = PinPromptState::new("Unlock pin-vault".to_string(), Some(4));
        state.pin_input = Zeroizing::new("847291".to_string());
        let mut app = PromptPinApp::new_headless(state);
        let mut sink = Vec::new();
        render_and_maybe_dump(
            dump_dir.as_ref(),
            "s6-prompt-pin-light.png",
            380.0,
            210.0,
            ThemePalette::light().surface,
            |ctx, idx| {
                if idx == 0 {
                    ctx.set_visuals(egui::Visuals::light());
                }
                let _ = app.render_prompt_frame(ctx, &mut sink);
            },
        );
    }

    // 15. S7 Logon Unlock (Dark, 420x240)
    {
        let mut state = LogonState::from_vault_result(Ok(fixture_vault_dir()), now);
        state.entries = realistic_entries();
        state.phase = LogonPhase::PromptPin {
            attempts_used: 0,
            max_attempts: 3,
            error: None,
        };
        state.pin_input = Zeroizing::new("847291".to_string());
        let mut app = LogonUnlockApp::new_headless(
            state,
            Box::new(StaticOuter { name: "macos-keychain" }),
            Box::new(NoopDeliverer),
        );
        render_and_maybe_dump(
            dump_dir.as_ref(),
            "s7-logon-unlock-dark.png",
            420.0,
            240.0,
            ThemePalette::dark().surface,
            |ctx, idx| {
                if idx == 0 {
                    ctx.set_visuals(egui::Visuals::dark());
                }
                let _ = app.render_logon_frame(ctx, now);
            },
        );
    }
}
