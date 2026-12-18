use std::time::Instant;

use eframe::egui::{self, Color32, CornerRadius, Margin, Stroke};
use pin_vault_core::meta::VaultEntryInfo;
use pin_vault_core::OuterLayer;

use crate::app::FrameLayoutReport;
use crate::errors::{probe_outer_layer_status, OuterLayerStatus};
use crate::icon::draw_brand_emblem;
use crate::state::{
    BannerKind, EntryUnlockOutcome, ManagerView, ThemePreference, UnlockScope, VaultUiState,
    SECRET_AUTO_CLEAR_DURATION,
};
use crate::theme::{
    ThemePalette, BODY_SIZE, CAPTION_SIZE, CONTROL_HEIGHT, CORNER_RADIUS, PAGE_TITLE_SIZE,
    SECTION_HEADING_SIZE, SPACE_MD, SPACE_SM, SPACE_XS,
};
use crate::update_check::launch_updater;
use crate::widgets::{
    badge_pill, countdown_bar, info_alert, section_card, warning_alert,
};

const MAX_VISIBLE_CARD_TAGS: usize = 3;

fn primary_button(ui: &mut egui::Ui, palette: &ThemePalette, text: &str) -> egui::Response {
    ui.add(
        egui::Button::new(egui::RichText::new(text).color(Color32::WHITE).strong())
            .fill(palette.accent_primary)
            .stroke(Stroke::new(1.0_f32, palette.accent_primary)),
    )
}

fn danger_button(ui: &mut egui::Ui, palette: &ThemePalette, text: &str) -> egui::Response {
    ui.add(
        egui::Button::new(egui::RichText::new(text).color(palette.danger_fg).strong())
            .fill(palette.danger_bg)
            .stroke(Stroke::new(1.0_f32, palette.danger)),
    )
}

fn render_header_left(
    ui: &mut egui::Ui,
    state: &VaultUiState,
    palette: &ThemePalette,
    outer_status: &OuterLayerStatus,
) {
    draw_brand_emblem(ui, 22.0, palette);
    ui.label(
        egui::RichText::new("PinVault")
            .size(SECTION_HEADING_SIZE)
            .strong()
            .color(palette.text_primary),
    );

    let count = state.entries.len();
    let count_text = if count == 1 {
        "1 entry".to_string()
    } else {
        format!("{count} entries")
    };
    let count_resp = badge_pill(ui, &count_text, palette.bg_elevated, palette.text_secondary);
    count_resp.on_hover_text(format!("Vault path: {}", state.vault_dir.display()));

    let (outer_label, outer_bg, outer_fg) = if outer_status.ready {
        (
            format!("Outer: {}", outer_status.layer_name),
            palette.success_bg,
            palette.success_fg,
        )
    } else {
        (
            format!("Outer: {} (setup)", outer_status.layer_name),
            palette.warning_bg,
            palette.warning_fg,
        )
    };
    let outer_resp = badge_pill(ui, &outer_label, outer_bg, outer_fg);
    outer_resp.on_hover_text(format!(
        "{}\nVault path: {}",
        outer_status.summary,
        state.vault_dir.display()
    ));
}

fn render_header_actions(
    ui: &mut egui::Ui,
    state: &mut VaultUiState,
    palette: &ThemePalette,
    dialog_focus_armed: &mut bool,
    report: &mut FrameLayoutReport,
) {
    let add_resp = primary_button(ui, palette, "+ Add Secret");
    report.record_control(ui, "header:+ Add Secret", add_resp.rect, false);
    if add_resp.clicked() {
        state.open_add_dialog();
        *dialog_focus_armed = true;
    }

    let unlock_resp = ui.add_enabled(
        !state.entries.is_empty(),
        egui::Button::new("Unlock All"),
    );
    report.record_control(ui, "header:Unlock All", unlock_resp.rect, false);
    if unlock_resp.clicked() {
        state.open_unlock_dialog(UnlockScope::All);
        *dialog_focus_armed = true;
    }

    let nav_label = match state.view {
        ManagerView::Entries => "Vault & Settings",
        ManagerView::VaultSettings => "<- Back to Entries",
    };
    let nav_resp = ui.button(nav_label);
    report.record_control(ui, &format!("header:{nav_label}"), nav_resp.rect, false);
    if nav_resp.clicked() {
        state.view = match state.view {
            ManagerView::Entries => ManagerView::VaultSettings,
            ManagerView::VaultSettings => ManagerView::Entries,
        };
    }
}

