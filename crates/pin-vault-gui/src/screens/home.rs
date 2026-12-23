//! Zone B: Mode 1 Home screen (header bar, update strip, onboarding, entry list, and snackbar).

use eframe::egui::{
    self, Align, Color32, CornerRadius, FontId, Id, Layout, Margin, Order, Pos2, Rect, RichText,
    Sense, Vec2, WidgetInfo, WidgetType,
};
use pin_vault_core::meta::VaultEntryInfo;

use crate::errors::OuterLayerStatus;
use crate::kit::icons::{draw_brand_emblem, draw_icon, paint_icon, Icon};
use crate::kit::primitives::{
    alert_banner, filter_chip, ghost_button, ghost_button_with_icon, header_bar, icon_button,
    primary_button_with_icon, search_pill, secondary_button, snackbar, surface_panel,
    tonal_button, tonal_button_with_icon, tonal_card, AlertTone, SnackbarTone,
};
use crate::kit::tokens::{
    font_body_md, font_body_sm, font_headline_md, font_headline_sm, font_label_md, font_label_sm,
    font_mono_md, font_title_md, Palette, LIST_MAX_WIDTH, PAGE_MARGIN, RADIUS_DEFAULT, RADIUS_MD,
    RADIUS_SM, SPACE_LG, SPACE_MD, SPACE_SM, SPACE_XL, SPACE_XS,
};
use crate::state::{ActiveDialog, BannerKind, HomeTab, ManagerView, UnlockScope, VaultUiState};
use crate::update_check::format_display_version;

const MAX_VISIBLE_FILTER_TAGS: usize = 5;
const ONBOARDING_MAX_WIDTH: f32 = 440.0;
const ENTRY_ROW_HEIGHT: f32 = 56.0;
const ENTRY_AVATAR_SIZE: f32 = 32.0;

/// Persistent Home list scroll and keyboard focus state.
#[derive(Debug, Clone, Default)]
pub struct HomeListState {
    pub scroll_offset: f32,
    pub focused_index: Option<usize>,
    scroll_reset_pending: bool,
    last_filter_key: (String, Option<String>, Option<String>, HomeTab),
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

