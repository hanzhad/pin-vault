use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, CornerRadius, Margin, Stroke};
use pin_vault_core::meta::VaultEntryInfo;

use crate::app::FrameLayoutReport;
use crate::state::{EntryUnlockOutcome, UnlockScope, VaultUiState, SECRET_AUTO_CLEAR_DURATION};
use crate::theme::{
    font_medium_for, font_mono, font_regular, ThemePalette, BODY_MEDIUM_SIZE, BODY_SMALL_SIZE,
    HEADLINE_SMALL_SIZE, LABEL_LARGE_SIZE, MONO_BODY_SIZE, RADIUS_CHIP, RADIUS_MEDIUM, RADIUS_PILL,
    RADIUS_SMALL, SPACE_1, SPACE_2, SPACE_3, SPACE_4, TITLE_SMALL_SIZE,
};
use crate::widgets::{
    back_tonal_button, countdown_bar, filled_button, icon_button, m3_menu_item, m3_menu_popup,
    paint_close_x, paint_copy_icon, paint_edit_icon, paint_eye_icon, paint_lock_icon,
    paint_more_dots, paint_trash_icon, status_badge, text_button, tonal_button, warning_alert,
    StatusTone,
};

const DRAWER_WIDTH: f32 = 420.0;
const COPIED_FEEDBACK_DURATION: Duration = Duration::from_secs(2);

/// Render the `S2` Entry Inspector (`S2a` Locked / `S2b` Revealed) as a right slide-over drawer
/// on wide windows (`as_drawer = true`) or a full-width drill-down panel on compact windows.
pub fn render_entry_inspector_panel(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    palette: &ThemePalette,
    now: Instant,
    dialog_focus_armed: &mut bool,
    as_drawer: bool,
    report: &mut FrameLayoutReport,
) {
    let frame = egui::Frame::NONE
        .fill(palette.surface_container_lowest)
        .inner_margin(Margin::same(SPACE_4 as i8));

    let draw = |ui: &mut egui::Ui| {
        let panel_w = ui.available_width();
        egui::ScrollArea::vertical()
            .id_salt("detail_scroll")
            .min_scrolled_height(24.0)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_max_width((ui.available_width().min(panel_w) - 12.0).max(160.0));
                if let Some(info) = state.selected_entry_info().cloned() {
                    render_inspector_header(ctx, ui, state, &info, palette, as_drawer, dialog_focus_armed, report);
                    ui.add_space(SPACE_3);
                    if state.viewed_secret.as_ref().is_some_and(|v| v.entry_name == info.name) {
                        render_revealed_secret_card(ctx, ui, state, palette, now, report);
                        ui.add_space(SPACE_3);
                    }
                    if let Some(target) = render_locked_body(ui, &info, palette, report) {
                        state.open_unlock_dialog(UnlockScope::EntryTarget { entry: info.name.clone(), target });
                        *dialog_focus_armed = true;
                    }
                }
                if state.unlock_report.is_some() {
                    ui.add_space(SPACE_4);
                    render_unlock_report_card(ui, state, palette, report);
                }
            });
    };

    if as_drawer {
        let drawer_w = DRAWER_WIDTH.min((ctx.screen_rect().width() - 320.0).max(320.0));
        let resp = egui::SidePanel::right("entry_inspector_drawer")
            .frame(frame)
            .exact_width(drawer_w)
            .resizable(false)
            .show(ctx, draw);
        let rect = resp.response.rect;
        paint_drawer_edge(ctx.layer_painter(resp.response.layer_id), rect, palette);
        report.sidebar_rect = Some(rect);
        report.record_panel("entry_inspector_drawer", rect);
    } else {
        let resp = egui::CentralPanel::default().frame(frame).show(ctx, draw);
        report.central_rect = Some(resp.response.rect);
        report.record_panel("manager_central", resp.response.rect);
    }
}

fn paint_drawer_edge(painter: egui::Painter, rect: egui::Rect, p: &ThemePalette) {
    if p.is_dark {
        painter.vline(rect.min.x, rect.y_range(), Stroke::new(1.0_f32, p.outline_variant));
        return;
    }
    let steps = 8_i32;
    for i in 1..=steps {
        let alpha = ((steps + 1 - i) as f32 / steps as f32 * 16.0).round() as u8;
        painter.vline(
            rect.min.x - i as f32,
            rect.y_range(),
            Stroke::new(1.0_f32, Color32::from_black_alpha(alpha)),
        );
    }
}

