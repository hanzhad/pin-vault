use std::time::Instant;

use eframe::egui::{self, Color32, CornerRadius, Margin, Shadow, Stroke};
use pin_vault_core::meta::VaultEntryInfo;
use pin_vault_core::OuterLayer;

use crate::app::FrameLayoutReport;
use crate::errors::{probe_outer_layer_status, OuterLayerStatus};
use crate::icon::draw_brand_emblem;
use crate::state::{
    ActiveDialog, BannerKind, EntryUnlockOutcome, ManagerView, ThemePreference, UnlockScope,
    VaultUiState, SECRET_AUTO_CLEAR_DURATION,
};
use crate::theme::{
    ThemePalette, BODY_MEDIUM_SIZE, BODY_SIZE, BODY_SMALL_SIZE,
    HEADLINE_SMALL_SIZE, LABEL_SMALL_SIZE, RADIUS_MEDIUM, RADIUS_PILL, RADIUS_SEARCH_PILL,
    RADIUS_SMALL, SECTION_HEADING_SIZE, SPACE_1, SPACE_2, SPACE_3, SPACE_4, SPACE_6, SPACE_MD,
    SPACE_SM, SPACE_XS, TITLE_MEDIUM_SIZE, TITLE_SMALL_SIZE,
};
use crate::update_check::{current_app_version, launch_updater};
use crate::widgets::{
    back_tonal_button, badge_pill, countdown_bar, filled_button, filter_chip, icon_button,
    paint_chevron, paint_close_x, paint_entry_avatar_glyph, paint_more_dots, section_card,
    status_badge, tonal_button, warning_alert, StatusTone,
};

const MAX_VISIBLE_FILTER_TAGS: usize = 5;
const WIDE_INSPECTOR_BREAKPOINT: f32 = 920.0;

fn settings_icon_button(ui: &mut egui::Ui, palette: &ThemePalette) -> egui::Response {
    ui.add(
        egui::Button::new(
            egui::RichText::new("Settings")
                .size(BODY_SIZE)
                .color(palette.on_surface_variant),
        )
        .fill(palette.surface_container)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(RADIUS_PILL)),
    )
}

fn render_header_left(ui: &mut egui::Ui, palette: &ThemePalette) {
    draw_brand_emblem(ui, 24.0, palette);
    ui.add_space(SPACE_2);
    ui.label(
        egui::RichText::new("PinVault")
            .size(TITLE_MEDIUM_SIZE)
            .strong()
            .color(palette.on_surface),
    );
}

fn render_header_actions(
    ui: &mut egui::Ui,
    state: &mut VaultUiState,
    palette: &ThemePalette,
    dialog_focus_armed: &mut bool,
    report: &mut FrameLayoutReport,
) {
    if state.view == ManagerView::VaultSettings {
        return;
    }

    // Inside right_to_left layout, widgets added first appear on the far right:
    // visual left-to-right order is [+ Add] [Unlock all] [Settings].
    let settings_resp = settings_icon_button(ui, palette);
    report.record_control(ui, "header:Settings", settings_resp.rect, false);
    if settings_resp.clicked() {
        state.view = ManagerView::VaultSettings;
    }

    if !state.entries.is_empty() {
        let unlock_resp = filled_button(ui, palette, "Unlock all", true);
        report.record_control(ui, "header:Unlock all", unlock_resp.rect, false);
        if unlock_resp.clicked() {
            state.open_unlock_dialog(UnlockScope::All);
            *dialog_focus_armed = true;
        }

        let add_resp = tonal_button(ui, palette, "+ Add", true);
        report.record_control(ui, "header:+ Add", add_resp.rect, false);
        if add_resp.clicked() {
            state.open_add_dialog();
            *dialog_focus_armed = true;
        }
    }
}

fn render_header_bar(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    palette: &ThemePalette,
    dialog_focus_armed: &mut bool,
    report: &mut FrameLayoutReport,
) {
    let frame = egui::Frame::NONE
        .fill(palette.surface)
        .stroke(Stroke::NONE)
        .inner_margin(Margin::symmetric(16, 10));

    let resp = egui::TopBottomPanel::top("manager_header")
        .frame(frame)
        .show(ctx, |ui| {
            let max_w = ui.available_width();
            if max_w.is_finite() {
                ui.set_max_width(max_w);
            }
            ui.horizontal(|ui| {
                render_header_left(ui, palette);
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width().max(1.0), 40.0),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        render_header_actions(
                            ui,
                            state,
                            palette,
                            dialog_focus_armed,
                            report,
                        );
                    },
                );
            });
        });

    let rect = resp.response.rect;
    ctx.layer_painter(resp.response.layer_id).hline(
        rect.x_range(),
        rect.max.y,
        Stroke::new(1.0_f32, palette.outline_variant),
    );
    report.header_rect = Some(rect);
    report.record_panel("manager_header", rect);
}

fn render_update_banner_panel(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    palette: &ThemePalette,
    report: &mut FrameLayoutReport,
) {
    if state.update_dismissed {
        return;
    }
    let Some(version) = state.available_update.clone() else {
        return;
    };

    let frame = egui::Frame::NONE
        .fill(palette.info_bg)
        .stroke(Stroke::new(1.0_f32, palette.info))
        .inner_margin(Margin::symmetric(12, 5));

    let mut trigger_update = false;
    let mut dismiss = false;
    let resp = egui::TopBottomPanel::top("manager_update_banner")
        .frame(frame)
        .show(ctx, |ui| {
            let panel_w = (ctx.screen_rect().width() - 28.0).max(160.0);
            ui.set_max_width(panel_w);
            ui.allocate_ui_with_layout(
                egui::vec2(panel_w, 24.0),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    let dismiss_resp = icon_button(
                        ui,
                        24.0,
                        Color32::TRANSPARENT,
                        palette.surface_container_high,
                        |painter, c| paint_close_x(painter, c, 12.0, palette.info_fg),
                    );
                    report.record_control(ui, "update_banner:x", dismiss_resp.rect, false);
                    if dismiss_resp.clicked() {
                        dismiss = true;
                    }

                    let update_resp = ui.small_button("Update");
                    report.record_control(ui, "update_banner:Update", update_resp.rect, false);
                    if update_resp.clicked() {
                        trigger_update = true;
                    }

                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.label(
                            egui::RichText::new(format!("Update {version} available"))
                                .size(BODY_SIZE)
                                .strong()
                                .color(palette.info_fg),
                        );
                    });
                },
            );
        });

    report.record_panel("manager_update_banner", resp.response.rect);
    if dismiss {
        state.update_dismissed = true;
    } else if trigger_update {
        match launch_updater() {
            Ok(()) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Err(err) => {
                state.status_banner = Some(crate::state::StatusBanner::error(err));
            }
        }
    }
}

