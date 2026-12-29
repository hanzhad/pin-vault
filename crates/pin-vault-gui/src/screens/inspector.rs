//! Zone B: Option C Entry Inspector (inline detail focus card + narrow floating sheet fallback).

use std::time::Instant;

use eframe::egui::{self, Align, CornerRadius, Id, Layout, Margin, Rect, RichText, Sense, Vec2};
use pin_vault_core::meta::{SecretMetadata, VaultEntryInfo, ATTR_LOGIN, ATTR_SERVICE};

use crate::kit::icons::{paint_icon, Icon};
use crate::kit::primitives::{
    auto_clear_pill, detail_focus_card, disclosure_card, elevated_button, floating_sheet,
    icon_button, inline_copy_field, locked_note_overlay, note_block, primary_button_with_icon,
    secret_value_box, status_badge, surface_panel, tag_pill, tonal_button,
    tonal_button_with_icon, BadgeTone,
};
use crate::kit::tokens::{
    font_body_sm, font_headline_lg, font_label_md, font_label_sm, font_mono_sm, font_title_md,
    Palette, CONTROL_HEIGHT, DETAIL_CARD_MAX_WIDTH, RADIUS_MD, RADIUS_SM, SHEET_MAX_WIDTH,
    SPACE_COMPACT, SPACE_LG, SPACE_MD, SPACE_SM, SPACE_XS,
};
use crate::state::{ActiveDialog, StatusBanner, UnlockScope, VaultUiState, KIND_NOTE};

/// Outcome returned by `render_entry_inspector` and `render_inline_entry_inspector`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct InspectorOutcome {
    pub rendered: bool,
    pub closed: bool,
    pub rect: Option<Rect>,
}

/// Return whether an entry has one or more configured connected apps (receivers).
pub(crate) fn entry_has_receivers(info: &VaultEntryInfo) -> bool {
    !info.receivers.is_empty()
        || info.receiver_command.is_some()
        || info.receiver_present == Some(true)
}

/// Return the human count of connected apps for an entry.
pub(crate) fn entry_receiver_count(info: &VaultEntryInfo) -> usize {
    if !info.receivers.is_empty() {
        info.receivers.len()
    } else if info.receiver_command.is_some() || info.receiver_present == Some(true) {
        1
    } else {
        0
    }
}

/// Select a calm vector icon matching the entry's human type.
pub(crate) fn entry_icon(info: &VaultEntryInfo, is_login: bool) -> Icon {
    if is_login {
        return Icon::Person;
    }
    let kind = info.kind.as_deref().unwrap_or("");
    if kind == KIND_NOTE && !entry_has_receivers(info) {
        return Icon::Note;
    }
    let name_lc = info.name.to_ascii_lowercase();
    if kind == "database" || name_lc.contains("postgres") || name_lc.contains("db") {
        return Icon::Database;
    }
    if kind == "cloud" || name_lc.contains("aws") || name_lc.contains("gcp") {
        return Icon::Cloud;
    }
    if kind == "package" || name_lc.contains("npm") || name_lc.contains("cargo") {
        return Icon::Package;
    }
    if entry_has_receivers(info) {
        return Icon::Terminal;
    }
    Icon::Key
}