fn render_header_bar(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    palette: &ThemePalette,
    outer_status: &OuterLayerStatus,
    dialog_focus_armed: &mut bool,
    report: &mut FrameLayoutReport,
) {
    let frame = egui::Frame::NONE
        .fill(palette.bg_sidebar)
        .stroke(Stroke::new(1.0_f32, palette.border_subtle))
        .inner_margin(Margin::symmetric(12, 8));

    let resp = egui::TopBottomPanel::top("manager_header")
        .frame(frame)
        .show(ctx, |ui| {
            let max_w = ui.available_width();
            if max_w.is_finite() {
                ui.set_max_width(max_w);
            }
            if max_w >= 840.0 {
                ui.horizontal(|ui| {
                    ui.horizontal_wrapped(|ui| {
                        render_header_left(ui, state, palette, outer_status);
                    });
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width().max(1.0), CONTROL_HEIGHT),
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            ui.horizontal(|ui| {
                                render_header_actions(
                                    ui,
                                    state,
                                    palette,
                                    dialog_focus_armed,
                                    report,
                                );
                            });
                        },
                    );
                });
            } else {
                ui.vertical(|ui| {
                    ui.horizontal_wrapped(|ui| {
                        render_header_left(ui, state, palette, outer_status);
                    });
                    ui.add_space(SPACE_XS);
                    ui.horizontal_wrapped(|ui| {
                        render_header_actions(ui, state, palette, dialog_focus_armed, report);
                    });
                });
            }
        });

    report.header_rect = Some(resp.response.rect);
    report.record_panel("manager_header", resp.response.rect);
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
                    let dismiss_resp = ui.small_button("x");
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

fn render_status_banner_panel(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    palette: &ThemePalette,
    report: &mut FrameLayoutReport,
) {
    let Some(banner) = state.status_banner.clone() else {
        return;
    };

    let (bg, border, fg, prefix) = match banner.kind {
        BannerKind::Info => (palette.info_bg, palette.info, palette.info_fg, "Info"),
        BannerKind::Success => (
            palette.success_bg,
            palette.success,
            palette.success_fg,
            "Success",
        ),
        BannerKind::Error => (palette.danger_bg, palette.danger, palette.danger_fg, "Error"),
    };

    let frame = egui::Frame::NONE
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, border))
        .inner_margin(Margin::symmetric(12, 5));

    let mut dismiss = false;
    let resp = egui::TopBottomPanel::top("manager_status")
        .frame(frame)
        .show(ctx, |ui| {
            let panel_w = (ctx.screen_rect().width() - 28.0).max(160.0);
            ui.set_max_width(panel_w);
            ui.vertical(|ui| {
                ui.set_max_width(panel_w);
                ui.allocate_ui_with_layout(
                    egui::vec2(panel_w, 24.0),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        let dismiss_resp = ui.small_button("Dismiss");
                        report.record_control(ui, "banner:Dismiss", dismiss_resp.rect, false);
                        if dismiss_resp.clicked() {
                            dismiss = true;
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.label(
                                egui::RichText::new(format!("{prefix}:"))
                                    .size(BODY_SIZE)
                                    .strong()
                                    .color(fg),
                            );
                        });
                    },
                );
                egui::ScrollArea::vertical()
                    .id_salt("status_banner_scroll")
                    .max_height(48.0)
                    .min_scrolled_height(18.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.set_max_width((panel_w - 14.0).max(120.0));
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&banner.message)
                                    .size(BODY_SIZE)
                                    .color(fg),
                            )
                            .wrap_mode(egui::TextWrapMode::Wrap),
                        );
                    });
            });
        });

    report.record_panel("manager_status", resp.response.rect);
    if dismiss {
        state.status_banner = None;
    }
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
        .fill(palette.bg_canvas)
        .inner_margin(Margin::same(12));

    let resp = egui::CentralPanel::default()
        .frame(panel_frame)
        .show(ctx, |ui| {
            let panel_w = ui.available_width();
            egui::ScrollArea::vertical()
                .id_salt("onboarding_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let max_w = panel_w.min(600.0);
                    ui.set_max_width(panel_w);
                    ui.vertical_centered(|ui| {
                        ui.set_max_width(max_w);
                        section_card(ui, palette, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                draw_brand_emblem(ui, 26.0, palette);
                                ui.label(
                                    egui::RichText::new("PinVault — Local Secret Vault")
                                        .size(PAGE_TITLE_SIZE)
                                        .strong()
                                        .color(palette.text_primary),
                                );
                            });
                            ui.add_space(SPACE_XS);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(
                                        "Encrypt local secrets on disk with zero network access.",
                                    )
                                    .size(BODY_SIZE)
                                    .color(palette.text_secondary),
                                )
                                .wrap(),
                            );
                            ui.add_space(SPACE_SM);

                            for (step, text) in [
                                ("1.", "One Vault PIN and the machine outer layer protect all entries."),
                                ("2.", "Optional receiver commands receive decrypted secrets via stdin without a shell."),
                                ("3.", "Secrets stay encrypted at rest and auto-clear after 30 seconds."),
                            ] {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        egui::RichText::new(step)
                                            .size(BODY_SIZE)
                                            .strong()
                                            .color(palette.accent_text),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(text)
                                                .size(BODY_SIZE)
                                                .color(palette.text_primary),
                                        )
                                        .wrap(),
                                    );
                                });
                            }

                            ui.add_space(SPACE_SM);
                            if outer_status.ready {
                                info_alert(ui, palette, &outer_status.summary);
                            } else {
                                let msg = match outer_status.guidance {
                                    Some(ref guidance) => {
                                        format!("{}. {guidance}", outer_status.summary)
                                    }
                                    None => outer_status.summary.clone(),
                                };
                                warning_alert(ui, palette, &msg);
                            }

                            ui.add_space(SPACE_SM);
                            ui.horizontal_wrapped(|ui| {
                                let create_resp =
                                    primary_button(ui, palette, "+ Create First Secret");
                                report.record_control(
                                    ui,
                                    "onboarding:+ Create First Secret",
                                    create_resp.rect,
                                    true,
                                );
                                if create_resp.clicked() {
                                    state.open_add_dialog();
                                    *dialog_focus_armed = true;
                                }

                                let refresh_resp = ui.button("Refresh Vault");
                                report.record_control(
                                    ui,
                                    "onboarding:Refresh Vault",
                                    refresh_resp.rect,
                                    true,
                                );
                                if refresh_resp.clicked() {
                                    if let Err(err) = state.refresh() {
                                        state.status_banner = Some(crate::state::StatusBanner::error(
                                            crate::errors::friendly_error_message(&err),
                                        ));
                                    }
                                }

                                let settings_resp = ui.button("Vault & Settings");
                                report.record_control(
                                    ui,
                                    "onboarding:Vault & Settings",
                                    settings_resp.rect,
                                    true,
                                );
                                if settings_resp.clicked() {
                                    state.view = ManagerView::VaultSettings;
                                }
                            });
                        });
                    });
                });
        });

    report.central_rect = Some(resp.response.rect);
    report.record_panel("onboarding_central", resp.response.rect);
}

