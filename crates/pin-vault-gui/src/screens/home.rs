//! Zone B: Option C Mode 1 Home screen (borderless tonal Master-Detail workspace + empty vault).

use std::time::Instant;

use eframe::egui::{self, Align, Id, Layout, Margin, Rect, RichText, Sense, Vec2};
use pin_vault_core::meta::{VaultEntryInfo, ATTR_LOGIN, ATTR_SERVICE};

use crate::errors::OuterLayerStatus;
use crate::kit::icons::{draw_brand_emblem, paint_icon, Icon};
use crate::kit::primitives::{
    alert_banner, detail_focus_card, elevated_button, filter_chip_strip, header_bar, icon_button,
    master_list_row, master_list_surface, primary_button, primary_button_with_icon, search_pill,
    secondary_button, snackbar, surface_panel, tonal_button, AlertTone, SnackbarTone,
};
use crate::kit::tokens::{
    font_body_md, font_body_sm, font_headline_lg, font_headline_sm, font_label_md, font_title_md,
    Palette, EMPTY_CARD_MAX_WIDTH, MASTER_LIST_WIDTH, SPACE_COMPACT, SPACE_LG, SPACE_MD, SPACE_SM,
    SPACE_XL, SPACE_XS,
};
use crate::screens::inspector::{
    entry_has_receivers, entry_icon, entry_receiver_count, render_inline_entry_inspector,
};
use crate::state::{ActiveDialog, BannerKind, HomeTab, ManagerView, UnlockScope, VaultUiState};
use crate::update_check::format_display_version;

/// Viewport width threshold for switching between wide Master-Detail and narrow single-column.
pub const WIDE_MASTER_DETAIL_MIN_WIDTH: f32 = 860.0;

/// Single-row quick filter chip selection for Option C master list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MasterFilter {
    #[default]
    All,
    Apps,
    Logins,
    Notes,
}

impl MasterFilter {
    const LABELS: [&'static str; 4] = ["All", "Apps", "Logins", "Notes"];

    fn index(self) -> usize {
        match self {
            Self::All => 0,
            Self::Apps => 1,
            Self::Logins => 2,
            Self::Notes => 3,
        }
    }

    fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Apps,
            2 => Self::Logins,
            3 => Self::Notes,
            _ => Self::All,
        }
    }
}

/// Persistent Home list scroll, filter, and keyboard focus state.
#[derive(Debug, Clone, Default)]
pub struct HomeListState {
    pub scroll_offset: f32,
    pub focused_index: Option<usize>,
    pub master_filter: MasterFilter,
    scroll_reset_pending: bool,
    last_filter_key: (String, Option<String>, Option<String>, HomeTab, MasterFilter),
}

impl HomeListState {
    /// Create a fresh Home list state starting at scroll offset 0.
    pub fn new() -> Self {
        Self::default()
    }

    /// Request a scroll reset to offset 0 on the next rendered frame.
    pub fn request_scroll_reset(&mut self) {
        self.scroll_offset = 0.0;
        self.scroll_reset_pending = true;
    }

    /// Return entries matching the active search text, tag filter, and Option C chip filter.
    pub fn filtered_master_entries<'a>(&self, state: &'a VaultUiState) -> Vec<&'a VaultEntryInfo> {
        state
            .filtered_entries()
            .into_iter()
            .filter(|entry| match self.master_filter {
                MasterFilter::All => true,
                MasterFilter::Apps => entry_has_receivers(entry),
                MasterFilter::Logins => state.is_login_entry(&entry.name),
                MasterFilter::Notes => state.is_note_entry(&entry.name),
            })
            .collect()
    }

    /// Detect search or filter changes, reset scroll offset, and clamp focus to `[0, count - 1]`.
    pub fn sync_filter_and_clamp(&mut self, state: &mut VaultUiState) -> bool {
        let key = (
            state.search_text.clone(),
            state.tag_filter.clone(),
            state.kind_filter.clone(),
            state.active_tab,
            self.master_filter,
        );
        let changed = key != self.last_filter_key;
        if changed {
            self.last_filter_key = key;
            self.request_scroll_reset();
        }

        let filtered_names: Vec<String> = self
            .filtered_master_entries(state)
            .into_iter()
            .map(|e| e.name.clone())
            .collect();
        let count = filtered_names.len();

        if count == 0 {
            self.focused_index = None;
            return changed;
        }

        let clamped = match self.focused_index {
            Some(idx) => idx.min(count - 1),
            None => state
                .selected_entry
                .as_deref()
                .and_then(|sel| filtered_names.iter().position(|n| n == sel))
                .unwrap_or(0),
        };
        self.focused_index = Some(clamped);

        let selected_visible = state
            .selected_entry
            .as_deref()
            .is_some_and(|sel| filtered_names.iter().any(|n| n == sel));
        if changed || !selected_visible {
            state.selected_entry = Some(filtered_names[clamped].clone());
        }

        changed
    }
}