    /// Detect search or filter changes, reset scroll offset, and clamp focus to `[0, count - 1]`.
    pub fn sync_filter_and_clamp(&mut self, state: &mut VaultUiState) -> bool {
        let key = (
            state.search_text.clone(),
            state.tag_filter.clone(),
            state.kind_filter.clone(),
            state.active_tab,
        );
        let changed = key != self.last_filter_key;
        if changed {
            self.last_filter_key = key;
            self.request_scroll_reset();
        }

        let filtered_names: Vec<String> = state
            .visible_entries()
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

fn has_receivers(entry: &VaultEntryInfo) -> bool {
    !entry.receivers.is_empty()
        || entry.receiver_command.is_some()
        || entry.receiver_present == Some(true)
}

fn receiver_count(entry: &VaultEntryInfo) -> usize {
    if !entry.receivers.is_empty() {
        entry.receivers.len()
    } else if entry.receiver_command.is_some() || entry.receiver_present == Some(true) {
        1
    } else {
        0
    }
}

fn truncate_to_width(
    painter: &egui::Painter,
    text: &str,
    font: FontId,
    max_width: f32,
) -> String {
    if max_width <= 8.0 || text.is_empty() {
        return String::new();
    }
    let full = painter.layout_no_wrap(text.to_owned(), font.clone(), Color32::TRANSPARENT);
    if full.size().x <= max_width {
        return text.to_owned();
    }
    let ellipsis = "...";
    let ellipsis_w = painter
        .layout_no_wrap(ellipsis.to_owned(), font.clone(), Color32::TRANSPARENT)
        .size()
        .x;
    if ellipsis_w >= max_width {
        return String::new();
    }
    let budget = max_width - ellipsis_w;
    let mut out = String::new();
    for ch in text.chars() {
        out.push(ch);
        let w = painter
            .layout_no_wrap(out.clone(), font.clone(), Color32::TRANSPARENT)
            .size()
            .x;
        if w > budget {
            out.pop();
            break;
        }
    }
    out.push_str(ellipsis);
    out
}

fn paint_inline_badge(
    painter: &egui::Painter,
    right_x: f32,
    center_y: f32,
    text: &str,
    bg: Color32,
    fg: Color32,
) -> f32 {
    let galley = painter.layout_no_wrap(text.to_owned(), font_label_sm(), fg);
    let badge_w = galley.size().x + 14.0;
    let badge_h = galley.size().y + 6.0;
    let rect = Rect::from_min_size(
        Pos2::new(right_x - badge_w, center_y - badge_h * 0.5),
        Vec2::new(badge_w, badge_h),
    );
    painter.rect_filled(rect, CornerRadius::same(RADIUS_SM), bg);
    let text_pos = Pos2::new(rect.left() + 7.0, rect.center().y - galley.size().y * 0.5);
    painter.galley(text_pos, galley, fg);
    rect.left()
}

/// Render the borderless tonal top header bar.
pub fn render_header(
    ui: &mut egui::Ui,
    state: &mut VaultUiState,
    p: &Palette,
    dialog_focus_armed: &mut bool,
) {
    header_bar(ui, p, |ui| {
        ui.horizontal(|ui| {
            draw_brand_emblem(ui, 24.0, p);
            ui.add_space(SPACE_SM);
            ui.label(
                RichText::new("PinVault")
                    .font(font_headline_sm())
                    .color(p.on_surface),
            );

            if state.view != ManagerView::VaultSettings {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ghost_button_with_icon(ui, p, Icon::Settings, "Settings", true).clicked() {
                        state.view = ManagerView::VaultSettings;
                        state.tag_overflow_open = false;
                    }
                    if !state.entries.is_empty() {
                        ui.add_space(SPACE_SM);
                        if primary_button_with_icon(ui, p, Icon::Unlock, "Unlock all", true)
                            .clicked()
                        {
                            state.open_unlock_dialog(UnlockScope::All);
                            *dialog_focus_armed = true;
                        }
                        ui.add_space(SPACE_SM);
                        if tonal_button_with_icon(ui, p, Icon::Plus, "Add", true).clicked() {
                            state.open_add_dialog();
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
                draw_icon(ui, Icon::Info, 16.0, p.on_secondary_container);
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

/// Render S1a empty-vault onboarding with optional outer-layer warning and sole Primary CTA.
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
            let avail_w = ui.available_width();
            let col_w = (avail_w - PAGE_MARGIN * 2.0).clamp(240.0, ONBOARDING_MAX_WIDTH);
            let avail = ui.available_rect_before_wrap();
            let left = avail.center().x - col_w * 0.5;
            let col_rect = Rect::from_min_max(
                Pos2::new(left, avail.top() + SPACE_XL * 1.5),
                Pos2::new(left + col_w, avail.bottom().max(avail.top() + 480.0)),
            );

            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(col_rect), |ui| {
                ui.set_width(col_w);
                ui.set_max_width(col_w);

                ui.vertical_centered(|ui| {
                    draw_brand_emblem(ui, 48.0, p);
                    ui.add_space(SPACE_LG);
                    ui.label(
                        RichText::new("No secrets yet")
                            .font(font_headline_md())
                            .color(p.on_surface),
                    );
                    ui.add_space(SPACE_SM);
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "Store your first encrypted secret and configure optional CLI receivers for silent delivery.",
                            )
                            .font(font_body_md())
                            .color(p.on_surface_variant),
                        )
                        .wrap(),
                    );
                });

                if !outer_status.ready {
                    ui.add_space(SPACE_LG);
                    let msg = outer_status
                        .guidance
                        .as_deref()
                        .unwrap_or(outer_status.summary.as_str());
                    alert_banner(ui, p, AlertTone::Warning, msg);
                }

                ui.add_space(SPACE_XL);
                ui.vertical_centered(|ui| {
                    if primary_button_with_icon(ui, p, Icon::Plus, "Add first secret", true)
                        .clicked()
                    {
                        state.open_add_dialog();
                        *dialog_focus_armed = true;
                    }
                });
                ui.add_space(SPACE_XL);
            });
        });
}

fn measure_chip_width(ui: &egui::Ui, label: &str, p: &Palette) -> f32 {
    let text_w = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font_label_md(), p.on_surface_variant)
        .size()
        .x;
    (text_w + 20.0).max(40.0)
}

fn render_filter_strip(
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    state: &mut VaultUiState,
    home_state: &mut HomeListState,
    p: &Palette,
    col_w: f32,
) {
    let tags = state.available_tags();
    if tags.is_empty() {
        state.tag_overflow_open = false;
        return;
    }

    let has_active_filters =
        state.tag_filter.is_some() || state.kind_filter.is_some() || !state.search_text.is_empty();
    let reset_w = if has_active_filters {
        measure_chip_width(ui, "Reset", p) + SPACE_SM + 12.0
    } else {
        0.0
    };
    let all_w = measure_chip_width(ui, "All", p);
    let overflow_reserve = measure_chip_width(ui, "+99 more", p) + SPACE_SM;

    let mut visible_count = 0usize;
    let mut used_w = all_w + reset_w;
    for (idx, tag) in tags.iter().enumerate() {
        if visible_count >= MAX_VISIBLE_FILTER_TAGS {
            break;
        }
        let chip_w = measure_chip_width(ui, tag, p) + SPACE_SM;
        let remaining_after = tags.len().saturating_sub(idx + 1);
        let need_overflow = remaining_after > 0;
        let projected = used_w + chip_w + if need_overflow { overflow_reserve } else { 0.0 };
        if projected <= col_w {
            used_w += chip_w;
            visible_count += 1;
        } else {
            break;
        }
    }

    let (visible_tags, overflow_tags) = tags.split_at(visible_count);
    let active_in_overflow = state
        .tag_filter
        .as_deref()
        .is_some_and(|sel| overflow_tags.iter().any(|t| t == sel));

    let mut overflow_anchor: Option<Rect> = None;
    let mut filter_mutated = false;

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = SPACE_SM;
        if filter_chip(ui, p, "All", state.tag_filter.is_none()).clicked() {
            state.tag_filter = None;
            state.tag_overflow_open = false;
            filter_mutated = true;
        }

        for tag in visible_tags {
            let selected = state.tag_filter.as_deref() == Some(tag.as_str());
            if filter_chip(ui, p, tag, selected).clicked() {
                state.tag_filter = if selected { None } else { Some(tag.clone()) };
                state.tag_overflow_open = false;
                filter_mutated = true;
            }
        }

        if !overflow_tags.is_empty() {
            let more_label = format!("+{} more", overflow_tags.len());
            let resp = filter_chip(
                ui,
                p,
                &more_label,
                state.tag_overflow_open || active_in_overflow,
            );
            overflow_anchor = Some(resp.rect);
            if resp.clicked() {
                state.tag_overflow_open = !state.tag_overflow_open;
            }
        } else {
            state.tag_overflow_open = false;
        }

        if has_active_filters && ghost_button(ui, p, "Reset", true).clicked() {
            state.search_text.clear();
            state.tag_filter = None;
            state.kind_filter = None;
            state.tag_overflow_open = false;
            filter_mutated = true;
        }
    });

