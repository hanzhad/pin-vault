#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::{Arc, Mutex};
use std::time::Instant;

use eframe::egui;
use pin_vault_core::ExitCode;
use pin_vault_gui::app::{LogonUnlockApp, ManagerApp, PromptPinApp};
use pin_vault_gui::cli::{error_exit_code, help_text, parse_args, usage_exit_code, GuiMode};
use pin_vault_gui::icon::app_icon_data;
use pin_vault_gui::state::{resolve_gui_vault_dir, LogonState, PinPromptState, VaultUiState};
use pin_vault_gui::update_check::current_app_version;

fn run() -> i32 {
    let mode = match parse_args(std::env::args().skip(1)) {
        Ok(m) => m,
        Err(err) => {
            eprintln!("pin-vault-gui: {err}");
            return usage_exit_code();
        }
    };

    match mode {
        GuiMode::ShowHelp => {
            print!("{}", help_text());
            ExitCode::Success.as_i32()
        }
        GuiMode::ShowVersion => {
            println!("pin-vault-gui {}", current_app_version());
            ExitCode::Success.as_i32()
        }
        GuiMode::PromptPin { title, entries } => {
            let state = PinPromptState::new(title.clone(), entries);
            let exit_code = Arc::new(Mutex::new(ExitCode::AuthFailed.as_i32()));
            let exit_code_app = Arc::clone(&exit_code);
            let options = eframe::NativeOptions {
                viewport: egui::ViewportBuilder::default()
                    .with_inner_size([400.0, 230.0])
                    .with_min_inner_size([360.0, 200.0])
                    .with_icon(Arc::new(app_icon_data()))
                    .with_title(&title),
                ..Default::default()
            };
            let res = eframe::run_native(
                &title,
                options,
                Box::new(move |cc| Ok(Box::new(PromptPinApp::new(cc, state, exit_code_app)))),
            );
            if let Err(err) = res {
                eprintln!("pin-vault-gui: failed to open GUI window: {err}");
                return ExitCode::OuterLayer.as_i32();
            }
            let code = *exit_code.lock().unwrap();
            code
        }
        GuiMode::UnlockOnLogon { vault, wsl_distro } => {
            let vault_res = resolve_gui_vault_dir(vault.as_deref(), wsl_distro.as_deref());
            let state = LogonState::from_vault_result(vault_res, Instant::now());
            let exit_code = Arc::new(Mutex::new(state.exit_code));
            let exit_code_app = Arc::clone(&exit_code);
            let options = eframe::NativeOptions {
                viewport: egui::ViewportBuilder::default()
                    .with_inner_size([460.0, 260.0])
                    .with_min_inner_size([360.0, 200.0])
                    .with_icon(Arc::new(app_icon_data()))
                    .with_title("pin-vault unlock"),
                ..Default::default()
            };
            let res = eframe::run_native(
                "pin-vault unlock",
                options,
                Box::new(move |cc| Ok(Box::new(LogonUnlockApp::new(cc, state, exit_code_app)))),
            );
            if let Err(err) = res {
                eprintln!("pin-vault-gui: failed to open GUI window: {err}");
                return ExitCode::OuterLayer.as_i32();
            }
            let code = *exit_code.lock().unwrap();
            code
        }
        GuiMode::Manager { vault, wsl_distro } => {
            let vault_dir = match resolve_gui_vault_dir(vault.as_deref(), wsl_distro.as_deref()) {
                Ok(dir) => dir,
                Err(err) => {
                    eprintln!("pin-vault-gui: {err}");
                    return error_exit_code(&err);
                }
            };
            let state = match VaultUiState::load(vault_dir) {
                Ok(s) => s,
                Err(err) => {
                    eprintln!("pin-vault-gui: {err}");
                    return error_exit_code(&err);
                }
            };
            let exit_code = Arc::new(Mutex::new(ExitCode::Success.as_i32()));
            let exit_code_app = Arc::clone(&exit_code);
            let options = eframe::NativeOptions {
                viewport: egui::ViewportBuilder::default()
                    .with_inner_size([960.0, 620.0])
                    .with_min_inner_size([700.0, 440.0])
                    .with_icon(Arc::new(app_icon_data()))
                    .with_title("pin-vault"),
                ..Default::default()
            };
            let res = eframe::run_native(
                "pin-vault",
                options,
                Box::new(move |cc| Ok(Box::new(ManagerApp::new(cc, state, exit_code_app)))),
            );
            if let Err(err) = res {
                eprintln!("pin-vault-gui: failed to open GUI window: {err}");
                return ExitCode::OuterLayer.as_i32();
            }
            let code = *exit_code.lock().unwrap();
            code
        }
    }
}

fn main() {
    std::process::exit(run());
}