fn tonal_card<R>(
    ui: &mut egui::Ui,
    fill: Color32,
    radius: u8,
    margin: i8,
    stroke: Stroke,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    egui::Frame::NONE
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(radius))
        .inner_margin(Margin::same(margin))
        .show(ui, |ui| {
            let w = ui.available_width();
            if w.is_finite() {
                ui.set_min_width(w);
                ui.set_max_width(w);
            }
            body(ui)
        })
}

#[allow(clippy::too_many_arguments)]
fn render_inspector_header(
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    state: &mut VaultUiState,
    info: &VaultEntryInfo,
    p: &ThemePalette,
    as_drawer: bool,
    dialog_focus_armed: &mut bool,
    report: &mut FrameLayoutReport,
) {
    let is_viewing = state.viewed_secret.as_ref().is_some_and(|v| v.entry_name == info.name);
    let has_receivers = info.receiver_present == Some(true) || !info.receivers.is_empty();
    let has_action_buttons = has_receivers || !is_viewing || info.receiver_present.is_none();

    ui.horizontal(|ui| {
        ui.add(egui::Label::new(
            egui::RichText::new(&info.name).font(font_medium_for(ui, HEADLINE_SMALL_SIZE)).color(p.on_surface),
        ).wrap());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let close = if as_drawer {
                icon_button(ui, 32.0, p.surface_container, p.surface_container_high, |painter, c| {
                    paint_close_x(painter, c, 14.0, p.on_surface_variant);
                }).on_hover_text("Close")
            } else {
                back_tonal_button(ui, p, "Back")
            };
            report.record_control(ui, "inspector:close", close.rect, true);
            if close.clicked() {
                state.inspector_open = false;
                state.clear_viewed_secret();
            }
            if !has_action_buttons {
                render_more_menu(ctx, ui, state, info, p, dialog_focus_armed, report);
            }
        });
    });

    if let Some(ref desc) = info.description {
        ui.add_space(SPACE_1);
        ui.add(egui::Label::new(
            egui::RichText::new(desc).font(font_regular(BODY_MEDIUM_SIZE)).color(p.on_surface_variant),
        ).wrap());
    }

    if info.kind.is_some() || !info.tags.is_empty() {
        ui.add_space(SPACE_2);
        ui.horizontal_wrapped(|ui| {
            if let Some(ref kind) = info.kind {
                status_badge(ui, p, kind, StatusTone::Neutral);
            }
            for tag in info.tags.iter().take(3) {
                status_badge(ui, p, tag, StatusTone::Neutral);
            }
        });
    }

    if has_action_buttons {
        ui.add_space(SPACE_3);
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
            render_more_menu(ctx, ui, state, info, p, dialog_focus_armed, report);
        });
    }
}

fn render_more_menu(
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    state: &mut VaultUiState,
    info: &VaultEntryInfo,
    p: &ThemePalette,
    dialog_focus_armed: &mut bool,
    report: &mut FrameLayoutReport,
) {
    let menu_id = ui.make_persistent_id(("inspector_more_menu", &info.name));
    let more_btn = icon_button(ui, 36.0, p.surface_container, p.surface_container_high, |painter, c| {
        paint_more_dots(painter, c, p.on_surface_variant);
    }).on_hover_text("More actions");
    report.record_control(ui, "detail:more", more_btn.rect, true);

    let mut is_open = ctx.data(|d| d.get_temp::<bool>(menu_id).unwrap_or(false));
    if more_btn.clicked() {
        is_open = !is_open;
    }

    if is_open {
        let menu_w = 188.0;
        let screen = ctx.screen_rect();
        let x = (more_btn.rect.right() - menu_w).clamp(8.0, (screen.right() - menu_w - 8.0).max(8.0));
        let pos = egui::pos2(x, more_btn.rect.bottom() + SPACE_1);
        let mut close_menu = false;

        let popup = m3_menu_popup(ctx, p, menu_id, pos, |ui| {
            let edit = m3_menu_item(ui, p, "Edit entry", false, |painter, c, fg| {
                paint_edit_icon(painter, c, 15.0, fg);
            });
            report.record_control(ui, "menu:Edit", edit.rect, false);
            if edit.clicked() {
                state.open_update_dialog();
                *dialog_focus_armed = true;
                close_menu = true;
            }
            if info.receiver_present == Some(false) {
                let verify = m3_menu_item(ui, p, "Verify & unlock", false, |painter, c, fg| {
                    paint_lock_icon(painter, c, 15.0, fg);
                });
                report.record_control(ui, "menu:Verify & unlock", verify.rect, false);
                if verify.clicked() {
                    state.open_unlock_dialog(UnlockScope::Selected(info.name.clone()));
                    *dialog_focus_armed = true;
                    close_menu = true;
                }
            }
            let del = m3_menu_item(ui, p, "Delete entry", true, |painter, c, fg| {
                paint_trash_icon(painter, c, 15.0, fg);
            });
            report.record_control(ui, "menu:Delete", del.rect, false);
            if del.clicked() {
                state.open_remove_dialog();
                *dialog_focus_armed = true;
                close_menu = true;
            }
        });

        let esc = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let outside_click = !more_btn.clicked()
            && ctx.input(|i| i.pointer.any_pressed())
            && ctx
                .input(|i| i.pointer.interact_pos())
                .is_some_and(|pt| !popup.response.rect.contains(pt) && !more_btn.rect.contains(pt));
        if close_menu || esc || outside_click {
            is_open = false;
        }
    }

    ctx.data_mut(|d| d.insert_temp(menu_id, is_open));
}