    if state.tag_overflow_open && !overflow_tags.is_empty() {
        if let Some(anchor) = overflow_anchor {
            let screen = ctx.screen_rect();
            let pop_w = 220.0_f32.min((screen.width() - SPACE_LG * 2.0).max(160.0));
            let pop_x = anchor
                .left()
                .clamp(screen.left() + SPACE_MD, (screen.right() - pop_w - SPACE_MD).max(screen.left() + SPACE_MD));
            let pop_y = (anchor.bottom() + SPACE_XS).min(screen.bottom() - 120.0);

            let area = egui::Area::new(Id::new("home_tag_overflow_popover"))
                .order(Order::Foreground)
                .fixed_pos(Pos2::new(pop_x, pop_y))
                .fade_in(false)
                .show(ctx, |ui| {
                    egui::Frame::NONE
                        .fill(p.surface_container_lowest)
                        .shadow(p.card_shadow())
                        .corner_radius(CornerRadius::same(RADIUS_MD))
                        .inner_margin(Margin::same(SPACE_SM as i8))
                        .show(ui, |ui| {
                            ui.set_width(pop_w - SPACE_SM * 2.0);
                            ui.set_max_width(pop_w - SPACE_SM * 2.0);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = SPACE_XS;
                                for tag in overflow_tags {
                                    let selected =
                                        state.tag_filter.as_deref() == Some(tag.as_str());
                                    if filter_chip(ui, p, tag, selected).clicked() {
                                        state.tag_filter =
                                            if selected { None } else { Some(tag.clone()) };
                                        state.tag_overflow_open = false;
                                        filter_mutated = true;
                                    }
                                }
                            });
                        });
                });