fn render_sidebar_entry_card(
    ui: &mut egui::Ui,
    entry: &VaultEntryInfo,
    is_selected: bool,
    palette: &ThemePalette,
    report: &mut FrameLayoutReport,
) -> bool {
    let fill = if is_selected {
        palette.bg_elevated
    } else {
        palette.bg_card
    };
    let stroke = if is_selected {
        Stroke::new(1.5_f32, palette.accent_primary)
    } else {
        Stroke::new(1.0_f32, palette.border_subtle)
    };

    let card = egui::Frame::NONE
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(CORNER_RADIUS as u8))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            let max_w = ui.available_width();
            if max_w.is_finite() {
                ui.set_max_width(max_w);
                ui.set_min_width(max_w);
            }
            ui.add(
                egui::Label::new(
                    egui::RichText::new(&entry.name)
                        .size(BODY_SIZE)
                        .strong()
                        .color(palette.text_primary),
                )
                .wrap(),
            );
            ui.add_space(SPACE_XS);
            ui.horizontal_wrapped(|ui| {
                badge_pill(ui, "v4", palette.info_bg, palette.info_fg);

                match entry.receiver_present {
                    Some(true) => {
                        badge_pill(ui, "Receiver", palette.success_bg, palette.success_fg);
                    }
                    Some(false) | None => {
                        badge_pill(
                            ui,
                            "Secret only",
                            palette.bg_elevated,
                            palette.text_secondary,
                        );
                    }
                }

                if let Some(ref kind) = entry.kind {
                    badge_pill(ui, kind, palette.bg_input, palette.text_muted);
                }

                let shown = entry.tags.len().min(MAX_VISIBLE_CARD_TAGS);
                for tag in entry.tags.iter().take(shown) {
                    badge_pill(ui, tag, palette.bg_input, palette.text_secondary);
                }
                let overflow = entry.tags.len().saturating_sub(shown);
                if overflow > 0 {
                    badge_pill(
                        ui,
                        &format!("+{overflow}"),
                        palette.bg_input,
                        palette.text_muted,
                    );
                }
            });
        });

    let interactive = ui.interact(
        card.response.rect,
        ui.make_persistent_id(format!("entry_card_{}", entry.name)),
        egui::Sense::click(),
    );
    report.record_control(
        ui,
        &format!("sidebar:entry:{}", entry.name),
        interactive.rect,
        true,
    );
    interactive.clicked()
}