fn tonal_icon_button(
    ui: &mut egui::Ui,
    label: &str,
    enabled: bool,
    bg: Color32,
    hover_bg: Color32,
    fg: Color32,
    paint_icon: impl FnOnce(&egui::Painter, egui::Pos2, Color32),
) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(label.to_string(), font_medium_for(ui, LABEL_LARGE_SIZE), fg);
    let sense = if enabled { egui::Sense::click() } else { egui::Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(galley.size().x + 48.0, 36.0), sense);
    if ui.is_rect_visible(rect) {
        let fill = if enabled && resp.hovered() { hover_bg } else { bg };
        ui.painter().rect_filled(rect, CornerRadius::same(RADIUS_PILL), fill);
        paint_icon(ui.painter(), egui::pos2(rect.left() + 20.0, rect.center().y), fg);
        ui.painter().galley(egui::pos2(rect.left() + 34.0, rect.center().y - galley.size().y * 0.5), galley, fg);
    }
    resp
}

fn render_revealed_secret_card(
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
    let urgent = remaining <= 5;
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
    let copied_recently = state.clipboard_dirty
        && state.clipboard_clear_at.is_some_and(|clear_at| {
            clear_at.saturating_duration_since(now)
                > SECRET_AUTO_CLEAR_DURATION.saturating_sub(COPIED_FEEDBACK_DURATION)
        });

    let (mut clear_now, mut toggle_reveal, mut copy_secret) = (false, false, false);
    let card_stroke = Stroke::new(1.0_f32, if urgent { p.warning } else { p.primary });

    tonal_card(ui, p.surface_container_low, RADIUS_MEDIUM, SPACE_3 as i8, card_stroke, |ui| {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Decrypted secret").font(font_medium_for(ui, TITLE_SMALL_SIZE)).color(p.on_surface));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let clear = text_button(ui, p, "Clear now", true);
                report.record_control(ui, "viewed:Clear now", clear.rect, true);
                if clear.clicked() {
                    clear_now = true;
                }
            });
        });

        ui.add_space(SPACE_2);
        countdown_bar(ui, p, remaining, SECRET_AUTO_CLEAR_DURATION.as_secs(), "Clears in");

        ui.add_space(SPACE_2);
        tonal_card(ui, p.surface_container_lowest, RADIUS_SMALL, SPACE_2 as i8, Stroke::NONE, |ui| {
            ui.add(
                egui::Label::new(egui::RichText::new(&display_secret).font(font_mono(MONO_BODY_SIZE)).color(p.on_surface))
                    .wrap()
                    .selectable(revealed && can_copy),
            );
        });

        ui.add_space(SPACE_2);
        ui.horizontal_wrapped(|ui| {
            let lbl = if revealed { "Hide" } else { "Reveal" };
            let rev = tonal_icon_button(ui, lbl, true, p.surface_container, p.surface_container_high, p.on_surface, |painter, c, fg| {
                paint_eye_icon(painter, c, 16.0, revealed, fg);
            });
            report.record_control(ui, &format!("viewed:{lbl}"), rev.rect, true);
            if rev.clicked() {
                toggle_reveal = true;
            }

            let (cp_lbl, cp_bg, cp_hover, cp_fg) = if copied_recently {
                ("Copied", p.success_container, p.success_container, p.on_success_container)
            } else if can_copy {
                ("Copy", p.surface_container, p.surface_container_high, p.on_surface)
            } else {
                ("Copy", p.surface_container, p.surface_container, p.on_surface_muted)
            };
            let cp = tonal_icon_button(ui, cp_lbl, can_copy, cp_bg, cp_hover, cp_fg, |painter, c, fg| {
                paint_copy_icon(painter, c, 16.0, copied_recently, fg);
            });
            report.record_control(ui, "viewed:Copy", cp.rect, true);
            if cp.clicked() && can_copy {
                copy_secret = true;
            }

            if let Some(secs) = state.clipboard_remaining_secs(now) {
                status_badge(ui, p, &format!("Clipboard clears in {secs}s"), StatusTone::Success);
            }
        });

        if !can_copy {
            ui.add_space(SPACE_2);
            warning_alert(ui, p, "Binary secret cannot be copied.");
        }

        if !note_text.is_empty() {
            ui.add_space(SPACE_3);
            ui.label(egui::RichText::new("Encrypted note").font(font_medium_for(ui, BODY_SMALL_SIZE)).color(p.on_surface_variant));
            ui.add_space(SPACE_1);
            ui.add(egui::Label::new(egui::RichText::new(&note_text).font(font_regular(BODY_SMALL_SIZE)).color(p.on_surface)).wrap());
        }

        ui.add_space(SPACE_3);
        ui.label(egui::RichText::new("Verified receivers").font(font_medium_for(ui, BODY_SMALL_SIZE)).color(p.on_surface_variant));
        ui.add_space(SPACE_1);
        if verified.is_empty() {
            ui.label(egui::RichText::new("None (secret only)").font(font_regular(BODY_SMALL_SIZE)).color(p.on_surface_muted));
        } else {
            for (target, tags, cmd) in &verified {
                tonal_card(ui, p.surface_container_lowest, RADIUS_CHIP, SPACE_2 as i8, Stroke::NONE, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let t = if target.is_empty() { "(default)" } else { target.as_str() };
                        ui.label(egui::RichText::new(t).font(font_medium_for(ui, BODY_SMALL_SIZE)).color(p.on_surface));
                        for tag in tags {
                            status_badge(ui, p, tag, StatusTone::Neutral);
                        }
                    });
                    ui.add(egui::Label::new(egui::RichText::new(cmd).font(font_mono(BODY_SMALL_SIZE)).color(p.on_surface_variant)).wrap().selectable(true));
                });
                ui.add_space(SPACE_1);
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