            let clicked_outside = ctx.input(|i| {
                i.pointer.any_pressed()
                    && i.pointer
                        .interact_pos()
                        .is_some_and(|pos| !area.response.rect.contains(pos) && !anchor.contains(pos))
            });
            if clicked_outside {
                state.tag_overflow_open = false;
            }
        }
    }

    if filter_mutated {
        home_state.sync_filter_and_clamp(state);
    }
}

fn render_entry_row(
    ui: &mut egui::Ui,
    entry: &VaultEntryInfo,
    selected: bool,
    focused: bool,
    p: &Palette,
) -> egui::Response {
    let row_w = ui.available_width().max(200.0);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(row_w, ENTRY_ROW_HEIGHT), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, &entry.name));

    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let active_bg = selected || focused || response.hovered() || response.has_focus();
        if active_bg {
            let fill = if selected || focused {
                p.surface_container_low
            } else {
                p.surface_container
            };
            painter.rect_filled(rect, CornerRadius::same(RADIUS_DEFAULT), fill);
        }

        let center_y = rect.center().y;
        let avatar_rect = Rect::from_min_size(
            Pos2::new(rect.left() + SPACE_MD, center_y - ENTRY_AVATAR_SIZE * 0.5),
            Vec2::splat(ENTRY_AVATAR_SIZE),
        );
        let entry_has_receivers = has_receivers(entry);
        let (avatar_bg, avatar_fg) = if entry_has_receivers && (selected || focused) {
            (p.secondary_container, p.on_secondary_container)
        } else {
            (p.surface_container, p.on_surface_variant)
        };
        painter.rect_filled(avatar_rect, CornerRadius::same(RADIUS_SM), avatar_bg);
        let icon_rect = Rect::from_center_size(avatar_rect.center(), Vec2::splat(16.0));
        let icon = if entry_has_receivers {
            Icon::Receiver
        } else {
            Icon::Key
        };
        paint_icon(painter, icon_rect, icon, avatar_fg);

        let chev_rect = Rect::from_center_size(
            Pos2::new(rect.right() - SPACE_MD - 8.0, center_y),
            Vec2::splat(16.0),
        );
        paint_icon(painter, chev_rect, Icon::ChevronRight, p.on_surface_variant);

        let mut right_cursor = chev_rect.left() - SPACE_SM;
        let text_left = avatar_rect.right() + SPACE_MD;

        if let Some(badge_label) = entry.tags.first().or(entry.kind.as_ref()) {
            let (bg, fg) = if selected || focused {
                (p.secondary_container, p.on_secondary_container)
            } else {
                (p.surface_container, p.on_surface_variant)
            };
            if right_cursor - text_left > 160.0 {
                right_cursor = paint_inline_badge(painter, right_cursor, center_y, badge_label, bg, fg)
                    - SPACE_XS;
            }
        }

        let r_count = receiver_count(entry);
        if r_count > 0 && right_cursor - text_left > 210.0 {
            let label = if r_count == 1 {
                "1 receiver".to_owned()
            } else {
                format!("{r_count} receivers")
            };
            right_cursor = paint_inline_badge(
                painter,
                right_cursor,
                center_y,
                &label,
                p.surface_container_high,
                p.on_surface_variant,
            ) - SPACE_XS;
        }

        let text_max_w = (right_cursor - text_left - SPACE_SM).max(40.0);
        let subtitle_src = entry
            .description
            .as_deref()
            .filter(|d| !d.trim().is_empty())
            .or(entry.kind.as_deref());

        let name_text = truncate_to_width(painter, &entry.name, font_mono_md(), text_max_w);
        let name_galley = painter.layout_no_wrap(name_text, font_mono_md(), p.on_surface);

        if let Some(sub) = subtitle_src {
            let sub_text = truncate_to_width(painter, sub, font_body_sm(), text_max_w);
            let sub_galley = painter.layout_no_wrap(sub_text, font_body_sm(), p.on_surface_variant);
            let total_h = name_galley.size().y + 2.0 + sub_galley.size().y;
            let top_y = center_y - total_h * 0.5;
            painter.galley(Pos2::new(text_left, top_y), name_galley, p.on_surface);
            painter.galley(
                Pos2::new(text_left, top_y + total_h - sub_galley.size().y),
                sub_galley,
                p.on_surface_variant,
            );
        } else {
            let top_y = center_y - name_galley.size().y * 0.5;
            painter.galley(Pos2::new(text_left, top_y), name_galley, p.on_surface);
        }
    }

    response
}