fn render_sidebar(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    palette: &ThemePalette,
    dialog_focus_armed: &mut bool,
    report: &mut FrameLayoutReport,
) {
    let frame = egui::Frame::NONE
        .fill(palette.bg_sidebar)
        .stroke(Stroke::new(1.0_f32, palette.border_subtle))
        .inner_margin(Margin::same(10));

    let sidebar_max = (ctx.screen_rect().width() * 0.38).clamp(210.0, 320.0);
    let resp = egui::SidePanel::left("manager_sidebar")
        .frame(frame)
        .default_width(248.0)
        .min_width(210.0)
        .max_width(sidebar_max)
        .resizable(true)
        .show(ctx, |ui| {
            let inner_cap = (248.0_f32.min(sidebar_max) - 20.0).max(160.0);
            ui.set_max_width(ui.available_width().min(inner_cap));

            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), CONTROL_HEIGHT),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    if !state.search_text.is_empty() {
                        let clear_resp = ui.button("×");
                        report.record_control(ui, "sidebar:clear_search", clear_resp.rect, false);
                        if clear_resp.clicked() {
                            state.search_text.clear();
                        }
                    }
                    let search_w = (ui.available_width() - 2.0).max(80.0);
                    let search_resp = ui.add(
                        egui::TextEdit::singleline(&mut state.search_text)
                            .hint_text("Search name, tag, kind...")
                            .desired_width(search_w),
                    );
                    report.record_control(ui, "sidebar:search", search_resp.rect, false);
                },
            );

            ui.add_space(SPACE_XS);
            let tags = state.available_tags();
            let kinds = state.available_kinds();
            let has_tags = !tags.is_empty();

            ui.horizontal_wrapped(|ui| {
                let selected_tag = state
                    .tag_filter
                    .clone()
                    .unwrap_or_else(|| "All tags".to_string());
                let tag_combo = egui::ComboBox::from_id_salt("sidebar_tag_filter")
                    .selected_text(selected_tag)
                    .width(94.0)
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_label(state.tag_filter.is_none(), "All tags")
                            .clicked()
                        {
                            state.tag_filter = None;
                        }
                        for tag in &tags {
                            let active = state.tag_filter.as_deref() == Some(tag.as_str());
                            if ui.selectable_label(active, tag).clicked() {
                                state.tag_filter = Some(tag.clone());
                            }
                        }
                    });
                report.record_control(ui, "sidebar:tag_filter", tag_combo.response.rect, false);

                let selected_kind = state
                    .kind_filter
                    .clone()
                    .unwrap_or_else(|| "All kinds".to_string());
                let kind_combo = egui::ComboBox::from_id_salt("sidebar_kind_filter")
                    .selected_text(selected_kind)
                    .width(94.0)
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_label(state.kind_filter.is_none(), "All kinds")
                            .clicked()
                        {
                            state.kind_filter = None;
                        }
                        for kind in &kinds {
                            let active = state.kind_filter.as_deref() == Some(kind.as_str());
                            if ui.selectable_label(active, kind).clicked() {
                                state.kind_filter = Some(kind.clone());
                            }
                        }
                    });
                report.record_control(ui, "sidebar:kind_filter", kind_combo.response.rect, false);

                let active_filters = usize::from(!state.search_text.trim().is_empty())
                    + usize::from(state.tag_filter.is_some())
                    + usize::from(state.kind_filter.is_some());
                if active_filters > 0 {
                    let reset_resp = ui.button(format!("Reset ({active_filters})"));
                    report.record_control(ui, "sidebar:reset_filters", reset_resp.rect, false);
                    if reset_resp.clicked() {
                        state.search_text.clear();
                        state.tag_filter = None;
                        state.kind_filter = None;
                    }
                }
            });

            ui.add_space(SPACE_XS);
            ui.horizontal_wrapped(|ui| {
                let unlock_tag_resp = ui.add_enabled(
                    has_tags,
                    egui::Button::new("Unlock by Tag..."),
                );
                report.record_control(ui, "sidebar:Unlock by Tag...", unlock_tag_resp.rect, false);
                if unlock_tag_resp.clicked() {
                    state.open_unlock_dialog(UnlockScope::ByTag);
                    *dialog_focus_armed = true;
                }
            });

            let filtered: Vec<VaultEntryInfo> =
                state.filtered_entries().into_iter().cloned().collect();
            ui.add_space(SPACE_XS);
            ui.label(
                egui::RichText::new(format!(
                    "{} of {} entries",
                    filtered.len(),
                    state.entries.len()
                ))
                .size(CAPTION_SIZE)
                .color(palette.text_muted),
            );
            ui.separator();

            let scroll_max_w = ui.available_width();
            egui::ScrollArea::vertical()
                .id_salt("sidebar_entries_scroll")
                .min_scrolled_height(24.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let safe_w = (ui.available_width().min(scroll_max_w) - 14.0).max(120.0);
                    ui.set_max_width(safe_w);
                    if filtered.is_empty() {
                        section_card(ui, palette, |ui| {
                            ui.label(
                                egui::RichText::new("No matching entries")
                                    .size(BODY_SIZE)
                                    .strong()
                                    .color(palette.text_primary),
                            );
                            ui.add_space(SPACE_XS);
                            let reset_btn = ui.button("Reset Filters");
                            report.record_control(
                                ui,
                                "sidebar:empty_reset_filters",
                                reset_btn.rect,
                                true,
                            );
                            if reset_btn.clicked() {
                                state.search_text.clear();
                                state.tag_filter = None;
                                state.kind_filter = None;
                            }
                        });
                    } else {
                        for entry in &filtered {
                            let is_selected =
                                state.selected_entry.as_deref() == Some(entry.name.as_str());
                            if render_sidebar_entry_card(ui, entry, is_selected, palette, report) {
                                state.select_entry(Some(entry.name.clone()));
                            }
                            ui.add_space(SPACE_XS);
                        }
                    }
                });
        });

    report.sidebar_rect = Some(resp.response.rect);
    report.record_panel("manager_sidebar", resp.response.rect);
}