/// Build a concise human subtitle with zero technical jargon.
fn entry_subtitle(info: &VaultEntryInfo, is_login: bool, is_note: bool) -> String {
    if let Some(ref desc) = info.description {
        let trimmed = desc.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    if is_note {
        return "Secret note".to_owned();
    }
    let count = entry_receiver_count(info);
    if count == 1 {
        "1 connected app".to_owned()
    } else if count > 1 {
        format!("{count} connected apps")
    } else if is_login {
        "Login".to_owned()
    } else {
        "Secret".to_owned()
    }
}

/// Render the Option C inline `detail_focus_card` inside the right pane of wide viewports.
pub fn render_inline_entry_inspector(
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    state: &mut VaultUiState,
    p: &Palette,
    now: Instant,
    dialog_focus_armed: &mut bool,
) -> InspectorOutcome {
    let Some(info) = state.selected_entry_info().cloned() else {
        return InspectorOutcome::default();
    };

    let mut rendered_rect = None;
    egui::ScrollArea::vertical()
        .id_salt(Id::new(("inline_detail_scroll", &info.name)))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let avail_w = ui.available_width();
            let card_w = (avail_w - SPACE_LG * 2.0).clamp(260.0, DETAIL_CARD_MAX_WIDTH);
            let side_pad = ((avail_w - card_w) * 0.5).max(SPACE_MD);

            ui.add_space(SPACE_LG);
            ui.horizontal(|ui| {
                ui.add_space(side_pad);
                let inner = detail_focus_card(ui, p, card_w, |ui| {
                    render_entry_detail_contents(ctx, ui, p, state, &info, now, dialog_focus_armed);
                });
                rendered_rect = Some(inner.response.rect);
            });
            ui.add_space(SPACE_LG);
        });

    InspectorOutcome {
        rendered: true,
        closed: false,
        rect: rendered_rect,
    }
}

/// Render the narrow-viewport `floating_sheet` fallback inspector.
pub fn render_entry_inspector(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    p: &Palette,
    now: Instant,
    dialog_focus_armed: &mut bool,
) -> InspectorOutcome {
    if !state.inspector_open && state.viewed_secret.is_none() {
        return InspectorOutcome::default();
    }
    let Some(info) = state.selected_entry_info().cloned() else {
        return InspectorOutcome::default();
    };

    let is_login = state.is_login_entry(&info.name);
    let is_note = state.is_note_entry(&info.name);
    let subtitle = entry_subtitle(&info, is_login, is_note);
    let can_close = matches!(state.active_dialog, ActiveDialog::None);
    let sheet_id = Id::new("pin_vault_entry_inspector");

    let outcome = floating_sheet(
        ctx,
        p,
        sheet_id,
        &info.name,
        &subtitle,
        SHEET_MAX_WIDTH,
        can_close,
        |ui| {
            render_entry_detail_contents(ctx, ui, p, state, &info, now, dialog_focus_armed);
        },
    );

    if outcome.closed {
        state.inspector_open = false;
        state.clear_viewed_secret();
    }

    InspectorOutcome {
        rendered: true,
        closed: outcome.closed,
        rect: Some(outcome.rect),
    }
}

fn render_entry_detail_contents(
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    p: &Palette,
    state: &mut VaultUiState,
    info: &VaultEntryInfo,
    now: Instant,
    dialog_focus_armed: &mut bool,
) {
    let is_login = state.is_login_entry(&info.name);
    let is_note = state.is_note_entry(&info.name);
    let is_unlocked = state
        .viewed_secret
        .as_ref()
        .is_some_and(|v| v.entry_name == info.name);
    let has_receivers = entry_has_receivers(info);
    let icon = entry_icon(info, is_login);

    ui.spacing_mut().item_spacing.y = SPACE_LG;

    // 1. Focus card header: vector badge + title + compact pills + top-right actions.
    render_focus_header(
        ui,
        p,
        state,
        info,
        icon,
        is_login,
        is_note,
        is_unlocked,
        dialog_focus_armed,
    );

    if is_note {
        if let Some(desc) = info.description.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
            ui.add(
                egui::Label::new(RichText::new(desc).font(font_body_sm()).color(p.on_surface_variant))
                    .wrap(),
            );
        }
        render_standalone_note_section(ctx, ui, p, state, info, is_unlocked, now, dialog_focus_armed);
        return;
    }

    // 2. Copyable Service / Login fields (single-login entries only).
    let is_login_group = is_login && state.entry_secret_items(&info.name).len() > 1;
    if !is_login_group {
        let service = state
            .entry_attribute(&info.name, ATTR_SERVICE)
            .map(str::to_owned);
        let login = state
            .entry_attribute(&info.name, ATTR_LOGIN)
            .map(str::to_owned);
        if service.is_some() || login.is_some() {
            render_copyable_fields(ctx, ui, p, state, service.as_deref(), login.as_deref());
        }
    }

    // 3. Values section (masked or decrypted with auto-clear pill + note block).
    render_values_section(ctx, ui, p, state, info, is_login, is_unlocked, now, dialog_focus_armed);

    // 4. Connected apps section with single Primary "Send to apps" action.
    if has_receivers {
        if let Some(target_opt) = render_connected_apps_section(ui, p, info) {
            let scope = match target_opt {
                Some(target) => UnlockScope::EntryTarget {
                    entry: info.name.clone(),
                    target,
                },
                None => UnlockScope::Selected(info.name.clone()),
            };
            state.open_unlock_dialog(scope);
            *dialog_focus_armed = true;
        }
        render_receiver_commands_disclosure(ui, p, info);
    }
}