fn search_pill_id() -> Id {
    Id::new("home_search_pill")
}

fn entry_row_subtitle(state: &VaultUiState, entry: &VaultEntryInfo) -> String {
    if state.is_note_entry(&entry.name) {
        if let Some(ref desc) = entry.description {
            let trimmed = desc.trim();
            if !trimmed.is_empty() {
                return trimmed.to_owned();
            }
        }
        return "Secret note".to_owned();
    }
    if state.is_login_entry(&entry.name) {
        let count = state.entry_secret_items(&entry.name).len();
        if count > 1 {
            return format!("{count} logins");
        }
        if let Some(login) = state.entry_attribute(&entry.name, ATTR_LOGIN) {
            if !login.trim().is_empty() {
                return login.to_owned();
            }
        }
        if let Some(svc) = state.entry_attribute(&entry.name, ATTR_SERVICE) {
            if !svc.trim().is_empty() {
                return svc.to_owned();
            }
        }
        return "Login".to_owned();
    }
    let r_count = entry_receiver_count(entry);
    if r_count == 1 {
        return "1 connected app".to_owned();
    }
    if r_count > 1 {
        return format!("{r_count} connected apps");
    }
    let s_count = state.entry_secret_items(&entry.name).len();
    if s_count > 1 {
        return format!("{s_count} values");
    }
    if let Some(ref desc) = entry.description {
        let trimmed = desc.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    if let Some(ref kind) = entry.kind {
        return kind.clone();
    }
    "Secret".to_owned()
}

/// Render the borderless tonal top header bar (used on narrow single-column viewports).
pub fn render_header(
    ui: &mut egui::Ui,
    state: &mut VaultUiState,
    p: &Palette,
    dialog_focus_armed: &mut bool,
) {
    header_bar(ui, p, |ui| {
        ui.horizontal(|ui| {
            draw_brand_emblem(ui, 28.0, p);
            ui.add_space(SPACE_SM);
            ui.label(
                RichText::new("pin-vault")
                    .font(font_headline_sm())
                    .color(p.on_surface),
            );

            if state.view != ManagerView::VaultSettings {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icon_button(ui, p, Icon::Settings, "Settings", true).clicked() {
                        state.view = ManagerView::VaultSettings;
                        state.tag_overflow_open = false;
                    }
                    if !state.entries.is_empty() {
                        ui.add_space(SPACE_XS);
                        if icon_button(ui, p, Icon::Plus, "Add", true).clicked() {
                            state.open_add_dialog();
                            *dialog_focus_armed = true;
                        }
                        ui.add_space(SPACE_XS);
                        if primary_button(ui, p, "Unlock all", true).clicked() {
                            state.open_unlock_dialog(UnlockScope::All);
                            *dialog_focus_armed = true;
                        }
                    }
                });
            }
        });
    });
}

