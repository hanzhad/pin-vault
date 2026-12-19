use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;
use pin_vault_core::{DefaultOuterLayer, ExitCode, OuterLayer};

use crate::errors::probe_outer_layer_status;
pub use crate::kit::primitives::clear_sensitive_memory as clear_egui_sensitive_memory;
use crate::kit::tokens::{apply_kit_theme, ensure_fonts_installed};
use crate::screens::home::{render_home_screen, render_status_snackbar, HomeListState};
use crate::screens::inspector::render_entry_inspector;
use crate::screens::modals_entry::render_entry_modals;
use crate::screens::modals_unlock::render_unlock_or_view_modal;
use crate::screens::prompts::{render_logon_unlock_ui, render_prompt_pin_ui};
use crate::screens::settings::render_vault_settings_panel;
use crate::state::{
    ActiveDialog, CoreSecretDeliverer, LogonState, ManagerView, PinPromptState, SecretDeliverer,
    ThemePreference, VaultUiState,
};

const RECT_TOLERANCE: f32 = 0.5;

/// Geometry and clipping telemetry collected during a rendered GUI frame.
#[derive(Debug, Clone)]
pub struct FrameLayoutReport {
    pub screen_rect: egui::Rect,
    pub header_rect: Option<egui::Rect>,
    pub sidebar_rect: Option<egui::Rect>,
    pub central_rect: Option<egui::Rect>,
    pub modal_rects: Vec<egui::Rect>,
    pub clipped_or_empty_controls: Vec<String>,
    pub interactive_rects: Vec<(String, egui::Rect)>,
}

impl Default for FrameLayoutReport {
    fn default() -> Self {
        Self::new(egui::Rect::NOTHING)
    }
}

impl FrameLayoutReport {
    /// Initialize a layout report for the current frame screen bounds.
    pub fn new(screen_rect: egui::Rect) -> Self {
        Self {
            screen_rect,
            header_rect: None,
            sidebar_rect: None,
            central_rect: None,
            modal_rects: Vec::new(),
            clipped_or_empty_controls: Vec::new(),
            interactive_rects: Vec::new(),
        }
    }

    /// Record a top-level panel rectangle and flag empty or overflowing bounds.
    pub fn record_panel(&mut self, name: &str, rect: egui::Rect) {
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            self.clipped_or_empty_controls
                .push(format!("{name}: empty panel rect ({rect:?})"));
            return;
        }
        if !rect_inside(rect, self.screen_rect, RECT_TOLERANCE) {
            self.clipped_or_empty_controls.push(format!(
                "{name}: panel outside screen ({rect:?} vs {:?})",
                self.screen_rect
            ));
        }
    }

    /// Record a modal window rectangle and flag empty or overflowing bounds.
    pub fn record_modal(&mut self, name: &str, rect: egui::Rect) {
        self.modal_rects.push(rect);
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            self.clipped_or_empty_controls
                .push(format!("{name}: empty modal rect ({rect:?})"));
            return;
        }
        if !rect_inside(rect, self.screen_rect, RECT_TOLERANCE) {
            self.clipped_or_empty_controls.push(format!(
                "{name}: modal outside screen ({rect:?} vs {:?})",
                self.screen_rect
            ));
        }
    }

    /// Record an interactive control rectangle and verify visibility bounds.
    pub fn record_control(
        &mut self,
        ui: &egui::Ui,
        label: &str,
        rect: egui::Rect,
        inside_vertical_scroll: bool,
    ) {
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            self.interactive_rects.push((label.to_string(), rect));
            self.clipped_or_empty_controls
                .push(format!("{label}: empty control rect ({rect:?})"));
            return;
        }
        if inside_vertical_scroll {
            let clip = ui.clip_rect();
            let horiz_screen = rect.min.x >= self.screen_rect.min.x - RECT_TOLERANCE
                && rect.max.x <= self.screen_rect.max.x + RECT_TOLERANCE;
            let horiz_clip = rect.min.x >= clip.min.x - RECT_TOLERANCE
                && rect.max.x <= clip.max.x + RECT_TOLERANCE;
            if !horiz_screen || !horiz_clip {
                self.interactive_rects.push((label.to_string(), rect));
                self.clipped_or_empty_controls.push(format!(
                    "{label}: horizontally clipped ({rect:?} vs screen {:?}, clip {clip:?})",
                    self.screen_rect
                ));
                return;
            }
            let visible = rect.intersect(clip);
            if visible.width() > 0.0 && visible.height() > 0.0 {
                self.interactive_rects.push((label.to_string(), visible));
            }
        } else {
            self.interactive_rects.push((label.to_string(), rect));
            if !rect_inside(rect, self.screen_rect, RECT_TOLERANCE) {
                self.clipped_or_empty_controls.push(format!(
                    "{label}: control outside screen ({rect:?} vs {:?})",
                    self.screen_rect
                ));
            }
        }
    }
}