fn render_locked_body(
    ui: &mut egui::Ui,
    info: &VaultEntryInfo,
    p: &ThemePalette,
    report: &mut FrameLayoutReport,
) -> Option<String> {
    let mut deliver_target = None;
    let has_receivers = info.receiver_present == Some(true) || !info.receivers.is_empty();

    if has_receivers || info.receiver_present.is_none() {
        ui.label(egui::RichText::new("Receivers").font(font_medium_for(ui, TITLE_SMALL_SIZE)).color(p.on_surface));
        ui.add_space(SPACE_2);

        if !info.receivers.is_empty() {
            for recv in &info.receivers {
                let card_id = ui.make_persistent_id(("receiver_row_card", &info.name, &recv.target));
                let card_hovered = ui.ctx().data(|d| d.get_temp::<egui::Rect>(card_id)).is_some_and(|r| ui.rect_contains_pointer(r));
                let card_resp = tonal_card(ui, p.surface_container_low, RADIUS_SMALL, 10, Stroke::NONE, |ui| {
                    ui.horizontal(|ui| {
                        ui.horizontal_wrapped(|ui| {
                            let t = if recv.target.is_empty() { "(default)" } else { recv.target.as_str() };
                            ui.label(egui::RichText::new(t).font(font_medium_for(ui, TITLE_SMALL_SIZE)).color(p.on_surface));
                            for tag in &recv.tags {
                                status_badge(ui, p, tag, StatusTone::Neutral);
                            }
                        });
                        if !recv.target.is_empty() {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let (rect, resp) = ui.allocate_exact_size(egui::vec2(58.0, 24.0), egui::Sense::click());
                                if (card_hovered || resp.hovered() || resp.has_focus()) && ui.is_rect_visible(rect) {
                                    if resp.hovered() || resp.has_focus() {
                                        ui.painter().rect_filled(rect, CornerRadius::same(RADIUS_CHIP), p.primary_container);
                                    }
                                    let g = ui.painter().layout_no_wrap("Deliver".to_string(), font_medium_for(ui, BODY_SMALL_SIZE), p.primary);
                                    ui.painter().galley(rect.center() - g.size() * 0.5, g, p.primary);
                                }
                                report.record_control(ui, &format!("receiver:deliver:{}", recv.target), rect, true);
                                if resp.clicked() {
                                    deliver_target = Some(recv.target.clone());
                                }
                            });
                        }
                    });
                    ui.add_space(SPACE_1);
                    ui.add(egui::Label::new(egui::RichText::new(&recv.command).font(font_mono(BODY_SMALL_SIZE)).color(p.on_surface_variant)).wrap().selectable(true));
                });
                ui.ctx().data_mut(|d| d.insert_temp(card_id, card_resp.response.rect));
                ui.add_space(SPACE_2);
            }
        } else if let Some(ref cmd) = info.receiver_command {
            tonal_card(ui, p.surface_container_low, RADIUS_SMALL, 10, Stroke::NONE, |ui| {
                if let Some(ref target) = info.receiver_target {
                    ui.label(egui::RichText::new(target).font(font_medium_for(ui, TITLE_SMALL_SIZE)).color(p.on_surface));
                }
                ui.add(egui::Label::new(egui::RichText::new(cmd).font(font_mono(BODY_SMALL_SIZE)).color(p.on_surface_variant)).wrap().selectable(true));
            });
            ui.add_space(SPACE_2);
        }

        ui.label(egui::RichText::new("Verified from encrypted file on unlock").font(font_regular(BODY_SMALL_SIZE)).color(p.on_surface_muted));
        if let Some(ref exp) = info.expects {
            ui.label(egui::RichText::new(format!("Expects: {exp}")).font(font_regular(BODY_SMALL_SIZE)).color(p.on_surface_muted));
        }
    } else {
        ui.label(egui::RichText::new("Secret only — no delivery command configured.").font(font_regular(BODY_SMALL_SIZE)).color(p.on_surface_muted));
    }

    if info.kind.is_some() || !info.tags.is_empty() {
        ui.add_space(SPACE_4);
        ui.label(egui::RichText::new("Details").font(font_medium_for(ui, TITLE_SMALL_SIZE)).color(p.on_surface));
        ui.add_space(SPACE_2);
        tonal_card(ui, p.surface_container_low, RADIUS_SMALL, SPACE_3 as i8, Stroke::NONE, |ui| {
            egui::Grid::new(("entry_details_grid", &info.name)).num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
                if let Some(ref kind) = info.kind {
                    ui.label(egui::RichText::new("Kind").font(font_regular(BODY_SMALL_SIZE)).color(p.on_surface_muted));
                    ui.label(egui::RichText::new(kind).font(font_regular(BODY_SMALL_SIZE)).color(p.on_surface));
                    ui.end_row();
                }
                if !info.tags.is_empty() {
                    ui.label(egui::RichText::new("Tags").font(font_regular(BODY_SMALL_SIZE)).color(p.on_surface_muted));
                    ui.add(egui::Label::new(egui::RichText::new(info.tags.join(", ")).font(font_regular(BODY_SMALL_SIZE)).color(p.on_surface)).wrap());
                    ui.end_row();
                }
            });
        });
    }

    deliver_target
}