/// Render the borderless tonal update notification strip when an update is available.
pub fn render_update_strip(
    _ctx: &egui::Context,
    ui: &mut egui::Ui,
    state: &mut VaultUiState,
    p: &Palette,
) {
    let Some(version) = state.available_update.clone() else {
        return;
    };
    if state.update_dismissed {
        return;
    }

    let mut trigger_update = false;
    let mut dismiss = false;

    surface_panel(
        ui,
        p.secondary_container,
        0,
        Margin::symmetric(SPACE_LG as i8, SPACE_SM as i8),
        |ui| {
            ui.horizontal(|ui| {
                let (ic_rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                paint_icon(ui.painter(), ic_rect, Icon::Info, p.on_secondary_container);
                ui.add_space(SPACE_SM);
                ui.label(
                    RichText::new(format!(
                        "Update {} available",
                        format_display_version(&version)
                    ))
                    .font(font_label_md())
                    .color(p.on_secondary_container),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icon_button(ui, p, Icon::Close, "Dismiss update notice", true).clicked() {
                        dismiss = true;
                    }
                    ui.add_space(SPACE_SM);
                    if secondary_button(ui, p, "Update", true).clicked() {
                        trigger_update = true;
                    }
                });
            });
        },
    );

    if dismiss {
        state.update_dismissed = true;
    }
    if trigger_update {
        state.pending_update_launch = Some(true);
    }
}

/// Render Option C empty-vault onboarding card with shield emblem and single Primary CTA.
pub fn render_onboarding(
    ui: &mut egui::Ui,
    state: &mut VaultUiState,
    p: &Palette,
    outer_status: &OuterLayerStatus,
    dialog_focus_armed: &mut bool,
) {
    egui::ScrollArea::vertical()
        .id_salt(Id::new("home_onboarding_scroll"))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let avail = ui.available_rect_before_wrap();
            let card_w = (avail.width() - SPACE_XL * 2.0).clamp(240.0, EMPTY_CARD_MAX_WIDTH);
            let left = (avail.width() - card_w).max(0.0) * 0.5;
            let top_pad = ((avail.height() - 320.0) * 0.4).clamp(SPACE_LG, 120.0);

            ui.add_space(top_pad);
            ui.horizontal(|ui| {
                ui.add_space(left);
                detail_focus_card(ui, p, card_w, |ui| {
                    ui.vertical_centered(|ui| {
                        draw_brand_emblem(ui, 64.0, p);
                        ui.add_space(SPACE_LG);
                        ui.label(
                            RichText::new("Your local vault is ready")
                                .font(font_headline_lg())
                                .color(p.on_surface),
                        );
                        ui.add_space(SPACE_SM);
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    "Everything stays encrypted on this device with zero cloud or network access.",
                                )
                                .font(font_body_md())
                                .color(p.on_surface_variant),
                            )
                            .wrap(),
                        );

                        if !outer_status.ready {
                            ui.add_space(SPACE_MD);
                            let msg = outer_status
                                .guidance
                                .as_deref()
                                .unwrap_or(outer_status.summary.as_str());
                            alert_banner(ui, p, AlertTone::Warning, msg);
                        }

                        ui.add_space(SPACE_LG);
                        if primary_button_with_icon(ui, p, Icon::Plus, "Add first secret", true)
                            .clicked()
                        {
                            state.open_add_dialog();
                            *dialog_focus_armed = true;
                        }
                    });
                });
            });
            ui.add_space(SPACE_LG);
        });
}