fn render_entry_hero_card(
    ui: &mut egui::Ui,
    state: &mut VaultUiState,
    info: &VaultEntryInfo,
    palette: &ThemePalette,
    dialog_focus_armed: &mut bool,
    report: &mut FrameLayoutReport,
) {
    section_card(ui, palette, |ui| {
        ui.add(
            egui::Label::new(
                egui::RichText::new(&info.name)
                    .size(PAGE_TITLE_SIZE)
                    .strong()
                    .color(palette.text_primary),
            )
            .wrap(),
        );
        ui.add_space(SPACE_XS);
        ui.horizontal_wrapped(|ui| {
            badge_pill(ui, "v4", palette.info_bg, palette.info_fg);
            match info.receiver_present {
                Some(true) => {
                    badge_pill(ui, "Receiver", palette.success_bg, palette.success_fg);
                }
                Some(false) => {
                    badge_pill(
                        ui,
                        "Secret only",
                        palette.bg_elevated,
                        palette.text_secondary,
                    );
                }
                None => {
                    badge_pill(
                        ui,
                        "Receiver unverified",
                        palette.warning_bg,
                        palette.warning_fg,
                    );
                }
            }
            if let Some(ref kind) = info.kind {
                badge_pill(ui, kind, palette.bg_elevated, palette.text_primary);
            }
            for tag in &info.tags {
                badge_pill(ui, tag, palette.bg_input, palette.text_secondary);
            }
        });

        if let Some(ref desc) = info.description {
            ui.add_space(SPACE_SM);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(desc)
                        .size(BODY_SIZE)
                        .color(palette.text_secondary),
                )
                .wrap(),
            );
        }

        if info.receiver_present == Some(false) {
            ui.add_space(SPACE_XS);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(
                        "Display hint: no receiver in .meta; unlock verifies .bin",
                    )
                    .size(CAPTION_SIZE)
                    .color(palette.text_muted),
                )
                .wrap(),
            );
        }

        ui.add_space(SPACE_MD);
        let is_viewing_this = state
            .viewed_secret
            .as_ref()
            .is_some_and(|v| v.entry_name == info.name);

        ui.horizontal_wrapped(|ui| {
            let view_label = if is_viewing_this {
                "Lock / Clear View"
            } else {
                "View Secret"
            };
            let view_resp = primary_button(ui, palette, view_label);
            report.record_control(ui, &format!("detail:{view_label}"), view_resp.rect, true);
            if view_resp.clicked() {
                if is_viewing_this {
                    state.clear_viewed_secret();
                } else {
                    state.open_view_secret_prompt();
                    *dialog_focus_armed = true;
                }
            }

            let unlock_resp = ui.button("Unlock & Deliver");
            report.record_control(ui, "detail:Unlock & Deliver", unlock_resp.rect, true);
            if unlock_resp.clicked() {
                state.open_unlock_dialog(UnlockScope::Selected(info.name.clone()));
                *dialog_focus_armed = true;
            }

            let edit_resp = ui.button("Edit");
            report.record_control(ui, "detail:Edit", edit_resp.rect, true);
            if edit_resp.clicked() {
                state.open_update_dialog();
                *dialog_focus_armed = true;
            }

            let delete_resp = danger_button(ui, palette, "Delete");
            report.record_control(ui, "detail:Delete", delete_resp.rect, true);
            if delete_resp.clicked() {
                state.open_remove_dialog();
                *dialog_focus_armed = true;
            }
        });
    });
}