struct FocusHeaderActions {
    unlock: bool,
    lock: bool,
    edit: bool,
    delete: bool,
}

fn render_focus_header_actions(
    ui: &mut egui::Ui,
    p: &Palette,
    is_unlocked: bool,
    width: f32,
) -> FocusHeaderActions {
    let mut actions = FocusHeaderActions {
        unlock: false,
        lock: false,
        edit: false,
        delete: false,
    };
    ui.allocate_ui_with_layout(
        Vec2::new(width, CONTROL_HEIGHT),
        Layout::right_to_left(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            if icon_button(ui, p, Icon::Trash, "Delete entry", true).clicked() {
                actions.delete = true;
            }
            ui.add_space(SPACE_XS);
            if icon_button(ui, p, Icon::Edit, "Edit entry", true).clicked() {
                actions.edit = true;
            }
            if is_unlocked {
                ui.add_space(SPACE_XS);
                if icon_button(ui, p, Icon::Lock, "Lock", true).clicked() {
                    actions.lock = true;
                }
            }
            ui.add_space(SPACE_XS);
            if elevated_button(ui, p, Some(Icon::Unlock), "Unlock", true).clicked() {
                actions.unlock = true;
            }
        },
    );
    actions
}

#[allow(clippy::too_many_arguments)]
fn render_focus_identity(
    ui: &mut egui::Ui,
    p: &Palette,
    info: &VaultEntryInfo,
    icon: Icon,
    is_login: bool,
    is_note: bool,
    is_unlocked: bool,
    title_w: f32,
) {
    let (badge_rect, _) = ui.allocate_exact_size(Vec2::splat(48.0), Sense::hover());
    ui.painter().rect_filled(
        badge_rect,
        CornerRadius::same(RADIUS_MD),
        p.primary_container,
    );
    let icon_rect = Rect::from_center_size(badge_rect.center(), Vec2::splat(24.0));
    paint_icon(ui.painter(), icon_rect, icon, p.on_primary_container);

    ui.allocate_ui_with_layout(
        Vec2::new(title_w, 0.0),
        Layout::top_down(Align::Min),
        |ui| {
            ui.set_max_width(title_w);
            ui.spacing_mut().item_spacing.y = SPACE_XS;
            ui.add(
                egui::Label::new(
                    RichText::new(&info.name)
                        .font(font_headline_lg())
                        .color(p.on_surface),
                )
                .wrap(),
            );
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                if is_login {
                    tag_pill(ui, p, "Login");
                } else if is_note {
                    tag_pill(ui, p, "Note");
                } else if let Some(ref kind) = info.kind {
                    tag_pill(ui, p, kind);
                }
                for tag in &info.tags {
                    tag_pill(ui, p, tag);
                }
                if is_unlocked {
                    status_badge(ui, p, "Unlocked", BadgeTone::Success);
                }
            });
        },
    );
}