fn render_master_sidebar(
    ui: &mut egui::Ui,
    state: &mut VaultUiState,
    home_state: &mut HomeListState,
    p: &Palette,
    width: f32,
    wide_mode: bool,
    dialog_focus_armed: &mut bool,
) {
    let selected_has_primary_cta = wide_mode
        && state
            .selected_entry_info()
            .is_some_and(entry_has_receivers);

    master_list_surface(ui, p, width, |ui| {
        ui.spacing_mut().item_spacing.y = SPACE_MD;

        // Compact sidebar header.
        ui.horizontal(|ui| {
            draw_brand_emblem(ui, 28.0, p);
            ui.add_space(SPACE_SM);
            ui.label(
                RichText::new("pin-vault")
                    .font(font_headline_sm())
                    .color(p.on_surface),
            );

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, p, Icon::Settings, "Settings", true).clicked() {
                    state.view = ManagerView::VaultSettings;
                    state.tag_overflow_open = false;
                }
                if !state.entries.is_empty() {
                    ui.add_space(SPACE_XS);
                    if icon_button(ui, p, Icon::Plus, "Add", true).clicked() {
                        state.open_add_dialog();
                        *dialog_focus_armed = true;
                    }
                    ui.add_space(SPACE_XS);
                    let unlock_clicked = if selected_has_primary_cta {
                        elevated_button(ui, p, None, "Unlock all", true).clicked()
                    } else {
                        primary_button(ui, p, "Unlock all", true).clicked()
                    };
                    if unlock_clicked {
                        state.open_unlock_dialog(UnlockScope::All);
                        *dialog_focus_armed = true;
                    }
                }
            });
        });

        // Search input.
        if state.entries.is_empty() {
            ui.add_enabled_ui(false, |ui| {
                let mut empty_query = String::new();
                let _ = search_pill(ui, p, search_pill_id(), &mut empty_query, "Search entries...");
            });
            ui.add_space(SPACE_XL);
            ui.vertical_centered(|ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new("No entries in your vault yet.")
                            .font(font_body_sm())
                            .color(p.on_surface_variant),
                    )
                    .wrap(),
                );
            });
            return;
        }

        let search_resp = search_pill(
            ui,
            p,
            search_pill_id(),
            &mut state.search_text,
            "Search entries...",
        );
        if search_resp.changed {
            home_state.sync_filter_and_clamp(state);
        }

        // Single-row filter chip strip: All | Apps | Logins | Notes.
        if let Some(idx) = filter_chip_strip(
            ui,
            p,
            &MasterFilter::LABELS,
            home_state.master_filter.index(),
        ) {
            let next = MasterFilter::from_index(idx);
            if next != home_state.master_filter {
                home_state.master_filter = next;
                state.active_tab = match next {
                    MasterFilter::Logins => HomeTab::Logins,
                    MasterFilter::Notes => HomeTab::Notes,
                    MasterFilter::All | MasterFilter::Apps => HomeTab::Secrets,
                };
                home_state.sync_filter_and_clamp(state);
            }
        }

        render_entry_list_scroll(ui, state, home_state, p, wide_mode);
    });
}

fn render_entry_list_scroll(
    ui: &mut egui::Ui,
    state: &mut VaultUiState,
    home_state: &mut HomeListState,
    p: &Palette,
    wide_mode: bool,
) {
    let mut scroll = egui::ScrollArea::vertical()
        .id_salt(Id::new("home_entries_scroll"))
        .auto_shrink([false, false]);
    if home_state.scroll_reset_pending {
        scroll = scroll.vertical_scroll_offset(0.0);
        home_state.scroll_reset_pending = false;
    }

    let filtered: Vec<VaultEntryInfo> = home_state
        .filtered_master_entries(state)
        .into_iter()
        .cloned()
        .collect();

    let mut clicked_row: Option<(usize, String)> = None;
    let mut clear_filters = false;

    let scroll_out = scroll.show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;

        if filtered.is_empty() {
            ui.add_space(SPACE_MD);
            ui.vertical_centered(|ui| {
                let (ic_rect, _) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::hover());
                paint_icon(ui.painter(), ic_rect, Icon::Search, p.on_surface_variant);
                ui.add_space(SPACE_SM);
                ui.label(
                    RichText::new("No matching entries")
                        .font(font_title_md())
                        .color(p.on_surface),
                );
                ui.add_space(SPACE_XS);
                ui.add(
                    egui::Label::new(
                        RichText::new("Try another search term or clear filters.")
                            .font(font_body_sm())
                            .color(p.on_surface_variant),
                    )
                    .wrap(),
                );
                ui.add_space(SPACE_COMPACT);
                if tonal_button(ui, p, "Clear filters", true).clicked() {
                    clear_filters = true;
                }
            });
        } else {
            for (idx, entry) in filtered.iter().enumerate() {
                let selected = if wide_mode {
                    state.selected_entry.as_deref() == Some(entry.name.as_str())
                } else {
                    home_state.focused_index == Some(idx)
                };
                let is_login = state.is_login_entry(&entry.name);
                let icon = entry_icon(entry, is_login);
                let subtitle = entry_row_subtitle(state, entry);
                if master_list_row(ui, p, icon, &entry.name, &subtitle, selected).clicked() {
                    clicked_row = Some((idx, entry.name.clone()));
                }
            }
        }
        ui.add_space(SPACE_LG);
    });

    home_state.scroll_offset = scroll_out.state.offset.y;

    if let Some((idx, name)) = clicked_row {
        home_state.focused_index = Some(idx);
        state.select_entry(Some(name));
        if !wide_mode {
            state.inspector_open = true;
        }
    }
    if clear_filters {
        state.search_text.clear();
        state.tag_filter = None;
        state.kind_filter = None;
        state.tag_overflow_open = false;
        home_state.master_filter = MasterFilter::All;
        state.active_tab = HomeTab::Secrets;
        home_state.sync_filter_and_clamp(state);
    }
}