fn render_status_toast(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    palette: &ThemePalette,
    report: &mut FrameLayoutReport,
) {
    let Some(banner) = state.status_banner.clone() else { return; };
    let (bg, stroke, fg, dot_color, hover_bg) = match banner.kind {
        BannerKind::Error => (palette.error_container, Stroke::new(1.0_f32, palette.error), palette.on_error_container, palette.error, palette.surface_container_high),
        BannerKind::Success | BannerKind::Info if palette.is_dark => {
            let dot = if banner.kind == BannerKind::Success { palette.success } else { palette.primary };
            (palette.surface_container_high, Stroke::new(1.0_f32, palette.outline_variant), palette.on_surface, dot, palette.surface_container_highest)
        }
        BannerKind::Success | BannerKind::Info => {
            let dot = if banner.kind == BannerKind::Success { Color32::from_rgb(0x6D, 0xD5, 0x8C) } else { Color32::from_rgb(0xA8, 0xC7, 0xFA) };
            (Color32::from_rgb(0x2F, 0x30, 0x33), Stroke::NONE, Color32::from_rgb(0xF2, 0xF2, 0xF2), dot, Color32::from_rgb(0x45, 0x47, 0x4B))
        }
    };
    let shadow = if palette.is_dark { Shadow::NONE } else { Shadow { offset: [0, 4], blur: 16, spread: 0, color: Color32::from_black_alpha(48) } };
    let screen = ctx.screen_rect();
    let max_w = (screen.width() - 32.0).clamp(220.0, 460.0);
    let mut dismiss = false;

    egui::Area::new(egui::Id::new("manager_status_toast"))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -20.0))
        .constrain_to(screen)
        .show(ctx, |ui| {
            egui::Frame::NONE.fill(bg).stroke(stroke).shadow(shadow).corner_radius(CornerRadius::same(RADIUS_SMALL)).inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
                ui.set_max_width(max_w);
                ui.horizontal(|ui| {
                    let (dot_rect, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
                    ui.painter().circle_filled(dot_rect.center(), 4.0, dot_color);
                    ui.add_space(SPACE_1);
                    ui.add(egui::Label::new(egui::RichText::new(&banner.message).size(BODY_SIZE).color(fg)).wrap_mode(egui::TextWrapMode::Wrap));
                    ui.add_space(SPACE_2);
                    let dismiss_resp = icon_button(ui, 24.0, Color32::TRANSPARENT, hover_bg, |painter, c| paint_close_x(painter, c, 12.0, fg));
                    report.record_control(ui, "banner:Dismiss", dismiss_resp.rect, false);
                    if dismiss_resp.clicked() { dismiss = true; }
                });
            });
        });

    if dismiss { state.status_banner = None; }
}

fn render_onboarding_view(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    palette: &ThemePalette,
    outer_status: &OuterLayerStatus,
    dialog_focus_armed: &mut bool,
    report: &mut FrameLayoutReport,
) {
    let panel_frame = egui::Frame::NONE
        .fill(palette.surface)
        .inner_margin(Margin::same(16));

    let resp = egui::CentralPanel::default()
        .frame(panel_frame)
        .show(ctx, |ui| {
            let panel_w = ui.available_width();
            let panel_h = ui.available_height();
            egui::ScrollArea::vertical()
                .id_salt("onboarding_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let max_w = panel_w.min(440.0);
                    ui.set_max_width(panel_w);
                    let top_pad = ((panel_h - 240.0) * 0.35).clamp(16.0, 96.0);
                    ui.add_space(top_pad);
                    ui.vertical_centered(|ui| {
                        ui.set_max_width(max_w);
                        draw_brand_emblem(ui, 48.0, palette);
                        ui.add_space(SPACE_4);
                        ui.label(
                            egui::RichText::new("No secrets yet")
                                .size(HEADLINE_SMALL_SIZE)
                                .strong()
                                .color(palette.on_surface),
                        );
                        ui.add_space(SPACE_2);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(
                                    "Add your first secret and set a vault PIN.",
                                )
                                .size(BODY_MEDIUM_SIZE)
                                .color(palette.on_surface_variant),
                            )
                            .wrap(),
                        );

                        if !outer_status.ready {
                            ui.add_space(SPACE_4);
                            let msg = match outer_status.guidance {
                                Some(ref guidance) => {
                                    format!("{}. {guidance}", outer_status.summary)
                                }
                                None => outer_status.summary.clone(),
                            };
                            warning_alert(ui, palette, &msg);
                        }

                        ui.add_space(SPACE_6);
                        let create_resp =
                            filled_button(ui, palette, "Add first secret", true);
                        report.record_control(
                            ui,
                            "onboarding:Add first secret",
                            create_resp.rect,
                            true,
                        );
                        if create_resp.clicked() {
                            state.open_add_dialog();
                            *dialog_focus_armed = true;
                        }
                    });
                });
        });

    report.central_rect = Some(resp.response.rect);
    report.record_panel("onboarding_central", resp.response.rect);
}

fn receiver_summary_label(entry: &VaultEntryInfo) -> Option<String> {
    if entry.receivers.len() > 1 {
        Some(format!("{} receivers", entry.receivers.len()))
    } else if entry.receivers.len() == 1 || entry.receiver_present == Some(true) {
        Some("Receiver".to_string())
    } else {
        None
    }
}