#[allow(clippy::too_many_arguments)]
fn render_focus_header(
    ui: &mut egui::Ui,
    p: &Palette,
    state: &mut VaultUiState,
    info: &VaultEntryInfo,
    icon: Icon,
    is_login: bool,
    is_note: bool,
    is_unlocked: bool,
    dialog_focus_armed: &mut bool,
) {
    let avail_w = ui.available_width();
    let actions_reserve = if is_unlocked { 216.0 } else { 180.0 };
    let fits_single_row = avail_w >= 48.0 + SPACE_MD * 2.0 + 120.0 + actions_reserve;

    let actions = if fits_single_row {
        let title_w = (avail_w - 48.0 - SPACE_MD * 2.0 - actions_reserve).max(120.0);
        let mut actions = FocusHeaderActions {
            unlock: false,
            lock: false,
            edit: false,
            delete: false,
        };
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = SPACE_MD;
            render_focus_identity(ui, p, info, icon, is_login, is_note, is_unlocked, title_w);
            actions = render_focus_header_actions(ui, p, is_unlocked, ui.available_width());
        });
        actions
    } else {
        let title_w = (avail_w - 48.0 - SPACE_MD).max(120.0);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = SPACE_MD;
            render_focus_identity(ui, p, info, icon, is_login, is_note, is_unlocked, title_w);
        });
        ui.add_space(SPACE_SM);
        render_focus_header_actions(ui, p, is_unlocked, avail_w)
    };

    if actions.delete {
        state.open_remove_dialog();
        *dialog_focus_armed = true;
    } else if actions.edit {
        state.open_update_dialog();
        *dialog_focus_armed = true;
    } else if actions.lock {
        state.clear_viewed_secret();
    } else if actions.unlock {
        if is_note {
            state.open_view_secret_prompt();
        } else {
            state.open_unlock_dialog(UnlockScope::Selected(info.name.clone()));
        }
        *dialog_focus_armed = true;
    }
}

#[allow(clippy::too_many_arguments)]
fn render_standalone_note_section(
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    p: &Palette,
    state: &mut VaultUiState,
    info: &VaultEntryInfo,
    is_unlocked: bool,
    now: Instant,
    dialog_focus_armed: &mut bool,
) {
    let mut open_unlock_prompt = false;
    let mut copy_note = false;

    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = SPACE_SM;
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Secret note")
                    .font(font_label_md())
                    .color(p.on_surface_variant),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if is_unlocked {
                    if let Some(ref view) = state.viewed_secret {
                        auto_clear_pill(ui, p, view.remaining_secs(now));
                    }
                } else {
                    ui.label(
                        RichText::new("30s auto-clear")
                            .font(font_label_sm())
                            .color(p.on_surface_variant),
                    );
                }
            });
        });

        if is_unlocked {
            if let Some(ref view) = state.viewed_secret {
                let can_copy = view.secret_utf8.is_some();
                let body = view
                    .secret_utf8
                    .as_ref()
                    .map(|s| s.as_str().to_owned())
                    .unwrap_or_else(|| format!("<binary note: {} bytes>", view.secret_len));
                note_block(ui, p, "Note", &body);
                ui.horizontal(|ui| {
                    if tonal_button_with_icon(ui, p, Icon::Copy, "Copy note", can_copy).clicked() {
                        copy_note = true;
                    }
                    if let Some(secs) = state.clipboard_remaining_secs(now) {
                        ui.add_space(SPACE_SM);
                        status_badge(
                            ui,
                            p,
                            &format!("Copied · clipboard clears in {secs}s"),
                            BadgeTone::Success,
                        );
                    }
                });
            }
        } else {
            let overlay = locked_note_overlay(
                ui,
                p,
                Id::new(("inspector_standalone_note_overlay", &info.name)),
                88.0,
            );
            if overlay.clicked() {
                open_unlock_prompt = true;
            }
        }
    });

    if open_unlock_prompt {
        state.open_view_secret_prompt();
        *dialog_focus_armed = true;
    } else if copy_note {
        if let Some(text) = state.copy_viewed_note(now) {
            ctx.copy_text(text);
        }
    }
}