/// Render narrow-viewport single-column list (`< 860px`).
pub fn render_home_list(
    _ctx: &egui::Context,
    ui: &mut egui::Ui,
    state: &mut VaultUiState,
    home_state: &mut HomeListState,
    p: &Palette,
) {
    home_state.sync_filter_and_clamp(state);
    let inner_w = (ui.available_width() - SPACE_MD * 2.0).max(220.0);

    egui::Frame::NONE
        .inner_margin(Margin::symmetric(SPACE_MD as i8, 0))
        .show(ui, |ui| {
            ui.set_min_width(inner_w);
            ui.set_max_width(inner_w);
            ui.spacing_mut().item_spacing.y = SPACE_COMPACT;

            ui.add_space(SPACE_MD);
            let search_resp = search_pill(
                ui,
                p,
                search_pill_id(),
                &mut state.search_text,
                "Search entries...",
            );
            if search_resp.changed {
                home_state.sync_filter_and_clamp(state);
            }

            if let Some(idx) = filter_chip_strip(
                ui,
                p,
                &MasterFilter::LABELS,
                home_state.master_filter.index(),
            ) {
                let next = MasterFilter::from_index(idx);
                if next != home_state.master_filter {
                    home_state.master_filter = next;
                    state.active_tab = match next {
                        MasterFilter::Logins => HomeTab::Logins,
                        MasterFilter::Notes => HomeTab::Notes,
                        MasterFilter::All | MasterFilter::Apps => HomeTab::Secrets,
                    };
                    home_state.sync_filter_and_clamp(state);
                }
            }

            render_entry_list_scroll(ui, state, home_state, p, false);
        });
}

/// Render the transient floating bottom Snackbar when a status banner is active.
pub fn render_status_snackbar(ctx: &egui::Context, state: &mut VaultUiState, p: &Palette) {
    let Some(banner) = state.status_banner.clone() else {
        return;
    };
    let tone = match banner.kind {
        BannerKind::Info => SnackbarTone::Neutral,
        BannerKind::Success => SnackbarTone::Success,
        BannerKind::Error => SnackbarTone::Error,
    };
    if snackbar(
        ctx,
        p,
        Id::new("home_status_snackbar"),
        tone,
        &banner.message,
        true,
    ) {
        state.status_banner = None;
    }
}