pub(crate) fn render_unlock_report_card(
    ui: &mut egui::Ui,
    state: &mut VaultUiState,
    p: &ThemePalette,
    report: &mut FrameLayoutReport,
) {
    let Some(ref unlock_report) = state.unlock_report else {
        return;
    };
    let mut dismiss = false;
    tonal_card(ui, p.surface_container_low, RADIUS_SMALL, SPACE_3 as i8, Stroke::NONE, |ui| {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Unlock results").font(font_medium_for(ui, TITLE_SMALL_SIZE)).color(p.on_surface));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let btn = text_button(ui, p, "Dismiss", true);
                report.record_control(ui, "report:Dismiss", btn.rect, true);
                if btn.clicked() {
                    dismiss = true;
                }
            });
        });
        ui.add_space(SPACE_2);
        for item in &unlock_report.results {
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(&item.name).font(font_medium_for(ui, BODY_SMALL_SIZE)).color(p.on_surface));
                match &item.outcome {
                    EntryUnlockOutcome::Delivered => {
                        status_badge(ui, p, "Delivered", StatusTone::Success);
                    }
                    EntryUnlockOutcome::SkippedNoReceiver => {
                        status_badge(ui, p, "Skipped (no receiver)", StatusTone::Neutral);
                    }
                    EntryUnlockOutcome::Failed(reason) => {
                        status_badge(ui, p, "Failed", StatusTone::Error);
                        ui.add(egui::Label::new(egui::RichText::new(reason).font(font_regular(BODY_SMALL_SIZE)).color(p.error)).wrap());
                    }
                }
            });
            ui.add_space(SPACE_1);
        }
    });
    if dismiss {
        state.unlock_report = None;
    }
}