fn render_home_entry_row(
    ui: &mut egui::Ui,
    entry: &VaultEntryInfo,
    selected: bool,
    divider: bool,
    p: &ThemePalette,
    report: &mut FrameLayoutReport,
) -> bool {
    let fill = if selected { p.primary_container } else { Color32::TRANSPARENT };
    let has_receiver = entry.receiver_present == Some(true) || !entry.receivers.is_empty();
    let row = egui::Frame::NONE
        .fill(fill)
        .corner_radius(CornerRadius::same(RADIUS_MEDIUM))
        .inner_margin(Margin::symmetric(16, 10))
        .show(ui, |ui| {
            let w = ui.available_width();
            if w.is_finite() { ui.set_min_width(w); ui.set_max_width(w); }
            ui.horizontal(|ui| {
                let (av, _) = ui.allocate_exact_size(egui::vec2(32.0, 32.0), egui::Sense::hover());
                let (bg, fg) = if selected { (p.primary, p.on_primary) } else { (p.surface_container, p.on_surface_variant) };
                ui.painter().circle_filled(av.center(), 16.0, bg);
                paint_entry_avatar_glyph(ui.painter(), av.center(), has_receiver, fg);
                ui.add_space(SPACE_3);
                ui.vertical(|ui| {
                    let (tc, sc) = if selected { (p.on_primary_container, p.on_primary_container) } else { (p.on_surface, p.on_surface_variant) };
                    ui.add(egui::Label::new(egui::RichText::new(&entry.name).size(TITLE_SMALL_SIZE).strong().color(tc)).truncate());
                    let sub = if let Some(desc) = entry.description.as_deref().filter(|s| !s.trim().is_empty()) {
                        desc.to_string()
                    } else if let Some(recv) = receiver_summary_label(entry) {
                        format!("Delivers via {recv}")
                    } else {
                        "Secret only".to_string()
                    };
                    ui.add(egui::Label::new(egui::RichText::new(sub).size(BODY_SMALL_SIZE).color(sc)).truncate());
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (chev_rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
                    paint_chevron(ui.painter(), chev_rect.center(), 11.0, false, p.on_surface_muted);
                    ui.add_space(SPACE_1);
                    let mut n = 0usize;
                    if let Some(s) = receiver_summary_label(entry) {
                        badge_pill(ui, &s, p.surface_container, p.on_surface_variant);
                        n += 1;
                    }
                    if n < 2 {
                        if let Some(meta) = entry.kind.as_deref().or_else(|| entry.tags.first().map(String::as_str)) {
                            badge_pill(ui, meta, p.surface_container, p.on_surface_muted);
                        }
                    }
                });
            });
        });
    let rect = row.response.rect;
    if divider {
        ui.painter().hline((rect.min.x + 60.0)..=rect.max.x, rect.max.y, Stroke::new(1.0_f32, p.outline_variant));
    }
    let resp = ui.interact(rect, ui.make_persistent_id(format!("home_row_{}", entry.name)), egui::Sense::click());
    report.record_control(ui, &format!("home:entry:{}", entry.name), resp.rect, true);
    resp.clicked()
}

fn inspector_visible(state: &VaultUiState) -> bool {
    state.inspector_open || state.viewed_secret.is_some()
}

fn clear_home_filters(state: &mut VaultUiState) {
    state.search_text.clear();
    state.tag_filter = None;
    state.kind_filter = None;
    state.tag_overflow_open = false;
}

fn render_home_list(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    p: &ThemePalette,
    report: &mut FrameLayoutReport,
) {
    let wants_kb = ctx.wants_keyboard_input();
    let focus_search = matches!(state.active_dialog, ActiveDialog::None)
        && ctx.input(|i| (!wants_kb && i.key_pressed(egui::Key::Slash)) || (i.modifiers.command && i.key_pressed(egui::Key::K)));
    let frame = egui::Frame::NONE.fill(p.surface).inner_margin(Margin::symmetric(16, 16));
    let resp = egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
        let pw = ui.available_width();
        egui::ScrollArea::vertical().id_salt("home_entries_scroll").min_scrolled_height(24.0).auto_shrink([false, false]).show(ui, |ui| {
            let col_w = (pw - 14.0).clamp(240.0, 720.0);
            let pad = ((pw - col_w) * 0.5).max(0.0);
            ui.horizontal(|ui| {
                if pad > 0.0 { ui.add_space(pad); }
                ui.vertical(|ui| {
                    ui.set_max_width(col_w);
                    ui.set_min_width(col_w);
                    egui::Frame::NONE.fill(p.surface_container).corner_radius(CornerRadius::same(RADIUS_SEARCH_PILL)).inner_margin(Margin::symmetric(14, 8)).show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if !state.search_text.is_empty() {
                                let clr = icon_button(
                                    ui,
                                    24.0,
                                    Color32::TRANSPARENT,
                                    p.surface_container_high,
                                    |painter, c| paint_close_x(painter, c, 12.0, p.on_surface_variant),
                                );
                                report.record_control(ui, "home:clear_search", clr.rect, true);
                                if clr.clicked() { state.search_text.clear(); }
                            }
                            let sw = (ui.available_width() - 4.0).max(80.0);
                            let sr = ui.add(egui::TextEdit::singleline(&mut state.search_text).frame(false).hint_text("Search entries, targets, tags...").desired_width(sw));
                            if focus_search { sr.request_focus(); }
                            report.record_control(ui, "home:search", sr.rect, true);
                        });
                    });

                    let tags = state.available_tags();
                    if !tags.is_empty() {
                        ui.add_space(SPACE_3);
                        let (vis, extra) = tags.split_at(tags.len().min(MAX_VISIBLE_FILTER_TAGS));
                        let all_sel = state.tag_filter.is_none() && state.kind_filter.is_none();
                        ui.horizontal_wrapped(|ui| {
                            let r = filter_chip(ui, p, "All", all_sel);
                            report.record_control(ui, "home:chip:All", r.rect, true);
                            if r.clicked() { state.tag_filter = None; state.kind_filter = None; }
                            for tag in vis {
                                let act = state.tag_filter.as_deref() == Some(tag.as_str());
                                let c = filter_chip(ui, p, tag, act);
                                report.record_control(ui, &format!("home:chip:tag:{tag}"), c.rect, true);
                                if c.clicked() { state.tag_filter = (!act).then(|| tag.clone()); }
                            }
                            if !extra.is_empty() {
                                let mr = filter_chip(ui, p, &format!("+{} more", extra.len()), state.tag_overflow_open);
                                report.record_control(ui, "home:chip:more", mr.rect, true);
                                if mr.clicked() { state.tag_overflow_open = !state.tag_overflow_open; }
                            }
                            if !all_sel || !state.search_text.trim().is_empty() {
                                let rst = ui.add(egui::Button::new(egui::RichText::new("Reset").size(LABEL_SMALL_SIZE).color(p.primary)).frame(false));
                                report.record_control(ui, "home:reset_filters", rst.rect, true);
                                if rst.clicked() { clear_home_filters(state); }
                            }
                        });
                        if state.tag_overflow_open && !extra.is_empty() {
                            ui.add_space(SPACE_2);
                            egui::Frame::NONE.fill(p.surface_container_low).corner_radius(CornerRadius::same(12)).inner_margin(Margin::same(8)).show(ui, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    for tag in extra {
                                        let act = state.tag_filter.as_deref() == Some(tag.as_str());
                                        let c = filter_chip(ui, p, tag, act);
                                        report.record_control(ui, &format!("home:overflow_tag:{tag}"), c.rect, true);
                                        if c.clicked() { state.tag_filter = (!act).then(|| tag.clone()); state.tag_overflow_open = false; }
                                    }
                                });
                            });
                        }
                    }

                    ui.add_space(SPACE_4);
                    let filtered: Vec<VaultEntryInfo> = state.filtered_entries().into_iter().cloned().collect();
                    let list_stroke = if p.is_dark {
                        Stroke::NONE
                    } else {
                        Stroke::new(1.0_f32, p.outline_variant)
                    };
                    let list_frame = egui::Frame::NONE
                        .fill(p.surface_container_lowest)
                        .stroke(list_stroke)
                        .corner_radius(CornerRadius::same(RADIUS_MEDIUM));
                    if filtered.is_empty() {
                        list_frame.inner_margin(Margin::same(24)).show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.vertical_centered(|ui| {
                                ui.label(egui::RichText::new("No matching entries").size(TITLE_SMALL_SIZE).strong().color(p.on_surface));
                                ui.add_space(SPACE_2);
                                let clr = tonal_button(ui, p, "Clear filters", true);
                                report.record_control(ui, "home:clear_filters", clr.rect, true);
                                if clr.clicked() { clear_home_filters(state); }
                            });
                        });
                    } else {
                        list_frame.inner_margin(Margin::symmetric(0, 4)).show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            let show_insp = inspector_visible(state);
                            for (i, entry) in filtered.iter().enumerate() {
                                let sel = show_insp && state.selected_entry.as_deref() == Some(entry.name.as_str());
                                if render_home_entry_row(ui, entry, sel, i + 1 < filtered.len(), p, report) {
                                    state.select_entry(Some(entry.name.clone()));
                                    state.inspector_open = true;
                                }
                            }
                        });
                    }
                    if !inspector_visible(state) && state.unlock_report.is_some() {
                        ui.add_space(SPACE_4);
                        render_unlock_report_card(ui, state, p, report);
                    }
                });
            });
        });
    });
    report.central_rect = Some(resp.response.rect);
    report.record_panel("manager_central", resp.response.rect);
}