fn render_viewed_secret_card(
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    state: &mut VaultUiState,
    palette: &ThemePalette,
    now: Instant,
    report: &mut FrameLayoutReport,
) {
    let Some(ref view) = state.viewed_secret else {
        return;
    };

    let entry_name = view.entry_name.clone();
    let remaining = view.remaining_secs(now);
    let revealed = view.revealed;
    let secret_len = view.secret_len;
    let can_copy = view.secret_utf8.is_some();
    let note_text = view.note.as_str().to_string();
    let receiver_cmd = view.receiver_command.as_str().to_string();
    let display_secret = if revealed {
        view.secret_utf8
            .as_ref()
            .map(|s| s.as_str().to_string())
            .unwrap_or_else(|| format!("<binary secret: {secret_len} bytes>"))
    } else {
        format!("•••••••• ({secret_len} bytes)")
    };

    let mut clear_now = false;
    let mut toggle_reveal = false;
    let mut copy_secret = false;

    egui::Frame::NONE
        .fill(palette.bg_card)
        .stroke(Stroke::new(1.5_f32, palette.accent_primary))
        .corner_radius(CornerRadius::same(CORNER_RADIUS as u8))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            let max_w = ui.available_width();
            if max_w.is_finite() {
                ui.set_max_width(max_w);
                ui.set_min_width(max_w);
            }
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(format!("Active Viewed Secret — {entry_name}"))
                            .size(SECTION_HEADING_SIZE)
                            .strong()
                            .color(palette.text_primary),
                    )
                    .wrap(),
                );
                let clear_resp = ui.button("Clear Now");
                report.record_control(ui, "viewed:Clear Now", clear_resp.rect, true);
                if clear_resp.clicked() {
                    clear_now = true;
                }
            });

            ui.add_space(SPACE_XS);
            countdown_bar(
                ui,
                palette,
                remaining,
                SECRET_AUTO_CLEAR_DURATION.as_secs(),
                &format!("Auto-clears in {remaining}s"),
            );

            ui.add_space(SPACE_SM);
            egui::Frame::NONE
                .fill(palette.bg_input)
                .stroke(Stroke::new(1.0_f32, palette.border_subtle))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    let max_w = ui.available_width();
                    if max_w.is_finite() {
                        ui.set_max_width(max_w);
                        ui.set_min_width(max_w);
                    }
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(&display_secret)
                                .monospace()
                                .color(palette.text_primary),
                        )
                        .wrap()
                        .selectable(revealed && can_copy),
                    );
                });

            ui.add_space(SPACE_SM);
            ui.horizontal_wrapped(|ui| {
                let toggle_label = if revealed { "Hide" } else { "Reveal" };
                let reveal_resp = ui.button(toggle_label);
                report.record_control(ui, &format!("viewed:{toggle_label}"), reveal_resp.rect, true);
                if reveal_resp.clicked() {
                    toggle_reveal = true;
                }

                let copy_resp = ui.add_enabled(can_copy, egui::Button::new("Copy Secret"));
                report.record_control(ui, "viewed:Copy Secret", copy_resp.rect, true);
                if copy_resp.clicked() {
                    copy_secret = true;
                }

                if let Some(clip_secs) = state.clipboard_remaining_secs(now) {
                    badge_pill(
                        ui,
                        &format!("Clipboard clears in {clip_secs}s"),
                        palette.info_bg,
                        palette.info_fg,
                    );
                }
            });

            if !can_copy {
                ui.add_space(SPACE_XS);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(
                            "Binary non-UTF-8 secret cannot be copied to the clipboard.",
                        )
                        .size(CAPTION_SIZE)
                        .color(palette.warning),
                    )
                    .wrap(),
                );
            }

            if !note_text.is_empty() {
                ui.add_space(SPACE_SM);
                ui.label(
                    egui::RichText::new("Decrypted Note")
                        .size(CAPTION_SIZE)
                        .strong()
                        .color(palette.text_secondary),
                );
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&note_text)
                            .size(BODY_SIZE)
                            .color(palette.text_primary),
                    )
                    .wrap(),
                );
            }

            ui.add_space(SPACE_SM);
            ui.label(
                egui::RichText::new("AEAD-Verified Receiver Command (.bin)")
                    .size(CAPTION_SIZE)
                    .strong()
                    .color(palette.text_secondary),
            );
            if receiver_cmd.is_empty() {
                ui.label(
                    egui::RichText::new("None (secret only)")
                        .size(BODY_SIZE)
                        .color(palette.text_muted),
                );
            } else {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&receiver_cmd)
                            .monospace()
                            .color(palette.text_primary),
                    )
                    .wrap()
                    .selectable(true),
                );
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