fn render_copyable_fields(
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    p: &Palette,
    state: &mut VaultUiState,
    service: Option<&str>,
    login: Option<&str>,
) {
    let mut copied_label: Option<&'static str> = None;
    let mut copied_value: Option<String> = None;
    let avail_w = ui.available_width();

    if let (Some(svc), Some(lgn)) = (service, login) {
        if avail_w >= 540.0 && svc.chars().count() <= 24 && lgn.chars().count() <= 24 {
            let gap = SPACE_MD;
            let col_w = ((avail_w - gap) * 0.5).max(160.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                ui.allocate_ui_with_layout(
                    Vec2::new(col_w, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_min_width(col_w);
                        ui.set_max_width(col_w);
                        if inline_copy_field(ui, p, "Service", svc, "Copy service") {
                            copied_label = Some("Service");
                            copied_value = Some(svc.to_owned());
                        }
                    },
                );
                ui.allocate_ui_with_layout(
                    Vec2::new(col_w, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_min_width(col_w);
                        ui.set_max_width(col_w);
                        if inline_copy_field(ui, p, "Login", lgn, "Copy login") {
                            copied_label = Some("Login");
                            copied_value = Some(lgn.to_owned());
                        }
                    },
                );
            });
        } else {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = SPACE_SM;
                if inline_copy_field(ui, p, "Service", svc, "Copy service") {
                    copied_label = Some("Service");
                    copied_value = Some(svc.to_owned());
                }
                if inline_copy_field(ui, p, "Login", lgn, "Copy login") {
                    copied_label = Some("Login");
                    copied_value = Some(lgn.to_owned());
                }
            });
        }
    } else if let Some(svc) = service {
        if inline_copy_field(ui, p, "Service", svc, "Copy service") {
            copied_label = Some("Service");
            copied_value = Some(svc.to_owned());
        }
    } else if let Some(lgn) = login {
        if inline_copy_field(ui, p, "Login", lgn, "Copy login") {
            copied_label = Some("Login");
            copied_value = Some(lgn.to_owned());
        }
    }

    if let (Some(label), Some(value)) = (copied_label, copied_value) {
        ctx.copy_text(value);
        state.status_banner = Some(StatusBanner::info(format!("{label} copied.")));
    }
}