fn render_entry_hero_card(
    ui: &mut egui::Ui,
    state: &mut VaultUiState,
    info: &VaultEntryInfo,
    p: &ThemePalette,
    as_drawer: bool,
    dialog_focus_armed: &mut bool,
    report: &mut FrameLayoutReport,
) {
    ui.horizontal(|ui| {
        ui.add(
            egui::Label::new(
                egui::RichText::new(&info.name)
                    .size(HEADLINE_SMALL_SIZE)
                    .strong()
                    .color(p.on_surface),
            )
            .wrap(),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let close = if as_drawer {
                icon_button(
                    ui,
                    32.0,
                    p.surface_container,
                    p.surface_container_high,
                    |painter, c| paint_close_x(painter, c, 14.0, p.on_surface_variant),
                )
            } else {
                back_tonal_button(ui, p, "Back")
            };
            report.record_control(ui, "inspector:close", close.rect, true);
            if close.clicked() {
                state.inspector_open = false;
                state.clear_viewed_secret();
            }
        });
    });

    if let Some(ref desc) = info.description {
        ui.add_space(SPACE_1);
        ui.add(
            egui::Label::new(
                egui::RichText::new(desc)
                    .size(BODY_MEDIUM_SIZE)
                    .color(p.on_surface_variant),
            )
            .wrap(),
        );
    }

    if info.kind.is_some() || !info.tags.is_empty() {
        ui.add_space(SPACE_2);
        ui.horizontal_wrapped(|ui| {
            if let Some(ref kind) = info.kind {
                badge_pill(ui, kind, p.surface_container, p.on_surface_variant);
            }
            for tag in info.tags.iter().take(3) {
                badge_pill(ui, tag, p.surface_container, p.on_surface_muted);
            }
        });
    }

    ui.add_space(SPACE_4);
    let is_viewing = state
        .viewed_secret
        .as_ref()
        .is_some_and(|v| v.entry_name == info.name);
    let has_receivers = info.receiver_present == Some(true) || !info.receivers.is_empty();

    ui.horizontal_wrapped(|ui| {
        if has_receivers {
            let unlock = filled_button(ui, p, "Unlock & deliver", true);
            report.record_control(ui, "detail:Unlock & deliver", unlock.rect, true);
            if unlock.clicked() {
                state.open_unlock_dialog(UnlockScope::Selected(info.name.clone()));
                *dialog_focus_armed = true;
            }
            if !is_viewing {
                let view = tonal_button(ui, p, "View secret", true);
                report.record_control(ui, "detail:View secret", view.rect, true);
                if view.clicked() {
                    state.open_view_secret_prompt();
                    *dialog_focus_armed = true;
                }
            }
        } else {
            if !is_viewing {
                let view = filled_button(ui, p, "View secret", true);
                report.record_control(ui, "detail:View secret", view.rect, true);
                if view.clicked() {
                    state.open_view_secret_prompt();
                    *dialog_focus_armed = true;
                }
            }
            if info.receiver_present.is_none() {
                let unlock = tonal_button(ui, p, "Unlock & deliver", true);
                report.record_control(ui, "detail:Unlock & deliver", unlock.rect, true);
                if unlock.clicked() {
                    state.open_unlock_dialog(UnlockScope::Selected(info.name.clone()));
                    *dialog_focus_armed = true;
                }
            }
        }

        let more_popup_id = ui.make_persistent_id(("inspector_more_menu", &info.name));
        let more_btn = icon_button(
            ui,
            36.0,
            p.surface_container,
            p.surface_container_high,
            |painter, c| paint_more_dots(painter, c, p.on_surface_variant),
        );
        if more_btn.clicked() {
            ui.memory_mut(|mem| mem.toggle_popup(more_popup_id));
        }
        report.record_control(ui, "detail:more", more_btn.rect, true);
        egui::popup_below_widget(
            ui,
            more_popup_id,
            &more_btn,
            egui::PopupCloseBehavior::CloseOnClickOutside,
            |ui| {
                ui.set_min_width(140.0);
                let edit = ui.button("Edit");
                report.record_control(ui, "menu:Edit", edit.rect, false);
                if edit.clicked() {
                    state.open_update_dialog();
                    *dialog_focus_armed = true;
                    ui.memory_mut(|mem| mem.close_popup());
                }
                if info.receiver_present == Some(false) {
                    let verify = ui.button("Verify & unlock");
                    report.record_control(ui, "menu:Verify & unlock", verify.rect, false);
                    if verify.clicked() {
                        state.open_unlock_dialog(UnlockScope::Selected(info.name.clone()));
                        *dialog_focus_armed = true;
                        ui.memory_mut(|mem| mem.close_popup());
                    }
                }
                let del = ui.button(egui::RichText::new("Delete").color(p.error));
                report.record_control(ui, "menu:Delete", del.rect, false);
                if del.clicked() {
                    state.open_remove_dialog();
                    *dialog_focus_armed = true;
                    ui.memory_mut(|mem| mem.close_popup());
                }
            },
        );
    });
}