fn rect_inside(inner: egui::Rect, outer: egui::Rect, tolerance: f32) -> bool {
    inner.min.x >= outer.min.x - tolerance
        && inner.min.y >= outer.min.y - tolerance
        && inner.max.x <= outer.max.x + tolerance
        && inner.max.y <= outer.max.y + tolerance
}

fn close_with_clipboard_wipe(
    ctx: &egui::Context,
    needs_wipe: bool,
    closing_after_wipe: &mut bool,
) {
    clear_egui_sensitive_memory(ctx);
    if needs_wipe && !*closing_after_wipe {
        ctx.copy_text(String::new());
        *closing_after_wipe = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        ctx.request_repaint();
    } else {
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

/// `eframe::App` wrapper for Mode 1 (Desktop Vault Manager).
pub struct ManagerApp {
    pub state: VaultUiState,
    outer: Box<dyn OuterLayer>,
    deliverer: Box<dyn SecretDeliverer>,
    egui_ctx: Option<egui::Context>,
    exit_code: Arc<Mutex<i32>>,
    closing_after_wipe: bool,
    echo_clipboard_wipe: bool,
    dialog_focus_armed: bool,
    home_state: HomeListState,
}

impl ManagerApp {
    /// Construct the production manager app with `eframe` context and system backends.
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        mut state: VaultUiState,
        exit_code: Arc<Mutex<i32>>,
    ) -> Self {
        ensure_fonts_installed(&cc.egui_ctx);
        state.start_background_update_check();
        state.set_async_outer(Arc::new(DefaultOuterLayer));
        Self {
            state,
            outer: Box::new(DefaultOuterLayer),
            deliverer: Box::new(CoreSecretDeliverer),
            egui_ctx: Some(cc.egui_ctx.clone()),
            exit_code,
            closing_after_wipe: false,
            echo_clipboard_wipe: false,
            dialog_focus_armed: false,
            home_state: HomeListState::new(),
        }
    }

    /// Construct a headless manager app with injected outer-layer and delivery backends.
    pub fn new_headless(
        state: VaultUiState,
        outer: Box<dyn OuterLayer>,
        deliverer: Box<dyn SecretDeliverer>,
    ) -> Self {
        Self {
            state,
            outer,
            deliverer,
            egui_ctx: None,
            exit_code: Arc::new(Mutex::new(ExitCode::Success.as_i32())),
            closing_after_wipe: false,
            echo_clipboard_wipe: false,
            dialog_focus_armed: false,
            home_state: HomeListState::new(),
        }
    }

    /// Return the current process exit code stored by the app.
    pub fn exit_code(&self) -> i32 {
        *self.exit_code.lock().unwrap()
    }

    /// Render one manager frame and return collected geometry telemetry.
    pub fn render_manager_frame(&mut self, ctx: &egui::Context, now: Instant) -> FrameLayoutReport {
        let mut report = FrameLayoutReport::new(ctx.screen_rect());
        self.state.tick(now);
        self.state.poll_dialog_worker_at(now);

        if self.state.take_clipboard_wipe_request() {
            ctx.copy_text(String::new());
            self.echo_clipboard_wipe = true;
        } else if self.echo_clipboard_wipe {
            self.echo_clipboard_wipe = false;
            if !self.state.clipboard_dirty {
                ctx.copy_text(String::new());
            }
        }

        if self.closing_after_wipe {
            clear_egui_sensitive_memory(ctx);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return report;
        }

        if ctx.input(|i| i.viewport().close_requested()) {
            self.state.on_exit();
            let needs_wipe = self.state.take_clipboard_wipe_request();
            close_with_clipboard_wipe(ctx, needs_wipe, &mut self.closing_after_wipe);
            if self.closing_after_wipe {
                return report;
            }
        }

        if self.state.is_dialog_busy() {
            ctx.request_repaint_after(Duration::from_millis(50));
        } else if self.state.has_active_timers() {
            ctx.request_repaint_after(Duration::from_secs(1));
        }

        let palette = apply_kit_theme(ctx, self.state.theme);
        let outer_status = probe_outer_layer_status(&*self.outer);

        if matches!(self.state.active_dialog, ActiveDialog::None)
            && self.state.view == ManagerView::VaultSettings
            && ctx.input(|i| i.key_pressed(egui::Key::Escape))
        {
            self.state.view = ManagerView::Entries;
        }

        let screen = ctx.screen_rect();
        match self.state.view {
            ManagerView::VaultSettings => {
                render_vault_settings_panel(
                    ctx,
                    &mut self.state,
                    &palette,
                    &outer_status,
                    now,
                    &mut self.dialog_focus_armed,
                );
                render_status_snackbar(ctx, &mut self.state, &palette);
                report.central_rect = Some(screen);
                report.record_panel("settings_central", screen);
            }
            ManagerView::Entries => {
                render_home_screen(
                    ctx,
                    &mut self.state,
                    &mut self.home_state,
                    &palette,
                    &outer_status,
                    &mut self.dialog_focus_armed,
                );
                let header_h = 56.0_f32.min(screen.height());
                let header_rect = egui::Rect::from_min_size(
                    screen.min,
                    egui::vec2(screen.width(), header_h),
                );
                let central_rect = egui::Rect::from_min_max(
                    egui::pos2(screen.min.x, (screen.min.y + header_h).min(screen.max.y)),
                    screen.max,
                );
                report.header_rect = Some(header_rect);
                report.central_rect = Some(central_rect);
                report.record_panel("manager_header", header_rect);
                report.record_panel("manager_central", central_rect);
            }
        }

        if !matches!(self.state.active_dialog, ActiveDialog::None) {
            let handled = render_entry_modals(
                ctx,
                &mut self.state,
                &palette,
                &*self.outer,
                &mut self.dialog_focus_armed,
            );
            if !handled {
                let take_focus = std::mem::take(&mut self.dialog_focus_armed);
                render_unlock_or_view_modal(
                    ctx,
                    &mut self.state,
                    &palette,
                    &*self.outer,
                    &*self.deliverer,
                    now,
                    take_focus,
                    &mut self.dialog_focus_armed,
                );
            }
            report.record_modal("active_dialog", screen);
        } else if self.state.view == ManagerView::Entries {
            let inspector = render_entry_inspector(
                ctx,
                &mut self.state,
                &palette,
                now,
                &mut self.dialog_focus_armed,
            );
            if let Some(rect) = inspector.rect {
                report.record_modal("entry_inspector", rect);
            }
        }

        if self.state.take_clipboard_wipe_request() {
            ctx.copy_text(String::new());
            self.echo_clipboard_wipe = true;
        }

        *self.exit_code.lock().unwrap() = ExitCode::Success.as_i32();
        report
    }
}

impl eframe::App for ManagerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let _ = self.render_manager_frame(ctx, Instant::now());
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.state.on_exit();
        if let Some(ref ctx) = self.egui_ctx {
            clear_egui_sensitive_memory(ctx);
            if self.state.take_clipboard_wipe_request() {
                ctx.copy_text(String::new());
            }
        }
    }
}