fn render_metadata_card(ui: &mut egui::Ui, info: &VaultEntryInfo, palette: &ThemePalette) {
    section_card(ui, palette, |ui| {
        ui.label(
            egui::RichText::new("Delivery & Metadata")
                .size(SECTION_HEADING_SIZE)
                .strong()
                .color(palette.text_primary),
        );
        ui.add_space(SPACE_XS);
        ui.add(
            egui::Label::new(
                egui::RichText::new(
                    "Display copy (.meta) — unlock executes AEAD-verified payload from .bin",
                )
                .size(CAPTION_SIZE)
                .color(palette.text_muted),
            )
            .wrap(),
        );
        ui.add_space(SPACE_SM);

        for (label, value) in [
            ("Format", info.format.as_deref().unwrap_or("unknown")),
            (
                "Receiver target",
                info.receiver_target.as_deref().unwrap_or("-"),
            ),
            ("Expects", info.expects.as_deref().unwrap_or("-")),
        ] {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    egui::RichText::new(format!("{label}:"))
                        .size(BODY_SIZE)
                        .strong()
                        .color(palette.text_secondary),
                );
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(value)
                            .size(BODY_SIZE)
                            .color(palette.text_primary),
                    )
                    .wrap(),
                );
            });
            ui.add_space(SPACE_XS);
        }

        if !info.receivers.is_empty() {
            ui.label(
                egui::RichText::new(format!("Receivers ({}, display copy):", info.receivers.len()))
                    .size(BODY_SIZE)
                    .strong()
                    .color(palette.text_secondary),
            );
            ui.add_space(SPACE_XS);
            for recv in &info.receivers {
                egui::Frame::NONE
                    .fill(palette.bg_input)
                    .stroke(Stroke::new(1.0_f32, palette.border_subtle))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        let max_w = ui.available_width();
                        if max_w.is_finite() {
                            ui.set_max_width(max_w);
                            ui.set_min_width(max_w);
                        }
                        ui.horizontal_wrapped(|ui| {
                            let target = if recv.target.is_empty() { "(default)" } else { recv.target.as_str() };
                            ui.label(egui::RichText::new(target).size(BODY_SIZE).strong().color(palette.text_primary));
                            for tag in &recv.tags {
                                badge_pill(ui, tag, palette.bg_elevated, palette.text_secondary);
                            }
                        });
                        ui.add(
                            egui::Label::new(egui::RichText::new(&recv.command).monospace().color(palette.text_primary))
                                .wrap()
                                .selectable(true),
                        );
                    });
                ui.add_space(SPACE_XS);
            }
            return;
        }
        ui.label(
            egui::RichText::new("Receiver command (display copy):")
                .size(BODY_SIZE)
                .strong()
                .color(palette.text_secondary),
        );
        ui.add_space(SPACE_XS);
        egui::Frame::NONE
            .fill(palette.bg_input)
            .stroke(Stroke::new(1.0_f32, palette.border_subtle))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::same(8))
            .show(ui, |ui| {
                let max_w = ui.available_width();
                if max_w.is_finite() {
                    ui.set_max_width(max_w);
                    ui.set_min_width(max_w);
                }
                let cmd_text = info.receiver_command.as_deref().unwrap_or("-");
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(cmd_text)
                            .monospace()
                            .color(palette.text_primary),
                    )
                    .wrap()
                    .selectable(info.receiver_command.is_some()),
                );
            });
    });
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
    report: &mut FrameLayoutReport,
) {
    let frame = egui::Frame::NONE
        .fill(palette.bg_canvas)
        .inner_margin(Margin::same(12));

    let resp = egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
        let panel_w = ui.available_width();
        egui::ScrollArea::vertical()
            .id_salt("detail_scroll")
            .min_scrolled_height(24.0)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_max_width((ui.available_width().min(panel_w) - 14.0).max(160.0));
                if let Some(info) = state.selected_entry_info().cloned() {
                    if state.viewed_secret.is_some() {
                        render_viewed_secret_card(ctx, ui, state, palette, now, report);
                        ui.add_space(SPACE_MD);
                    }
                    render_entry_hero_card(ui, state, &info, palette, dialog_focus_armed, report);
                    ui.add_space(SPACE_MD);
                    render_metadata_card(ui, &info, palette);
                } else {
                    section_card(ui, palette, |ui| {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(
                                    "Select an entry from the sidebar to inspect its metadata.",
                                )
                                .size(BODY_SIZE)
                                .color(palette.text_secondary),
                            )
                            .wrap(),
                        );
                    });
                }

                if state.unlock_report.is_some() {
                    ui.add_space(SPACE_MD);
                    render_unlock_report_card(ui, state, palette, report);
                }
            });
    });

    report.central_rect = Some(resp.response.rect);
    report.record_panel("manager_central", resp.response.rect);
}