fn render_viewed_secret_card(
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    state: &mut VaultUiState,
    p: &ThemePalette,
    now: Instant,
    report: &mut FrameLayoutReport,
) {
    let Some(ref view) = state.viewed_secret else {
        return;
    };

    let remaining = view.remaining_secs(now);
    let revealed = view.revealed;
    let secret_len = view.secret_len;
    let can_copy = view.secret_utf8.is_some();
    let note_text = view.note.as_str().to_string();
    let verified: Vec<(String, Vec<String>, String)> = view
        .verified_receivers
        .iter()
        .map(|r| (r.target.clone(), r.tags.clone(), r.command.as_str().to_string()))
        .collect();
    let display_secret = if revealed {
        view.secret_utf8
            .as_ref()
            .map(|s| s.as_str().to_string())
            .unwrap_or_else(|| format!("<binary secret: {secret_len} bytes>"))
    } else {
        format!("•••••••••••• ({secret_len} bytes)")
    };

    let mut clear_now = false;
    let mut toggle_reveal = false;
    let mut copy_secret = false;

    egui::Frame::NONE
        .fill(p.surface_container_low)
        .stroke(Stroke::new(1.0_f32, p.primary))
        .corner_radius(CornerRadius::same(RADIUS_SMALL))
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            let max_w = ui.available_width();
            if max_w.is_finite() {
                ui.set_max_width(max_w);
                ui.set_min_width(max_w);
            }
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("Decrypted secret")
                        .size(TITLE_SMALL_SIZE)
                        .strong()
                        .color(p.on_surface),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let clr = ui.add(
                        egui::Button::new(
                            egui::RichText::new("Clear now")
                                .size(BODY_SMALL_SIZE)
                                .color(p.primary),
                        )
                        .frame(false),
                    );
                    report.record_control(ui, "viewed:Clear now", clr.rect, true);
                    if clr.clicked() {
                        clear_now = true;
                    }
                });
            });

            ui.add_space(SPACE_2);
            countdown_bar(
                ui,
                p,
                remaining,
                SECRET_AUTO_CLEAR_DURATION.as_secs(),
                &format!("Auto-clears in {remaining}s"),
            );

            ui.add_space(SPACE_2);
            egui::Frame::NONE
                .fill(p.surface_container_lowest)
                .corner_radius(CornerRadius::same(RADIUS_SMALL))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    let w = ui.available_width();
                    if w.is_finite() {
                        ui.set_max_width(w);
                        ui.set_min_width(w);
                    }
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(&display_secret)
                                .monospace()
                                .color(p.on_surface),
                        )
                        .wrap()
                        .selectable(revealed && can_copy),
                    );
                });

            ui.add_space(SPACE_2);
            ui.horizontal_wrapped(|ui| {
                let lbl = if revealed { "Hide" } else { "Reveal" };
                let rev = tonal_button(ui, p, lbl, true);
                report.record_control(ui, &format!("viewed:{lbl}"), rev.rect, true);
                if rev.clicked() {
                    toggle_reveal = true;
                }
                let cp = tonal_button(ui, p, "Copy", can_copy);
                report.record_control(ui, "viewed:Copy", cp.rect, true);
                if cp.clicked() {
                    copy_secret = true;
                }
                if let Some(secs) = state.clipboard_remaining_secs(now) {
                    badge_pill(
                        ui,
                        &format!("Copied · clipboard clears in {secs}s"),
                        p.success_container,
                        p.on_success_container,
                    );
                }
            });

            if !can_copy {
                ui.add_space(SPACE_1);
                ui.label(
                    egui::RichText::new("Binary secret cannot be copied")
                        .size(BODY_SMALL_SIZE)
                        .color(p.warning),
                );
            }

            if !note_text.is_empty() {
                ui.add_space(SPACE_3);
                ui.label(
                    egui::RichText::new("Encrypted note")
                        .size(BODY_SMALL_SIZE)
                        .strong()
                        .color(p.on_surface_variant),
                );
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&note_text)
                            .size(BODY_SMALL_SIZE)
                            .color(p.on_surface),
                    )
                    .wrap(),
                );
            }

            ui.add_space(SPACE_3);
            ui.label(
                egui::RichText::new("Verified receivers")
                    .size(BODY_SMALL_SIZE)
                    .strong()
                    .color(p.on_surface_variant),
            );
            if verified.is_empty() {
                ui.label(
                    egui::RichText::new("None (secret only)")
                        .size(BODY_SMALL_SIZE)
                        .color(p.on_surface_muted),
                );
            } else {
                for (target, tags, cmd) in &verified {
                    ui.horizontal_wrapped(|ui| {
                        let t = if target.is_empty() { "(default)" } else { target.as_str() };
                        ui.label(egui::RichText::new(t).size(BODY_SMALL_SIZE).strong().color(p.on_surface));
                        for tag in tags {
                            badge_pill(ui, tag, p.surface_container, p.on_surface_muted);
                        }
                    });
                    ui.add(
                        egui::Label::new(egui::RichText::new(cmd).monospace().size(BODY_SMALL_SIZE).color(p.on_surface_variant))
                            .wrap()
                            .selectable(true),
                    );
                }
            }
        });

    if clear_now {
        state.clear_viewed_secret();
    } else {
        if toggle_reveal {
            state.toggle_reveal_secret(now);
        }
        if copy_secret {
            if let Some(text) = state.copy_viewed_secret(now) {
                ctx.copy_text(text);
            }
        }
    }
}