/// `eframe::App` wrapper for Mode 2 (`--prompt-pin`).
pub struct PromptPinApp {
    pub state: PinPromptState,
    egui_ctx: Option<egui::Context>,
    exit_code: Arc<Mutex<i32>>,
    focus_armed: bool,
}

impl PromptPinApp {
    /// Construct the production PIN prompt app with `eframe` context.
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        state: PinPromptState,
        exit_code: Arc<Mutex<i32>>,
    ) -> Self {
        ensure_fonts_installed(&cc.egui_ctx);
        Self {
            state,
            egui_ctx: Some(cc.egui_ctx.clone()),
            exit_code,
            focus_armed: true,
        }
    }

    /// Construct a headless PIN prompt app for testing.
    pub fn new_headless(state: PinPromptState) -> Self {
        let initial_exit = state.exit_code;
        Self {
            state,
            egui_ctx: None,
            exit_code: Arc::new(Mutex::new(initial_exit)),
            focus_armed: true,
        }
    }

    /// Return the current process exit code stored by the app.
    pub fn exit_code(&self) -> i32 {
        *self.exit_code.lock().unwrap()
    }

    /// Render one prompt frame writing any submitted PIN to `writer`.
    pub fn render_prompt_frame(
        &mut self,
        ctx: &egui::Context,
        writer: &mut dyn Write,
    ) -> FrameLayoutReport {
        let mut report = FrameLayoutReport::new(ctx.screen_rect());

        if ctx.input(|i| i.viewport().close_requested()) {
            self.state.cancel();
            clear_egui_sensitive_memory(ctx);
            *self.exit_code.lock().unwrap() = self.state.exit_code;
        }

        let palette = apply_kit_theme(ctx, ThemePreference::System);
        render_prompt_pin_ui(
            ctx,
            &mut self.state,
            &palette,
            &mut self.focus_armed,
            writer,
            &mut report,
        );

        *self.exit_code.lock().unwrap() = self.state.exit_code;
        if self.state.should_close {
            clear_egui_sensitive_memory(ctx);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }

        report
    }
}