#[allow(clippy::too_many_arguments)]
fn render_values_section(
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    p: &Palette,
    state: &mut VaultUiState,
    info: &VaultEntryInfo,
    is_login: bool,
    is_unlocked: bool,
    now: Instant,
    dialog_focus_armed: &mut bool,
) {
    let secret_meta: Vec<SecretMetadata> = state.entry_secret_items(&info.name).to_vec();
    let is_login_group = is_login && secret_meta.len() > 1;
    let heading = if is_login_group {
        "Logins"
    } else if secret_meta.len() > 1 || (!is_login && entry_has_receivers(info)) {
        "Values"
    } else {
        "Value"
    };

    let mut toggle_reveal = false;
    let mut copy_single = false;
    let mut copy_key: Option<String> = None;
    let mut open_unlock_prompt = false;

    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = SPACE_SM;

        ui.horizontal(|ui| {
            ui.label(
                RichText::new(heading)
                    .font(font_label_md())
                    .color(p.on_surface_variant),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if is_unlocked {
                    if let Some(ref view) = state.viewed_secret {
                        auto_clear_pill(ui, p, view.remaining_secs(now));
                    }
                } else {
                    ui.label(
                        RichText::new("30s auto-clear")
                            .font(font_label_sm())
                            .color(p.on_surface_variant),
                    );
                }
            });
        });

        if is_login_group {
            let revealed = state.viewed_secret.as_ref().is_some_and(|v| v.revealed);
            let clipboard_secs = state.clipboard_remaining_secs(now);
            let note_text = state
                .viewed_secret
                .as_ref()
                .map(|v| v.note.as_str().to_owned())
                .unwrap_or_default();
            for meta_item in &secret_meta {
                surface_panel(
                    ui,
                    p.elevated_surface_fill(),
                    RADIUS_MD,
                    Margin::same(SPACE_COMPACT as i8),
                    |ui| {
                        ui.spacing_mut().item_spacing.y = SPACE_SM;
                        ui.label(
                            RichText::new(&meta_item.key)
                                .font(font_title_md())
                                .color(p.on_surface),
                        );
                        let svc = meta_item.attributes.get(ATTR_SERVICE).map(String::as_str);
                        let lgn = meta_item.attributes.get(ATTR_LOGIN).map(String::as_str);
                        if svc.is_some() || lgn.is_some() {
                            render_copyable_fields(ctx, ui, p, state, svc, lgn);
                        }
                        if is_unlocked {
                            let view_item = state
                                .viewed_secret
                                .as_ref()
                                .and_then(|v| v.secrets.iter().find(|s| s.key == meta_item.key));
                            if let Some(item) = view_item {
                                let can_copy = item.secret_utf8.is_some();
                                let val_str = item
                                    .secret_utf8
                                    .as_ref()
                                    .map(|s| s.as_str().to_owned())
                                    .unwrap_or_else(|| {
                                        format!("<binary value: {} bytes>", item.secret_len)
                                    });
                                let act = secret_value_box(
                                    ui, p, "Password", &val_str, revealed, true, can_copy,
                                );
                                if act.toggle_reveal {
                                    toggle_reveal = true;
                                }
                                if act.copy {
                                    copy_key = Some(item.key.clone());
                                }
                            } else {
                                let act = secret_value_box(ui, p, "Password", "", false, true, false);
                                if act.toggle_reveal {
                                    open_unlock_prompt = true;
                                }
                            }
                        } else {
                            let act = secret_value_box(ui, p, "Password", "", false, true, false);
                            if act.toggle_reveal {
                                open_unlock_prompt = true;
                            }
                        }
                    },
                );
            }
            if is_unlocked {
                if let Some(secs) = clipboard_secs {
                    status_badge(
                        ui,
                        p,
                        &format!("Copied · clipboard clears in {secs}s"),
                        BadgeTone::Success,
                    );
                }
                if !note_text.is_empty() {
                    note_block(ui, p, "Note", &note_text);
                }
            }
        } else if is_unlocked {
            if let Some(ref view) = state.viewed_secret {
                let revealed = view.revealed;
                let note_text = view.note.as_str().to_owned();
                let clipboard_secs = state.clipboard_remaining_secs(now);

                if view.secrets.len() > 1 {
                    for item in &view.secrets {
                        let item_can_copy = item.secret_utf8.is_some();
                        let val_str = item
                            .secret_utf8
                            .as_ref()
                            .map(|s| s.as_str().to_owned())
                            .unwrap_or_else(|| {
                                format!("<binary value: {} bytes>", item.secret_len)
                            });
                        let act = secret_value_box(
                            ui,
                            p,
                            &item.key,
                            &val_str,
                            revealed,
                            true,
                            item_can_copy,
                        );
                        if act.toggle_reveal {
                            toggle_reveal = true;
                        }
                        if act.copy {
                            copy_key = Some(item.key.clone());
                        }
                        if !item_can_copy {
                            ui.add(
                                egui::Label::new(
                                    RichText::new("Binary value cannot be copied.")
                                        .font(font_body_sm())
                                        .color(p.warning),
                                )
                                .wrap(),
                            );
                        }
                        let item_note = item.note.as_str();
                        if !item_note.is_empty() {
                            note_block(ui, p, "Note", item_note);
                        }
                    }
                } else {
                    let can_copy = view.secret_utf8.is_some();
                    let label = if is_login {
                        "Password"
                    } else if let Some(first) = secret_meta.first() {
                        first.key.as_str()
                    } else {
                        "Secret value"
                    };
                    let val_str = view
                        .secret_utf8
                        .as_ref()
                        .map(|s| s.as_str().to_owned())
                        .unwrap_or_else(|| format!("<binary value: {} bytes>", view.secret_len));
                    let act = secret_value_box(
                        ui,
                        p,
                        label,
                        &val_str,
                        revealed,
                        true,
                        can_copy,
                    );
                    if act.toggle_reveal {
                        toggle_reveal = true;
                    }
                    if act.copy {
                        copy_single = true;
                    }
                    if !can_copy {
                        ui.add(
                            egui::Label::new(
                                RichText::new("Binary value cannot be copied.")
                                    .font(font_body_sm())
                                    .color(p.warning),
                            )
                            .wrap(),
                        );
                    }
                }

                if let Some(secs) = clipboard_secs {
                    status_badge(
                        ui,
                        p,
                        &format!("Copied · clipboard clears in {secs}s"),
                        BadgeTone::Success,
                    );
                }

                if !note_text.is_empty() {
                    note_block(ui, p, "Note", &note_text);
                }
            }
        } else {
            let label = if is_login {
                "Password"
            } else if secret_meta.len() == 1 {
                secret_meta[0].key.as_str()
            } else {
                "Secret value"
            };
            let act = secret_value_box(ui, p, label, "", false, true, false);
            if act.toggle_reveal {
                open_unlock_prompt = true;
            }
            if secret_meta.len() >= 2 {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                    for item in &secret_meta {
                        tag_pill(ui, p, &item.key);
                    }
                });
            }
        }
    });

    if open_unlock_prompt {
        state.open_view_secret_prompt();
        *dialog_focus_armed = true;
    } else if toggle_reveal {
        state.toggle_reveal_secret(now);
    } else if let Some(key) = copy_key {
        if let Some(text) = state.copy_viewed_secret_key(&key, now) {
            ctx.copy_text(text);
        }
    } else if copy_single {
        if let Some(text) = state.copy_viewed_secret(now) {
            ctx.copy_text(text);
        }
    }
}