fn handle_home_shortcuts(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    home_state: &mut HomeListState,
    dialog_focus_armed: &mut bool,
) {
    if !matches!(state.active_dialog, ActiveDialog::None) || state.view != ManagerView::Entries {
        return;
    }

    let search_focused = ctx.memory(|m| m.has_focus(search_pill_id()));
    let wants_kb = ctx.wants_keyboard_input();

    let (esc, ctrl_k, slash, ctrl_n, ctrl_u, down, up) = ctx.input(|i| {
        (
            i.key_pressed(egui::Key::Escape),
            i.modifiers.command && i.key_pressed(egui::Key::K),
            !wants_kb && i.key_pressed(egui::Key::Slash),
            i.modifiers.command && i.key_pressed(egui::Key::N),
            i.modifiers.command && i.key_pressed(egui::Key::U),
            !search_focused && i.key_pressed(egui::Key::ArrowDown),
            !search_focused && i.key_pressed(egui::Key::ArrowUp),
        )
    });

    if esc {
        if state.tag_overflow_open {
            state.tag_overflow_open = false;
        } else if state.inspector_open || state.viewed_secret.is_some() {
            state.inspector_open = false;
            state.clear_viewed_secret();
        } else if !state.search_text.is_empty() {
            state.search_text.clear();
            home_state.sync_filter_and_clamp(state);
        }
    } else if !state.entries.is_empty() && (ctrl_k || slash) {
        ctx.memory_mut(|m| m.request_focus(search_pill_id()));
    } else if ctrl_n {
        state.open_add_dialog();
        *dialog_focus_armed = true;
    } else if ctrl_u && !state.entries.is_empty() {
        state.open_unlock_dialog(UnlockScope::All);
        *dialog_focus_armed = true;
    } else if (down || up) && !state.entries.is_empty() {
        let filtered: Vec<String> = home_state
            .filtered_master_entries(state)
            .into_iter()
            .map(|e| e.name.clone())
            .collect();
        if !filtered.is_empty() {
            let cur = home_state.focused_index.unwrap_or(0).min(filtered.len() - 1);
            let next = if down {
                (cur + 1).min(filtered.len() - 1)
            } else {
                cur.saturating_sub(1)
            };
            home_state.focused_index = Some(next);
            state.select_entry(Some(filtered[next].clone()));
        }
    }
}

/// Render the full Option C manager workspace (wide two-column Master-Detail or narrow fallback).
/// Returns the inline inspector rect when rendered side-by-side on wide viewports.
pub fn render_manager_workspace(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    home_state: &mut HomeListState,
    p: &Palette,
    outer_status: &OuterLayerStatus,
    now: Instant,
    dialog_focus_armed: &mut bool,
) -> (bool, Option<Rect>) {
    handle_home_shortcuts(ctx, state, home_state, dialog_focus_armed);
    home_state.sync_filter_and_clamp(state);

    let wide_mode = ctx.screen_rect().width() >= WIDE_MASTER_DETAIL_MIN_WIDTH;
    let mut inline_detail_rect = None;

    egui::CentralPanel::default()
        .frame(egui::Frame::NONE.fill(p.surface))
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            render_update_strip(ctx, ui, state, p);

            if wide_mode {
                let avail = ui.available_rect_before_wrap();
                let left_w = MASTER_LIST_WIDTH.min(avail.width() * 0.42);
                let right_w = (avail.width() - left_w).max(260.0);

                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::ZERO;
                    ui.allocate_ui_with_layout(
                        Vec2::new(left_w, avail.height()),
                        Layout::top_down(Align::Min),
                        |ui| {
                            render_master_sidebar(
                                ui,
                                state,
                                home_state,
                                p,
                                left_w,
                                true,
                                dialog_focus_armed,
                            );
                        },
                    );
                    ui.allocate_ui_with_layout(
                        Vec2::new(right_w, avail.height()),
                        Layout::top_down(Align::Min),
                        |ui| {
                            if state.entries.is_empty() {
                                render_onboarding(ui, state, p, outer_status, dialog_focus_armed);
                            } else {
                                let out = render_inline_entry_inspector(
                                    ctx,
                                    ui,
                                    state,
                                    p,
                                    now,
                                    dialog_focus_armed,
                                );
                                inline_detail_rect = out.rect;
                            }
                        },
                    );
                });
            } else {
                render_header(ui, state, p, dialog_focus_armed);
                if state.entries.is_empty() {
                    render_onboarding(ui, state, p, outer_status, dialog_focus_armed);
                } else {
                    render_home_list(ctx, ui, state, home_state, p);
                }
            }
        });

    render_status_snackbar(ctx, state, p);
    (wide_mode, inline_detail_rect)
}

/// Compatibility entry point rendering the Home screen without an inline inspector.
pub fn render_home_screen(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    home_state: &mut HomeListState,
    p: &Palette,
    outer_status: &OuterLayerStatus,
    dialog_focus_armed: &mut bool,
) {
    let _ = render_manager_workspace(
        ctx,
        state,
        home_state,
        p,
        outer_status,
        Instant::now(),
        dialog_focus_armed,
    );
}