impl eframe::App for PromptPinApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let mut stdout = std::io::stdout().lock();
        let _ = self.render_prompt_frame(ctx, &mut stdout);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.state.on_exit();
        *self.exit_code.lock().unwrap() = self.state.exit_code;
        if let Some(ref ctx) = self.egui_ctx {
            clear_egui_sensitive_memory(ctx);
        }
    }
}

/// `eframe::App` wrapper for Mode 3 (`--unlock-on-logon`).
pub struct LogonUnlockApp {
    pub state: LogonState,
    outer: Box<dyn OuterLayer>,
    deliverer: Box<dyn SecretDeliverer>,
    egui_ctx: Option<egui::Context>,
    exit_code: Arc<Mutex<i32>>,
    focus_armed: bool,
}

impl LogonUnlockApp {
    /// Construct the production logon unlock app with `eframe` context and system backends.
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        mut state: LogonState,
        exit_code: Arc<Mutex<i32>>,
    ) -> Self {
        ensure_fonts_installed(&cc.egui_ctx);
        state.set_async_outer(Arc::new(DefaultOuterLayer));
        Self {
            state,
            outer: Box::new(DefaultOuterLayer),
            deliverer: Box::new(CoreSecretDeliverer),
            egui_ctx: Some(cc.egui_ctx.clone()),
            exit_code,
            focus_armed: true,
        }
    }

    /// Construct a headless logon unlock app with injected outer-layer and delivery backends.
    pub fn new_headless(
        state: LogonState,
        outer: Box<dyn OuterLayer>,
        deliverer: Box<dyn SecretDeliverer>,
    ) -> Self {
        let initial_exit = state.exit_code;
        Self {
            state,
            outer,
            deliverer,
            egui_ctx: None,
            exit_code: Arc::new(Mutex::new(initial_exit)),
            focus_armed: true,
        }
    }

    /// Construct a headless logon unlock app configured for non-blocking background workers.
    pub fn new_headless_async(mut state: LogonState, outer: Arc<dyn OuterLayer>) -> Self {
        let initial_exit = state.exit_code;
        state.set_async_outer(outer);
        Self {
            state,
            outer: Box::new(DefaultOuterLayer),
            deliverer: Box::new(CoreSecretDeliverer),
            egui_ctx: None,
            exit_code: Arc::new(Mutex::new(initial_exit)),
            focus_armed: true,
        }
    }

    /// Return the current process exit code stored by the app.
    pub fn exit_code(&self) -> i32 {
        *self.exit_code.lock().unwrap()
    }

    /// Render one logon unlock frame and return collected geometry telemetry.
    pub fn render_logon_frame(&mut self, ctx: &egui::Context, now: Instant) -> FrameLayoutReport {
        let mut report = FrameLayoutReport::new(ctx.screen_rect());
        self.state.tick(now);

        if ctx.input(|i| i.viewport().close_requested()) {
            if self.state.is_unlocking() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            } else {
                self.state.dismiss_or_cancel();
                clear_egui_sensitive_memory(ctx);
            }
        }

        let palette = apply_kit_theme(ctx, ThemePreference::System);
        render_logon_unlock_ui(
            ctx,
            &mut self.state,
            &palette,
            &mut self.focus_armed,
            &*self.outer,
            &*self.deliverer,
            &mut report,
        );

        *self.exit_code.lock().unwrap() = self.state.exit_code;
        if self.state.should_close {
            clear_egui_sensitive_memory(ctx);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }

        report
    }
}