/// Render S1b centered Home List with search pill, single-row filter strip, and entry list card.
pub fn render_home_list(
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    state: &mut VaultUiState,
    home_state: &mut HomeListState,
    p: &Palette,
) {
    home_state.sync_filter_and_clamp(state);

    let avail = ui.available_rect_before_wrap();
    let col_w = (avail.width() - PAGE_MARGIN * 2.0).clamp(260.0, LIST_MAX_WIDTH);
    let left = avail.center().x - col_w * 0.5;
    let col_rect = Rect::from_min_max(
        Pos2::new(left, avail.top() + SPACE_LG),
        Pos2::new(left + col_w, avail.bottom()),
    );

    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(col_rect), |ui| {
        ui.set_width(col_w);
        ui.set_max_width(col_w);

            let search_resp = search_pill(
                ui,
                p,
                search_pill_id(),
                &mut state.search_text,
                "Search entries, targets, tags...",
            );
            if search_resp.changed {
                home_state.sync_filter_and_clamp(state);
            }

            ui.add_space(SPACE_SM);
            let (secrets_count, logins_count) = state.tab_counts();
            let mut tab_changed = false;
            surface_panel(
                ui,
                p.surface_container,
                RADIUS_DEFAULT,
                Margin::same(SPACE_XS as i8),
                |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = SPACE_XS;
                        let secrets_label = format!("Secrets ({secrets_count})");
                        let logins_label = format!("Logins ({logins_count})");
                        let secrets_resp = if state.active_tab == HomeTab::Secrets {
                            tonal_button(ui, p, &secrets_label, true)
                        } else {
                            ghost_button(ui, p, &secrets_label, true)
                        };
                        if secrets_resp.clicked() && state.active_tab != HomeTab::Secrets {
                            state.active_tab = HomeTab::Secrets;
                            tab_changed = true;
                        }
                        let logins_resp = if state.active_tab == HomeTab::Logins {
                            tonal_button(ui, p, &logins_label, true)
                        } else {
                            ghost_button(ui, p, &logins_label, true)
                        };
                        if logins_resp.clicked() && state.active_tab != HomeTab::Logins {
                            state.active_tab = HomeTab::Logins;
                            tab_changed = true;
                        }
                    });
                },
            );
            if tab_changed {
                home_state.sync_filter_and_clamp(state);
            }

            if !state.available_tags().is_empty() {
                ui.add_space(SPACE_MD);
                render_filter_strip(ctx, ui, state, home_state, p, col_w);
            }

            ui.add_space(SPACE_MD);

            let mut scroll = egui::ScrollArea::vertical()
                .id_salt(Id::new("home_entries_scroll"))
                .auto_shrink([false, false]);
            if home_state.scroll_reset_pending {
                scroll = scroll.vertical_scroll_offset(0.0);
                home_state.scroll_reset_pending = false;
            }

            let filtered: Vec<VaultEntryInfo> = state
                .visible_entries()
                .into_iter()
                .cloned()
                .collect();

            let mut clicked_row: Option<(usize, String)> = None;
            let mut clear_filters = false;

            let scroll_out = scroll.show(ui, |ui| {
                ui.set_width(col_w);
                ui.set_max_width(col_w);

                if filtered.is_empty() {
                    tonal_card(ui, p, |ui| {
                        ui.vertical_centered(|ui| {
                            ui.add_space(SPACE_MD);
                            draw_icon(ui, Icon::Search, 28.0, p.on_surface_variant);
                            ui.add_space(SPACE_SM);
                            ui.label(
                                RichText::new("No matching entries")
                                    .font(font_title_md())
                                    .color(p.on_surface),
                            );
                            ui.add_space(SPACE_XS);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(
                                        "Try a different search term or clear active filters.",
                                    )
                                    .font(font_body_sm())
                                    .color(p.on_surface_variant),
                                )
                                .wrap(),
                            );
                            ui.add_space(SPACE_MD);
                            if tonal_button(ui, p, "Clear filters", true).clicked() {
                                clear_filters = true;
                            }
                            ui.add_space(SPACE_MD);
                        });
                    });
                } else {
                    tonal_card(ui, p, |ui| {
                        ui.spacing_mut().item_spacing.y = SPACE_XS;
                        for (idx, entry) in filtered.iter().enumerate() {
                            let selected = state.selected_entry.as_deref() == Some(entry.name.as_str());
                            let focused = home_state.focused_index == Some(idx);
                            if render_entry_row(ui, entry, selected, focused, p).clicked() {
                                clicked_row = Some((idx, entry.name.clone()));
                            }
                        }
                    });
                }
                ui.add_space(SPACE_XL * 2.0);
            });

            home_state.scroll_offset = scroll_out.state.offset.y;

            if let Some((idx, name)) = clicked_row {
                home_state.focused_index = Some(idx);
                state.select_entry(Some(name));
                state.inspector_open = true;
            }
            if clear_filters {
                state.search_text.clear();
                state.tag_filter = None;
                state.kind_filter = None;
                state.tag_overflow_open = false;
                home_state.sync_filter_and_clamp(state);
            }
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
        let filtered: Vec<String> = state
            .visible_entries()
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

/// Render the full Mode 1 Home screen (header, update strip, onboarding or list, and snackbar).
pub fn render_home_screen(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    home_state: &mut HomeListState,
    p: &Palette,
    outer_status: &OuterLayerStatus,
    dialog_focus_armed: &mut bool,
) {
    handle_home_shortcuts(ctx, state, home_state, dialog_focus_armed);

    egui::CentralPanel::default()
        .frame(egui::Frame::NONE.fill(p.surface))
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            render_header(ui, state, p, dialog_focus_armed);
            render_update_strip(ctx, ui, state, p);
            ui.spacing_mut().item_spacing.y = SPACE_SM;

            if state.entries.is_empty() {
                render_onboarding(ui, state, p, outer_status, dialog_focus_armed);
            } else {
                render_home_list(ctx, ui, state, home_state, p);
            }
        });

    render_status_snackbar(ctx, state, p);
}