fn render_connected_apps_section(
    ui: &mut egui::Ui,
    p: &Palette,
    info: &VaultEntryInfo,
) -> Option<Option<String>> {
    let mut trigger: Option<Option<String>> = None;

    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = SPACE_COMPACT;

        ui.horizontal(|ui| {
            let left_w = (ui.available_width() - 160.0).max(120.0);
            ui.vertical(|ui| {
                ui.set_max_width(left_w);
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(
                    RichText::new("Connected apps")
                        .font(font_title_md())
                        .color(p.on_surface),
                );
                ui.add(
                    egui::Label::new(
                        RichText::new("Pipe values directly on unlock without using the clipboard")
                            .font(font_body_sm())
                            .color(p.on_surface_variant),
                    )
                    .wrap(),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if primary_button_with_icon(ui, p, Icon::Send, "Send to apps", true).clicked() {
                    trigger = Some(None);
                }
            });
        });

        if !info.receivers.is_empty() {
            let avail_w = ui.available_width();
            if avail_w >= 460.0 && info.receivers.len() >= 2 {
                let gap = SPACE_COMPACT;
                let col_w = ((avail_w - gap) * 0.5).max(180.0);
                for pair in info.receivers.chunks(2) {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for recv in pair {
                            let label = if recv.target.is_empty() {
                                "Default app"
                            } else {
                                recv.target.as_str()
                            };
                            ui.allocate_ui_with_layout(
                                Vec2::new(col_w, 0.0),
                                Layout::top_down(Align::Min),
                                |ui| {
                                    ui.set_min_width(col_w);
                                    ui.set_max_width(col_w);
                                    if render_app_tile(ui, p, label, !recv.target.is_empty()) {
                                        trigger = Some(Some(recv.target.clone()));
                                    }
                                },
                            );
                        }
                    });
                }
            } else {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = SPACE_SM;
                    for recv in &info.receivers {
                        let label = if recv.target.is_empty() {
                            "Default app"
                        } else {
                            recv.target.as_str()
                        };
                        if render_app_tile(ui, p, label, !recv.target.is_empty()) {
                            trigger = Some(Some(recv.target.clone()));
                        }
                    }
                });
            }
        } else if let Some(ref target) = info.receiver_target {
            let _ = render_app_tile(ui, p, target, false);
        }
    });

    trigger
}

