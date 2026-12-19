use std::time::Instant;

use eframe::egui::{self, Color32, Margin, Stroke};
use pin_vault_core::meta::VaultEntryInfo;
use pin_vault_core::OuterLayer;

use crate::app::FrameLayoutReport;
use crate::errors::{probe_outer_layer_status, OuterLayerStatus};
use crate::icon::draw_brand_emblem;
use crate::state::{
    ActiveDialog, BannerKind, ManagerView, ThemePreference, UnlockScope, VaultUiState,
    SECRET_AUTO_CLEAR_DURATION,
};
use crate::theme::{
    font_medium_for, font_regular, human_outer_layer_name, ThemePalette, BODY_SMALL_SIZE,
    HEADLINE_SMALL_SIZE, LABEL_SMALL_SIZE, SPACE_2, SPACE_3, SPACE_4, SPACE_6, TITLE_MEDIUM_SIZE,
    TITLE_SMALL_SIZE,
};
use crate::update_check::{current_app_version, launch_updater};
use crate::widgets::{
    back_tonal_button, countdown_bar, empty_state, filled_button, icon_button, m3_entry_row,
    m3_list_card, m3_search_pill, m3_settings_group, m3_settings_row, m3_snackbar, paint_close_x,
    paint_gear_icon, segmented_control, single_row_chip_bar, status_badge, text_button,
    tonal_button, warning_alert, StatusTone,
};

const MAX_VISIBLE_FILTER_TAGS: usize = 5;
const WIDE_INSPECTOR_BREAKPOINT: f32 = 920.0;

fn settings_icon_button(ui: &mut egui::Ui, palette: &ThemePalette) -> egui::Response {
    icon_button(ui, 40.0, Color32::TRANSPARENT, palette.surface_container, |pt, c| {
        paint_gear_icon(pt, c, 20.0, palette.on_surface_variant);
    })
    .on_hover_text("Settings")
}