impl eframe::App for LogonUnlockApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let _ = self.render_logon_frame(ctx, Instant::now());
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.state.on_exit();
        *self.exit_code.lock().unwrap() = self.state.exit_code;
        if let Some(ref ctx) = self.egui_ctx {
            clear_egui_sensitive_memory(ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pin_vault_core::{CoreError, SecretBytes};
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
            "mock-outer"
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

    fn raw_input(width: f32, height: f32) -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, height),
            )),
            ..Default::default()
        }
    }

    #[test]
    fn headless_manager_renders_onboarding_within_min_bounds() {
        let unique = format!(
            "pv-m3-app-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let dir = std::env::temp_dir().join(unique);
        std::fs::create_dir_all(&dir).unwrap();
        let state = VaultUiState::load(dir.clone()).unwrap();
        let mut app = ManagerApp::new_headless(state, Box::new(MockOuter), Box::new(MockDeliverer));
        let ctx = egui::Context::default();
        ensure_fonts_installed(&ctx);
        let now = Instant::now();
        let mut report = FrameLayoutReport::default();

        let _ = ctx.run(raw_input(700.0, 440.0), |ctx| {
            report = app.render_manager_frame(ctx, now);
        });

        assert!(report.header_rect.is_some());
        assert!(report.central_rect.is_some());
        assert!(
            report.clipped_or_empty_controls.is_empty(),
            "unexpected clipped controls: {:?}",
            report.clipped_or_empty_controls
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn headless_prompt_and_logon_render_within_min_bounds() {
        let ctx = egui::Context::default();
        ensure_fonts_installed(&ctx);
        let mut prompt = PromptPinApp::new_headless(PinPromptState::new(
            "Unlock Vault".to_string(),
            Some(2),
        ));
        let mut sink = Vec::new();
        let mut prompt_report = FrameLayoutReport::default();
        let _ = ctx.run(raw_input(360.0, 200.0), |ctx| {
            prompt_report = prompt.render_prompt_frame(ctx, &mut sink);
        });
        assert!(prompt_report.central_rect.is_some());
        assert!(
            prompt_report.clipped_or_empty_controls.is_empty(),
            "unexpected prompt clipped controls: {:?}",
            prompt_report.clipped_or_empty_controls
        );

        let now = Instant::now();
        let logon_state = LogonState::from_vault_result(Err(CoreError::NotFound("missing".into())), now);
        let mut logon =
            LogonUnlockApp::new_headless(logon_state, Box::new(MockOuter), Box::new(MockDeliverer));
        let mut logon_report = FrameLayoutReport::default();
        let _ = ctx.run(raw_input(360.0, 200.0), |ctx| {
            logon_report = logon.render_logon_frame(ctx, now);
        });
        assert!(logon_report.central_rect.is_some());
        assert!(
            logon_report.clipped_or_empty_controls.is_empty(),
            "unexpected logon clipped controls: {:?}",
            logon_report.clipped_or_empty_controls
        );
    }

    #[test]
    fn headless_manager_modals_and_settings_fit_min_bounds() {
        use crate::state::ManagerView;

        let unique = format!(
            "pv-m3-modals-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let dir = std::env::temp_dir().join(unique);
        std::fs::create_dir_all(&dir).unwrap();
        let state = VaultUiState::load(dir.clone()).unwrap();
        let mut app = ManagerApp::new_headless(state, Box::new(MockOuter), Box::new(MockDeliverer));
        let ctx = egui::Context::default();
        ensure_fonts_installed(&ctx);
        let now = Instant::now();

        app.state.open_add_dialog();
        let mut add_report = FrameLayoutReport::default();
        let _ = ctx.run(raw_input(700.0, 440.0), |ctx| {
            add_report = app.render_manager_frame(ctx, now);
        });
        assert_eq!(add_report.modal_rects.len(), 1);
        assert!(
            add_report.clipped_or_empty_controls.is_empty(),
            "add modal clipped: {:?}",
            add_report.clipped_or_empty_controls
        );

        app.state.close_dialog();
        app.state.view = ManagerView::VaultSettings;
        let mut settings_report = FrameLayoutReport::default();
        let _ = ctx.run(raw_input(700.0, 440.0), |ctx| {
            settings_report = app.render_manager_frame(ctx, now);
        });
        assert!(settings_report.central_rect.is_some());
        assert!(
            settings_report.clipped_or_empty_controls.is_empty(),
            "settings clipped: {:?}",
            settings_report.clipped_or_empty_controls
        );

        let _ = std::fs::remove_dir_all(dir);
    }
}