fn render_app_tile(ui: &mut egui::Ui, p: &Palette, label: &str, can_send_single: bool) -> bool {
    let mut clicked = false;
    surface_panel(
        ui,
        p.field_fill(),
        RADIUS_MD,
        Margin::symmetric(SPACE_MD as i8, SPACE_COMPACT as i8),
        |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(CONTROL_HEIGHT);
                ui.spacing_mut().item_spacing.x = 0.0;
                let right_reserve = if can_send_single { 76.0 } else { 68.0 };
                let label_w =
                    (ui.available_width() - 18.0 - SPACE_SM * 2.0 - right_reserve).max(60.0);
                let (ic_rect, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                paint_icon(ui.painter(), ic_rect, Icon::Terminal, p.primary);
                ui.add_space(SPACE_SM);
                let label_resp = ui
                    .allocate_ui_with_layout(
                        Vec2::new(label_w, 20.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.set_max_width(label_w);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(label)
                                        .font(font_title_md())
                                        .color(p.on_surface),
                                )
                                .truncate(),
                            )
                        },
                    )
                    .inner;
                if label.chars().count() > 16 {
                    label_resp.on_hover_text(label);
                }
                ui.add_space(SPACE_SM);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if can_send_single {
                        if tonal_button(ui, p, "Send", true).clicked() {
                            clicked = true;
                        }
                    } else {
                        status_badge(ui, p, "Ready", BadgeTone::Success);
                    }
                });
            });
        },
    );
    clicked
}

fn render_receiver_commands_disclosure(ui: &mut egui::Ui, p: &Palette, info: &VaultEntryInfo) {
    let mut commands: Vec<&str> = info
        .receivers
        .iter()
        .map(|r| r.command.trim())
        .filter(|c| !c.is_empty())
        .collect();
    if commands.is_empty() {
        if let Some(cmd) = info.receiver_command.as_deref().map(str::trim) {
            if !cmd.is_empty() {
                commands.push(cmd);
            }
        }
    }
    if commands.is_empty() {
        return;
    }

    let disc_id = Id::new(("inspector_receiver_commands", &info.name));
    let mut expanded = ui
        .ctx()
        .data_mut(|d| d.get_temp::<bool>(disc_id).unwrap_or(false));
    let summary = if commands.len() == 1 {
        "1 command".to_owned()
    } else {
        format!("{} commands", commands.len())
    };

    disclosure_card(
        ui,
        p,
        disc_id,
        Icon::Terminal,
        "Commands",
        &summary,
        &mut expanded,
        |ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = SPACE_XS;
                for cmd in &commands {
                    surface_panel(
                        ui,
                        p.elevated_surface_fill(),
                        RADIUS_SM,
                        Margin::symmetric(SPACE_SM as i8, SPACE_XS as i8),
                        |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(*cmd)
                                        .font(font_mono_sm())
                                        .color(p.on_surface_variant),
                                )
                                .wrap()
                                .selectable(true),
                            );
                        },
                    );
                }
            });
        },
    );

    ui.ctx().data_mut(|d| d.insert_temp(disc_id, expanded));
}