fn render_metadata_card(ui: &mut egui::Ui, info: &VaultEntryInfo, p: &ThemePalette) -> Option<String> {
    let mut deliver_target = None;
    let has_receivers = info.receiver_present == Some(true) || !info.receivers.is_empty();
    if has_receivers || info.receiver_present.is_none() {
        ui.label(
            egui::RichText::new("Receivers")
                .size(TITLE_SMALL_SIZE)
                .strong()
                .color(p.on_surface),
        );
        ui.add_space(SPACE_2);
        if !info.receivers.is_empty() {
            for recv in &info.receivers {
                egui::Frame::NONE
                    .fill(p.surface_container_low)
                    .corner_radius(CornerRadius::same(RADIUS_SMALL))
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        let w = ui.available_width();
                        if w.is_finite() { ui.set_min_width(w); ui.set_max_width(w); }
                        ui.horizontal_wrapped(|ui| {
                            let t = if recv.target.is_empty() { "(default)" } else { recv.target.as_str() };
                            ui.label(egui::RichText::new(t).size(TITLE_SMALL_SIZE).strong().color(p.on_surface));
                            for tag in &recv.tags {
                                badge_pill(ui, tag, p.surface_container, p.on_surface_muted);
                            }
                            if !recv.target.is_empty()
                                && ui
                                    .add(
                                        egui::Button::new(
                                            egui::RichText::new("Deliver")
                                                .size(BODY_SMALL_SIZE)
                                                .color(p.primary),
                                        )
                                        .fill(Color32::TRANSPARENT)
                                        .stroke(Stroke::NONE),
                                    )
                                    .clicked()
                            {
                                deliver_target = Some(recv.target.clone());
                            }
                        });
                        ui.add(egui::Label::new(egui::RichText::new(&recv.command).monospace().size(BODY_SMALL_SIZE).color(p.on_surface_variant)).wrap().selectable(true));
                    });
                ui.add_space(SPACE_2);
            }
        } else if let Some(ref cmd) = info.receiver_command {
            egui::Frame::NONE
                .fill(p.surface_container_low)
                .corner_radius(CornerRadius::same(RADIUS_SMALL))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    let w = ui.available_width();
                    if w.is_finite() { ui.set_min_width(w); ui.set_max_width(w); }
                    if let Some(ref target) = info.receiver_target {
                        ui.label(egui::RichText::new(target).size(TITLE_SMALL_SIZE).strong().color(p.on_surface));
                    }
                    ui.add(egui::Label::new(egui::RichText::new(cmd).monospace().size(BODY_SMALL_SIZE).color(p.on_surface_variant)).wrap().selectable(true));
                });
            ui.add_space(SPACE_2);
        }
        ui.label(
            egui::RichText::new("Verified from encrypted file on unlock")
                .size(BODY_SMALL_SIZE)
                .color(p.on_surface_muted),
        );
        if let Some(ref exp) = info.expects {
            ui.label(
                egui::RichText::new(format!("Expects: {exp}"))
                    .size(BODY_SMALL_SIZE)
                    .color(p.on_surface_muted),
            );
        }
    } else {
        ui.label(
            egui::RichText::new("Secret only — no delivery command configured.")
                .size(BODY_SMALL_SIZE)
                .color(p.on_surface_muted),
        );
    }

    if info.kind.is_some() || !info.tags.is_empty() {
        ui.add_space(SPACE_4);
        ui.label(
            egui::RichText::new("Details")
                .size(TITLE_SMALL_SIZE)
                .strong()
                .color(p.on_surface),
        );
        ui.add_space(SPACE_2);
        egui::Frame::NONE.fill(p.surface_container_low).corner_radius(CornerRadius::same(RADIUS_SMALL)).inner_margin(Margin::same(12)).show(ui, |ui| {
            let w = ui.available_width();
            if w.is_finite() { ui.set_min_width(w); ui.set_max_width(w); }
            egui::Grid::new(("entry_details_grid", &info.name)).num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
                if let Some(ref kind) = info.kind {
                    ui.label(egui::RichText::new("Kind").size(BODY_SMALL_SIZE).color(p.on_surface_muted));
                    ui.label(egui::RichText::new(kind).size(BODY_SMALL_SIZE).color(p.on_surface));
                    ui.end_row();
                }
                if !info.tags.is_empty() {
                    ui.label(egui::RichText::new("Tags").size(BODY_SMALL_SIZE).color(p.on_surface_muted));
                    ui.add(egui::Label::new(egui::RichText::new(info.tags.join(", ")).size(BODY_SMALL_SIZE).color(p.on_surface)).wrap());
                    ui.end_row();
                }
            });
        });
    }
    deliver_target
}

fn render_unlock_report_card(
    ui: &mut egui::Ui,
    state: &mut VaultUiState,
    palette: &ThemePalette,
    report: &mut FrameLayoutReport,
) {
    let Some(unlock_report) = state.unlock_report.clone() else {
        return;
    };

    let mut dismiss = false;
    section_card(ui, palette, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new("Last Unlock Delivery Report")
                    .size(SECTION_HEADING_SIZE)
                    .strong()
                    .color(palette.text_primary),
            );
            badge_pill(
                ui,
                &format!("{} delivered", unlock_report.delivered_count()),
                palette.success_bg,
                palette.success_fg,
            );
            badge_pill(
                ui,
                &format!("{} skipped", unlock_report.skipped_count()),
                palette.bg_elevated,
                palette.text_secondary,
            );
            if unlock_report.failure_count() > 0 {
                badge_pill(
                    ui,
                    &format!("{} failed", unlock_report.failure_count()),
                    palette.danger_bg,
                    palette.danger_fg,
                );
            }
            let dismiss_resp = ui.small_button("Dismiss");
            report.record_control(ui, "report:Dismiss", dismiss_resp.rect, true);
            if dismiss_resp.clicked() {
                dismiss = true;
            }
        });

        ui.add_space(SPACE_SM);
        for item in &unlock_report.results {
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&item.name)
                            .size(BODY_SIZE)
                            .strong()
                            .color(palette.text_primary),
                    )
                    .wrap(),
                );
                match &item.outcome {
                    EntryUnlockOutcome::Delivered => {
                        badge_pill(ui, "Delivered", palette.success_bg, palette.success_fg);
                    }
                    EntryUnlockOutcome::SkippedNoReceiver => {
                        badge_pill(
                            ui,
                            "Skipped (no receiver)",
                            palette.bg_elevated,
                            palette.text_secondary,
                        );
                    }
                    EntryUnlockOutcome::Failed(reason) => {
                        badge_pill(ui, "Failed", palette.danger_bg, palette.danger_fg);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(reason)
                                    .size(BODY_SIZE)
                                    .color(palette.danger),
                            )
                            .wrap(),
                        );
                    }
                }
            });
            ui.add_space(SPACE_XS);
        }
    });

    if dismiss {
        state.unlock_report = None;
    }
}