fn render_vault_settings_view(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    palette: &ThemePalette,
    outer_status: &OuterLayerStatus,
    now: Instant,
    dialog_focus_armed: &mut bool,
    report: &mut FrameLayoutReport,
) {
    let frame = egui::Frame::NONE
        .fill(palette.bg_canvas)
        .inner_margin(Margin::same(12));

    let resp = egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
        let panel_w = ui.available_width();
        egui::ScrollArea::vertical()
            .id_salt("settings_scroll")
            .min_scrolled_height(24.0)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_max_width((ui.available_width().min(panel_w) - 14.0).max(160.0));
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new("Vault & Settings")
                            .size(PAGE_TITLE_SIZE)
                            .strong()
                            .color(palette.text_primary),
                    );
                    let back_resp = ui.button("<- Back to Entries");
                    report.record_control(ui, "settings:<- Back to Entries", back_resp.rect, true);
                    if back_resp.clicked() {
                        state.view = ManagerView::Entries;
                    }
                });
                ui.add_space(SPACE_MD);

                section_card(ui, palette, |ui| {
                    ui.label(
                        egui::RichText::new("Vault Diagnostics")
                            .size(SECTION_HEADING_SIZE)
                            .strong()
                            .color(palette.text_primary),
                    );
                    ui.add_space(SPACE_SM);

                    ui.label(
                        egui::RichText::new("Vault directory:")
                            .size(CAPTION_SIZE)
                            .strong()
                            .color(palette.text_secondary),
                    );
                    let path_text = state.vault_dir.display().to_string();
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(&path_text)
                                .monospace()
                                .color(palette.text_primary),
                        )
                        .wrap()
                        .selectable(true),
                    );
                    ui.add_space(SPACE_SM);

                    ui.horizontal_wrapped(|ui| {
                        badge_pill(
                            ui,
                            &format!("Entries: {}", state.entries.len()),
                            palette.bg_elevated,
                            palette.text_primary,
                        );
                        badge_pill(
                            ui,
                            &format!("Outer layer: {}", outer_status.layer_name),
                            if outer_status.ready {
                                palette.success_bg
                            } else {
                                palette.warning_bg
                            },
                            if outer_status.ready {
                                palette.success_fg
                            } else {
                                palette.warning_fg
                            },
                        );
                    });

                    ui.add_space(SPACE_SM);
                    if outer_status.ready {
                        info_alert(ui, palette, &outer_status.summary);
                    } else {
                        let msg = match outer_status.guidance {
                            Some(ref g) => format!("{}. {g}", outer_status.summary),
                            None => outer_status.summary.clone(),
                        };
                        warning_alert(ui, palette, &msg);
                    }

                    ui.add_space(SPACE_SM);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(
                                "Local-only posture: zero network ports, zero background servers, and zero secrets in .meta sidecars.",
                            )
                            .size(CAPTION_SIZE)
                            .color(palette.text_muted),
                        )
                        .wrap(),
                    );
                });

                ui.add_space(SPACE_MD);
                section_card(ui, palette, |ui| {
                    ui.label(
                        egui::RichText::new("Clipboard & Active Secret")
                            .size(SECTION_HEADING_SIZE)
                            .strong()
                            .color(palette.text_primary),
                    );
                    ui.add_space(SPACE_SM);

                    if let Some(ref view) = state.viewed_secret {
                        let rem = view.remaining_secs(now);
                        countdown_bar(
                            ui,
                            palette,
                            rem,
                            SECRET_AUTO_CLEAR_DURATION.as_secs(),
                            &format!("Viewed secret '{}' auto-clears in {rem}s", view.entry_name),
                        );
                    } else {
                        ui.label(
                            egui::RichText::new("No decrypted secret is currently held in memory.")
                                .size(BODY_SIZE)
                                .color(palette.text_secondary),
                        );
                    }

                    ui.add_space(SPACE_SM);
                    if let Some(clip_rem) = state.clipboard_remaining_secs(now) {
                        countdown_bar(
                            ui,
                            palette,
                            clip_rem,
                            SECRET_AUTO_CLEAR_DURATION.as_secs(),
                            &format!("Copied secret clipboard wipe in {clip_rem}s"),
                        );
                    } else {
                        ui.label(
                            egui::RichText::new("No active clipboard secret timer.")
                                .size(BODY_SIZE)
                                .color(palette.text_secondary),
                        );
                    }

                    ui.add_space(SPACE_SM);
                    let wipe_resp = ui.button("Wipe Clipboard & Clear Secret");
                    report.record_control(
                        ui,
                        "settings:Wipe Clipboard & Clear Secret",
                        wipe_resp.rect,
                        true,
                    );
                    if wipe_resp.clicked() {
                        state.wipe_clipboard_now();
                    }
                });

                ui.add_space(SPACE_MD);
                section_card(ui, palette, |ui| {
                    ui.label(
                        egui::RichText::new("Vault Maintenance")
                            .size(SECTION_HEADING_SIZE)
                            .strong()
                            .color(palette.text_primary),
                    );
                    ui.add_space(SPACE_SM);

                    ui.horizontal_wrapped(|ui| {
                        let repin_resp = ui.add_enabled(
                            !state.entries.is_empty(),
                            egui::Button::new("Repin Vault"),
                        );
                        report.record_control(ui, "settings:Repin Vault", repin_resp.rect, true);
                        if repin_resp.clicked() {
                            state.open_repin_dialog();
                            *dialog_focus_armed = true;
                        }

                        let refresh_resp = ui.button("Refresh Metadata");
                        report.record_control(
                            ui,
                            "settings:Refresh Metadata",
                            refresh_resp.rect,
                            true,
                        );
                        if refresh_resp.clicked() {
                            if let Err(err) = state.refresh() {
                                state.status_banner = Some(crate::state::StatusBanner::error(
                                    crate::errors::friendly_error_message(&err),
                                ));
                            } else {
                                state.status_banner = Some(crate::state::StatusBanner::success(
                                    "Reloaded entry metadata from disk.",
                                ));
                            }
                        }
                    });
                });

                ui.add_space(SPACE_MD);
                section_card(ui, palette, |ui| {
                    ui.label(
                        egui::RichText::new("Appearance")
                            .size(SECTION_HEADING_SIZE)
                            .strong()
                            .color(palette.text_primary),
                    );
                    ui.add_space(SPACE_SM);
                    ui.horizontal_wrapped(|ui| {
                        for (pref, label) in [
                            (ThemePreference::System, "System"),
                            (ThemePreference::Light, "Light"),
                            (ThemePreference::Dark, "Dark"),
                        ] {
                            let resp = ui.selectable_label(state.theme == pref, label);
                            report.record_control(
                                ui,
                                &format!("settings:theme:{label}"),
                                resp.rect,
                                true,
                            );
                            if resp.clicked() {
                                state.theme = pref;
                            }
                        }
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

    render_header_bar(
        ctx,
        state,
        palette,
        &outer_status,
        dialog_focus_armed,
        report,
    );
    render_update_banner_panel(ctx, state, palette, report);
    render_status_banner_panel(ctx, state, palette, report);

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
            render_sidebar(ctx, state, palette, dialog_focus_armed, report);
            render_entries_detail(ctx, state, palette, now, dialog_focus_armed, report);
        }
    }
}