fn render_header_left(ui: &mut egui::Ui, palette: &ThemePalette) {
    draw_brand_emblem(ui, 24.0, palette);
    ui.add_space(SPACE_2);
    ui.label(
        egui::RichText::new("PinVault")
            .font(font_medium_for(ui, TITLE_MEDIUM_SIZE))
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
    // visual left-to-right order is [+ Add] [Unlock all] [Gear] on S1b, [Gear] only on S1a.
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
        .inner_margin(Margin::symmetric(16, 8));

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
                        render_header_actions(ui, state, palette, dialog_focus_armed, report);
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
        .fill(palette.primary_container)
        .stroke(Stroke::NONE)
        .inner_margin(Margin::symmetric(16, 6));

    let mut trigger_update = false;
    let mut dismiss = false;
    let resp = egui::TopBottomPanel::top("manager_update_banner")
        .frame(frame)
        .show(ctx, |ui| {
            let panel_w = (ctx.screen_rect().width() - 32.0).max(160.0);
            ui.set_max_width(panel_w);
            ui.allocate_ui_with_layout(
                egui::vec2(panel_w, 32.0),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    let dismiss_resp = icon_button(
                        ui,
                        28.0,
                        Color32::TRANSPARENT,
                        palette.surface_container_high,
                        |painter, c| {
                            paint_close_x(painter, c, 12.0, palette.on_primary_container)
                        },
                    )
                    .on_hover_text("Dismiss");
                    report.record_control(ui, "update_banner:x", dismiss_resp.rect, false);
                    if dismiss_resp.clicked() {
                        dismiss = true;
                    }

                    let update_resp = text_button(ui, palette, "Update", true);
                    report.record_control(ui, "update_banner:Update", update_resp.rect, false);
                    if update_resp.clicked() {
                        trigger_update = true;
                    }

                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.label(
                            egui::RichText::new(format!("Update {version} available"))
                                .font(font_medium_for(ui, BODY_SMALL_SIZE))
                                .color(palette.on_primary_container),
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

fn render_status_toast(ctx: &egui::Context, state: &mut VaultUiState, palette: &ThemePalette, report: &mut FrameLayoutReport) {
    let Some(banner) = state.status_banner.clone() else { return; };
    let tone = match banner.kind {
        BannerKind::Success => StatusTone::Success,
        BannerKind::Info => StatusTone::Neutral,
        BannerKind::Error => StatusTone::Error,
    };
    if m3_snackbar(ctx, palette, &banner.message, tone) {
        state.status_banner = None;
        return;
    }
    let dismiss_rect = ctx.memory(|m| m.area_rect(egui::Id::new("pin_vault_m3_snackbar")))
        .map(|r| egui::Rect::from_center_size(egui::pos2((r.max.x - 24.0).max(r.min.x + 10.0), r.center().y), egui::vec2(20.0, 20.0)))
        .unwrap_or_else(|| {
            let s = ctx.screen_rect();
            egui::Rect::from_center_size(egui::pos2(s.center().x, (s.max.y - 36.0).max(s.min.y)), egui::vec2(20.0, 20.0))
        });
    report.interactive_rects.push(("banner:Dismiss".to_string(), dismiss_rect));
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
                        if !outer_status.ready {
                            let msg = match outer_status.guidance {
                                Some(ref guidance) => {
                                    format!("{}. {guidance}", outer_status.summary)
                                }
                                None => outer_status.summary.clone(),
                            };
                            warning_alert(ui, palette, &msg);
                            ui.add_space(SPACE_4);
                        }
                        let create_resp = empty_state(
                            ui,
                            palette,
                            "No secrets yet",
                            "Add your first secret and set a vault PIN.",
                            "Add first secret",
                        );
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

fn entry_subtitle(entry: &VaultEntryInfo) -> String {
    if let Some(desc) = entry.description.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        return desc.to_string();
    }
    if entry.receivers.len() > 1 {
        format!("Delivers to {} receivers", entry.receivers.len())
    } else if let Some(first) = entry.receivers.first() {
        let target = first.target.trim();
        if target.is_empty() { "Delivers to receiver".to_string() } else { format!("Delivers to {target}") }
    } else if entry.receiver_present == Some(true) {
        "Delivers to receiver".to_string()
    } else {
        "Secret only".to_string()
    }
}

fn entry_trailing_cue(entry: &VaultEntryInfo) -> Option<String> {
    let has_desc = entry.description.as_deref().map(str::trim).is_some_and(|s| !s.is_empty());
    let has_receiver = entry.receiver_present == Some(true) || !entry.receivers.is_empty();
    let kind = entry.kind.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(String::from);
    if entry.receivers.len() > 1 {
        return if has_desc { Some(format!("{} receivers", entry.receivers.len())) } else { kind };
    }
    if kind.is_some() { return kind; }
    if let Some(tag) = entry.tags.first().map(|s| s.trim()).filter(|s| !s.is_empty()) {
        return Some(tag.to_string());
    }
    (has_receiver && has_desc).then(|| "Receiver".to_string())
}

#[allow(clippy::too_many_arguments)]
fn record_horizontal_pill_rects(
    ui: &egui::Ui,
    container: egui::Rect,
    inset_x: f32,
    spacing_x: f32,
    right_aligned: bool,
    font: egui::FontId,
    items: &[(String, String)],
    report: &mut FrameLayoutReport,
) {
    let pad_x = ui.spacing().button_padding.x * 2.0;
    let widths: Vec<f32> = items.iter().map(|(_, t)| ui.painter().layout_no_wrap(t.clone(), font.clone(), Color32::WHITE).size().x + pad_x).collect();
    let total_w = 2.0 * inset_x + widths.iter().sum::<f32>() + spacing_x * items.len().saturating_sub(1) as f32;
    let mut x = if right_aligned { (container.max.x - total_w + inset_x).max(container.min.x + inset_x) } else { container.min.x + inset_x };
    for ((label, _), w) in items.iter().zip(widths) {
        let max_x = (x + w).min(container.max.x - inset_x).max(x + 1.0);
        let rect = egui::Rect::from_min_max(egui::pos2(x, container.min.y + inset_x), egui::pos2(max_x, (container.max.y - inset_x).max(container.min.y + inset_x + 1.0)));
        report.record_control(ui, label, rect, true);
        x += w + spacing_x;
    }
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
                    let sr = m3_search_pill(ui, p, egui::Id::new("home_search_input"), &mut state.search_text, "Search entries, targets, tags...");
                    if focus_search { sr.request_focus(); }
                    report.record_control(ui, "home:search", sr.rect, true);

                    let tags = state.available_tags();
                    if !tags.is_empty() {
                        ui.add_space(SPACE_3);
                        let mut bar_rect = egui::Rect::NOTHING;
                        ui.horizontal(|ui| {
                            bar_rect = ui.scope(|ui| {
                                if single_row_chip_bar(ui, p, egui::Id::new("home_tag_chips"), &tags, &mut state.tag_filter) && state.tag_filter.is_none() {
                                    state.kind_filter = None;
                                }
                            }).response.rect;
                            if state.tag_filter.is_some() || state.kind_filter.is_some() || !state.search_text.trim().is_empty() {
                                let rst = text_button(ui, p, "Reset", true);
                                report.record_control(ui, "home:reset_filters", rst.rect, true);
                                if rst.clicked() { clear_home_filters(state); }
                            }
                        });
                        let vis = tags.len().min(MAX_VISIBLE_FILTER_TAGS);
                        let mut items = vec![("home:chip:All".to_string(), "All".to_string())];
                        items.extend(tags[..vis].iter().map(|t| (format!("home:chip:tag:{t}"), t.clone())));
                        if tags.len() > vis { items.push(("home:chip:more".to_string(), format!("+{} more", tags.len() - vis))); }
                        record_horizontal_pill_rects(ui, bar_rect, 0.0, SPACE_2, false, font_regular(LABEL_SMALL_SIZE), &items, report);
                    }

                    ui.add_space(SPACE_4);
                    let filtered: Vec<VaultEntryInfo> = state.filtered_entries().into_iter().cloned().collect();
                    m3_list_card(ui, p, |ui| {
                        ui.set_min_width(ui.available_width());
                        if filtered.is_empty() {
                            ui.add_space(SPACE_6);
                            ui.vertical_centered(|ui| {
                                ui.label(egui::RichText::new("No matching entries").font(font_medium_for(ui, TITLE_SMALL_SIZE)).color(p.on_surface));
                                ui.add_space(SPACE_2);
                                let clr = tonal_button(ui, p, "Clear filters", true);
                                report.record_control(ui, "home:clear_filters", clr.rect, true);
                                if clr.clicked() { clear_home_filters(state); }
                            });
                            ui.add_space(SPACE_6);
                        } else {
                            let show_insp = inspector_visible(state);
                            for (i, entry) in filtered.iter().enumerate() {
                                let sel = show_insp && state.selected_entry.as_deref() == Some(entry.name.as_str());
                                let has_recv = entry.receiver_present == Some(true) || !entry.receivers.is_empty();
                                let row = m3_entry_row(ui, p, &entry.name, &entry_subtitle(entry), entry_trailing_cue(entry).as_deref(), has_recv, sel, i == 0, i + 1 == filtered.len());
                                report.record_control(ui, &format!("home:entry:{}", entry.name), row.rect, true);
                                if row.clicked() { state.select_entry(Some(entry.name.clone())); state.inspector_open = true; }
                            }
                        }
                    });
                    if !inspector_visible(state) && state.unlock_report.is_some() {
                        ui.add_space(SPACE_4);
                        crate::inspector_ui::render_unlock_report_card(ui, state, p, report);
                    }
                });
            });
        });
    });
    report.central_rect = Some(resp.response.rect);
    report.record_panel("manager_central", resp.response.rect);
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
    let frame = egui::Frame::NONE.fill(p.surface).inner_margin(Margin::symmetric(16, 10));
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
                    ui.spacing_mut().item_spacing.y = 2.0;

                    ui.horizontal(|ui| {
                        let back = back_tonal_button(ui, p, "Back to vault");
                        report.record_control(ui, "settings:Back to vault", back.rect, true);
                        if back.clicked() { state.view = ManagerView::Entries; }
                        ui.add_space(SPACE_2);
                        ui.label(egui::RichText::new("Settings").font(font_medium_for(ui, HEADLINE_SMALL_SIZE)).color(p.on_surface));
                    });
                    ui.add_space(SPACE_2);

                    let path_text = state.vault_dir.display().to_string();
                    let outer_label = human_outer_layer_name(&outer_status.layer_name);
                    m3_settings_group(ui, p, "Vault & Location", |ui| {
                        m3_settings_row(ui, p, "Vault location", Some(&path_text), true, |ui| {
                            let reload = tonal_button(ui, p, "Reload from disk", true);
                            report.record_control(ui, "settings:Reload from disk", reload.rect, true);
                            if reload.clicked() {
                                match state.refresh() {
                                    Ok(()) => state.status_banner = Some(crate::state::StatusBanner::success("Reloaded entry metadata from disk.")),
                                    Err(err) => state.status_banner = Some(crate::state::StatusBanner::error(crate::errors::friendly_error_message(&err))),
                                }
                            }
                        });
                        m3_settings_row(ui, p, "Device protection", Some(&outer_label), false, |ui| {
                            let (lbl, tone) = if outer_status.ready { ("Ready", StatusTone::Success) } else { ("Setup required", StatusTone::Warning) };
                            status_badge(ui, p, lbl, tone);
                        });
                        if !outer_status.ready {
                            let msg = match outer_status.guidance {
                                Some(ref g) => format!("{}. {g}", outer_status.summary),
                                None => outer_status.summary.clone(),
                            };
                            warning_alert(ui, p, &msg);
                            ui.add_space(SPACE_2);
                        }
                    });

                    ui.add_space(SPACE_2);
                    m3_settings_group(ui, p, "Security & PIN", |ui| {
                        m3_settings_row(ui, p, "Vault PIN", None, true, |ui| {
                            let repin = tonal_button(ui, p, "Change PIN", !state.entries.is_empty());
                            report.record_control(ui, "settings:Change PIN", repin.rect, true);
                            if repin.clicked() { state.open_repin_dialog(); *dialog_focus_armed = true; }
                        });
                        let active_hygiene = state.viewed_secret.is_some() || state.clipboard_dirty;
                        m3_settings_row(ui, p, "Memory & clipboard hygiene", None, false, |ui| {
                            if active_hygiene {
                                let clear = tonal_button(ui, p, "Clear now", true);
                                report.record_control(ui, "settings:Clear now", clear.rect, true);
                                if clear.clicked() { state.wipe_clipboard_now(); }
                            } else {
                                ui.label(egui::RichText::new("Clean").font(font_medium_for(ui, BODY_SMALL_SIZE)).color(p.on_surface_variant));
                            }
                        });
                        if let Some(ref view) = state.viewed_secret {
                            let rem = view.remaining_secs(now);
                            countdown_bar(ui, p, rem, SECRET_AUTO_CLEAR_DURATION.as_secs(), &format!("Secret active · clears in {rem}s"));
                            ui.add_space(SPACE_2);
                        }
                        if let Some(clip_rem) = state.clipboard_remaining_secs(now) {
                            countdown_bar(ui, p, clip_rem, SECRET_AUTO_CLEAR_DURATION.as_secs(), &format!("Clipboard clears in {clip_rem}s"));
                            ui.add_space(SPACE_2);
                        }
                    });

                    ui.add_space(SPACE_2);
                    m3_settings_group(ui, p, "Preferences & Updates", |ui| {
                        let mut seg_rect = egui::Rect::NOTHING;
                        m3_settings_row(ui, p, "Appearance", None, true, |ui| {
                            let opts = [(ThemePreference::System, "System"), (ThemePreference::Light, "Light"), (ThemePreference::Dark, "Dark")];
                            let font = font_medium_for(ui, LABEL_SMALL_SIZE);
                            let pad_x = ui.spacing().button_padding.x * 2.0;
                            let seg_w: f32 = opts.iter().map(|(_, l)| ui.painter().layout_no_wrap((*l).to_string(), font.clone(), Color32::WHITE).size().x + pad_x).sum::<f32>() + 10.0;
                            seg_rect = ui.allocate_ui_with_layout(egui::vec2(seg_w, 38.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                segmented_control(ui, p, egui::Id::new("settings_appearance"), &opts, &mut state.theme);
                            }).response.rect;
                        });
                        let theme_items = [("settings:theme:System".to_string(), "System".to_string()), ("settings:theme:Light".to_string(), "Light".to_string()), ("settings:theme:Dark".to_string(), "Dark".to_string())];
                        record_horizontal_pill_rects(ui, seg_rect, 3.0, 2.0, false, font_medium_for(ui, LABEL_SMALL_SIZE), &theme_items, report);

                        let version_label = format!("Version v{}", current_app_version());
                        let avail_update = state.available_update.clone();
                        m3_settings_row(ui, p, &version_label, None, false, |ui| {
                            if let Some(ref ver) = avail_update {
                                let upd = tonal_button(ui, p, &format!("Update to v{ver}"), true);
                                report.record_control(ui, "settings:Update", upd.rect, true);
                                if upd.clicked() {
                                    if let Err(err) = launch_updater() { state.status_banner = Some(crate::state::StatusBanner::error(err)); }
                                }
                            } else {
                                ui.label(egui::RichText::new("Up to date").font(font_regular(BODY_SMALL_SIZE)).color(p.on_surface_muted));
                            }
                        });
                    });

                    ui.add_space(SPACE_2);
                    ui.add(egui::Label::new(egui::RichText::new("Local-only vault. No network ports, no background servers, and no plaintext secrets on disk.").font(font_regular(BODY_SMALL_SIZE)).color(p.on_surface_muted)).wrap());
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
                crate::inspector_ui::render_entry_inspector_panel(ctx, state, palette, now, dialog_focus_armed, true, report);
                render_home_list(ctx, state, palette, report);
            } else if show_inspector {
                crate::inspector_ui::render_entry_inspector_panel(ctx, state, palette, now, dialog_focus_armed, false, report);
            } else {
                render_home_list(ctx, state, palette, report);
            }
        }
    }

    render_status_toast(ctx, state, palette, report);
}