fn render_entries_detail(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    palette: &ThemePalette,
    now: Instant,
    dialog_focus_armed: &mut bool,
    as_drawer: bool,
    report: &mut FrameLayoutReport,
) {
    let frame = egui::Frame::NONE.fill(palette.surface_container_lowest).inner_margin(Margin::same(14));
    let draw = |ui: &mut egui::Ui| {
        let pw = ui.available_width();
        egui::ScrollArea::vertical().id_salt("detail_scroll").min_scrolled_height(24.0).auto_shrink([false, false]).show(ui, |ui| {
            ui.set_max_width((ui.available_width().min(pw) - 14.0).max(160.0));
            if let Some(info) = state.selected_entry_info().cloned() {
                if state.viewed_secret.is_some() {
                    render_viewed_secret_card(ctx, ui, state, palette, now, report);
                    ui.add_space(SPACE_MD);
                }
                render_entry_hero_card(ui, state, &info, palette, as_drawer, dialog_focus_armed, report);
                ui.add_space(SPACE_MD);
                if let Some(target) = render_metadata_card(ui, &info, palette) {
                    state.open_unlock_dialog(UnlockScope::EntryTarget {
                        entry: info.name.clone(),
                        target,
                    });
                    *dialog_focus_armed = true;
                }
            }
            if state.unlock_report.is_some() {
                ui.add_space(SPACE_MD);
                render_unlock_report_card(ui, state, palette, report);
            }
        });
    };
    if as_drawer {
        let w = (ctx.screen_rect().width() * 0.42).clamp(320.0, 420.0);
        let r = egui::SidePanel::right("entry_inspector_drawer").frame(frame).exact_width(w).resizable(false).show(ctx, draw);
        let rect = r.response.rect;
        ctx.layer_painter(r.response.layer_id).vline(rect.min.x, rect.y_range(), Stroke::new(1.0_f32, palette.outline_variant));
        report.sidebar_rect = Some(rect);
        report.record_panel("entry_inspector_drawer", rect);
    } else {
        let r = egui::CentralPanel::default().frame(frame).show(ctx, draw);
        report.central_rect = Some(r.response.rect);
        report.record_panel("manager_central", r.response.rect);
    }
}

fn settings_group(ui: &mut egui::Ui, p: &ThemePalette, title: &str, body: impl FnOnce(&mut egui::Ui)) {
    let stroke = if p.is_dark {
        Stroke::NONE
    } else {
        Stroke::new(1.0_f32, p.outline_variant)
    };
    egui::Frame::NONE
        .fill(p.surface_container_lowest)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(RADIUS_MEDIUM))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            let w = ui.available_width();
            if w.is_finite() { ui.set_min_width(w); ui.set_max_width(w); }
            ui.label(egui::RichText::new(title).size(TITLE_SMALL_SIZE).strong().color(p.on_surface));
            ui.add_space(SPACE_3);
            body(ui);
        });
}

fn render_vault_settings_view(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    p: &ThemePalette,
    outer_status: &OuterLayerStatus,
    now: Instant,
    dialog_focus_armed: &mut bool,
    report: &mut FrameLayoutReport,
) {
    let frame = egui::Frame::NONE.fill(p.surface).inner_margin(Margin::symmetric(16, 16));
    let resp = egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
        let pw = ui.available_width();
        egui::ScrollArea::vertical().id_salt("settings_scroll").min_scrolled_height(24.0).auto_shrink([false, false]).show(ui, |ui| {
            let col_w = (pw - 14.0).clamp(240.0, 640.0);
            let pad = ((pw - col_w) * 0.5).max(0.0);
            ui.horizontal(|ui| {
                if pad > 0.0 { ui.add_space(pad); }
                ui.vertical(|ui| {
                    ui.set_max_width(col_w);
                    ui.set_min_width(col_w);

                    ui.horizontal(|ui| {
                        let back = back_tonal_button(ui, p, "Back to vault");
                        report.record_control(ui, "settings:Back to vault", back.rect, true);
                        if back.clicked() { state.view = ManagerView::Entries; }
                        ui.add_space(SPACE_2);
                        ui.label(egui::RichText::new("Settings").size(HEADLINE_SMALL_SIZE).strong().color(p.on_surface));
                    });
                    ui.add_space(SPACE_4);

                    settings_group(ui, p, "Vault & Location", |ui| {
                        ui.label(egui::RichText::new("Vault location").size(BODY_SMALL_SIZE).strong().color(p.on_surface_variant));
                        ui.add_space(SPACE_1);
                        let path_text = state.vault_dir.display().to_string();
                        ui.add(egui::Label::new(egui::RichText::new(&path_text).monospace().size(BODY_SMALL_SIZE).color(p.on_surface)).wrap().selectable(true));
                        ui.add_space(SPACE_2);
                        let reload = tonal_button(ui, p, "Reload from disk", true);
                        report.record_control(ui, "settings:Reload from disk", reload.rect, true);
                        if reload.clicked() {
                            match state.refresh() {
                                Ok(()) => state.status_banner = Some(crate::state::StatusBanner::success("Reloaded entry metadata from disk.")),
                                Err(err) => state.status_banner = Some(crate::state::StatusBanner::error(crate::errors::friendly_error_message(&err))),
                            }
                        }
                        ui.add_space(SPACE_3);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new(format!("Device protection · {}", outer_status.layer_name)).size(BODY_SMALL_SIZE).color(p.on_surface_variant));
                            let (lbl, tone) = if outer_status.ready { ("Ready", StatusTone::Success) } else { ("Setup required", StatusTone::Warning) };
                            status_badge(ui, p, lbl, tone);
                        });
                        if !outer_status.ready {
                            ui.add_space(SPACE_2);
                            let msg = match outer_status.guidance {
                                Some(ref g) => format!("{}. {g}", outer_status.summary),
                                None => outer_status.summary.clone(),
                            };
                            warning_alert(ui, p, &msg);
                        }
                    });

                    ui.add_space(SPACE_4);
                    settings_group(ui, p, "Security & PIN", |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("Vault PIN").size(BODY_MEDIUM_SIZE).color(p.on_surface));
                            let repin = tonal_button(ui, p, "Change PIN", !state.entries.is_empty());
                            report.record_control(ui, "settings:Change PIN", repin.rect, true);
                            if repin.clicked() {
                                state.open_repin_dialog();
                                *dialog_focus_armed = true;
                            }
                        });
                        ui.add_space(SPACE_3);
                        let active_hygiene = state.viewed_secret.is_some() || state.clipboard_dirty;
                        if let Some(ref view) = state.viewed_secret {
                            let rem = view.remaining_secs(now);
                            countdown_bar(ui, p, rem, SECRET_AUTO_CLEAR_DURATION.as_secs(), &format!("Secret active · clears in {rem}s"));
                            ui.add_space(SPACE_2);
                        }
                        if let Some(clip_rem) = state.clipboard_remaining_secs(now) {
                            countdown_bar(ui, p, clip_rem, SECRET_AUTO_CLEAR_DURATION.as_secs(), &format!("Clipboard clears in {clip_rem}s"));
                            ui.add_space(SPACE_2);
                        }
                        ui.horizontal_wrapped(|ui| {
                            let status = if active_hygiene { "Memory & clipboard hygiene" } else { "Memory & clipboard hygiene · Clean" };
                            ui.label(egui::RichText::new(status).size(BODY_SMALL_SIZE).color(p.on_surface_variant));
                            let clear = tonal_button(ui, p, "Clear now", active_hygiene);
                            report.record_control(ui, "settings:Clear now", clear.rect, true);
                            if clear.clicked() { state.wipe_clipboard_now(); }
                        });
                    });

                    ui.add_space(SPACE_4);
                    settings_group(ui, p, "Preferences & Updates", |ui| {
                        ui.label(egui::RichText::new("Appearance").size(BODY_SMALL_SIZE).strong().color(p.on_surface_variant));
                        ui.add_space(SPACE_2);
                        ui.horizontal_wrapped(|ui| {
                            for (pref, label) in [
                                (ThemePreference::System, "System"),
                                (ThemePreference::Light, "Light"),
                                (ThemePreference::Dark, "Dark"),
                            ] {
                                let chip = filter_chip(ui, p, label, state.theme == pref);
                                report.record_control(ui, &format!("settings:theme:{label}"), chip.rect, true);
                                if chip.clicked() { state.theme = pref; }
                            }
                        });
                        ui.add_space(SPACE_3);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new(format!("Version v{}", current_app_version())).size(BODY_SMALL_SIZE).color(p.on_surface_variant));
                            if let Some(ref ver) = state.available_update {
                                let upd = tonal_button(ui, p, &format!("Update to v{ver}"), true);
                                report.record_control(ui, "settings:Update", upd.rect, true);
                                if upd.clicked() {
                                    if let Err(err) = launch_updater() {
                                        state.status_banner = Some(crate::state::StatusBanner::error(err));
                                    }
                                }
                            }
                        });
                    });

                    ui.add_space(SPACE_4);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new("Local-only vault. No network ports, no background servers, and no plaintext secrets on disk.")
                                .size(BODY_SMALL_SIZE)
                                .color(p.on_surface_muted),
                        )
                        .wrap(),
                    );
                });
            });
        });
    });

    report.central_rect = Some(resp.response.rect);
    report.record_panel("settings_central", resp.response.rect);
}

/// Render Mode 1 (Manager) header, banner, onboarding, master-detail split, and settings view.
pub fn render_manager_view(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    palette: &ThemePalette,
    outer: &dyn OuterLayer,
    now: Instant,
    dialog_focus_armed: &mut bool,
    report: &mut FrameLayoutReport,
) {
    let outer_status = probe_outer_layer_status(outer);

    if matches!(state.active_dialog, ActiveDialog::None) {
        let (esc, ctrl_n, ctrl_u) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::Escape),
                i.modifiers.command && i.key_pressed(egui::Key::N),
                i.modifiers.command && i.key_pressed(egui::Key::U),
            )
        });
        if esc && state.view == ManagerView::VaultSettings {
            state.view = ManagerView::Entries;
        } else if esc && state.inspector_open {
            state.inspector_open = false;
        } else if esc && !state.search_text.is_empty() {
            state.search_text.clear();
        } else if state.view == ManagerView::Entries && ctrl_n {
            state.open_add_dialog();
            *dialog_focus_armed = true;
        } else if state.view == ManagerView::Entries && ctrl_u && !state.entries.is_empty() {
            state.open_unlock_dialog(UnlockScope::All);
            *dialog_focus_armed = true;
        }
    }

    render_header_bar(ctx, state, palette, dialog_focus_armed, report);
    render_update_banner_panel(ctx, state, palette, report);

    match state.view {
        ManagerView::VaultSettings => {
            render_vault_settings_view(
                ctx,
                state,
                palette,
                &outer_status,
                now,
                dialog_focus_armed,
                report,
            );
        }
        ManagerView::Entries if state.entries.is_empty() => {
            render_onboarding_view(
                ctx,
                state,
                palette,
                &outer_status,
                dialog_focus_armed,
                report,
            );
        }
        ManagerView::Entries => {
            let show_inspector = inspector_visible(state);
            let wide = ctx.screen_rect().width() >= WIDE_INSPECTOR_BREAKPOINT;
            if show_inspector && wide {
                render_entries_detail(ctx, state, palette, now, dialog_focus_armed, true, report);
                render_home_list(ctx, state, palette, report);
            } else if show_inspector {
                render_entries_detail(ctx, state, palette, now, dialog_focus_armed, false, report);
            } else {
                render_home_list(ctx, state, palette, report);
            }
        }
    }

    render_status_toast(ctx, state, palette, report);
}
