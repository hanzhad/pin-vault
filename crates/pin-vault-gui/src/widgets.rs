use std::time::Duration;

use eframe::egui::{self, Color32, CornerRadius, Margin, Shadow, Stroke};
use pin_vault_core::delivery::OutputStream;
use zeroize::Zeroizing;

use crate::state::{
    tokenize_receiver_preview, ReceiverMode, ReceiverPreset, ReceiverProbeCache,
    ReceiverProbeResult,
};
use crate::theme::{
    font_medium_for, font_regular, ThemePalette, BODY_MEDIUM_SIZE, BODY_SMALL_SIZE,
    CAPTION_SIZE, CARD_PADDING, CORNER_RADIUS, HEADLINE_SMALL_SIZE, LABEL_LARGE_SIZE,
    LABEL_SMALL_SIZE, MONO_BODY_SIZE, RADIUS_CHIP, RADIUS_LARGE, RADIUS_MEDIUM, RADIUS_PILL,
    RADIUS_SEARCH_PILL, RADIUS_SMALL, SPACE_1, SPACE_2, SPACE_3, SPACE_4, SPACE_6, SPACE_SM,
    SPACE_XS, TITLE_SMALL_SIZE,
};

/// Render a single-line sensitive `TextEdit` and clear its undo history on every frame.
pub fn show_sensitive_singleline(
    ui: &mut egui::Ui,
    id: egui::Id,
    buf: &mut String,
    hint: &str,
    auto_focus: bool,
    password: bool,
    desired_width: Option<f32>,
) -> egui::Response {
    let mut output = egui::TextEdit::singleline(buf)
        .id(id)
        .frame(false)
        .margin(Margin::ZERO)
        .min_size(egui::vec2(0.0, 18.0))
        .password(password)
        .hint_text(hint)
        .desired_width(desired_width.unwrap_or(f32::INFINITY))
        .show(ui);
    output.state.clear_undoer();
    output.state.store(ui.ctx(), id);
    if auto_focus {
        output.response.request_focus();
    }
    output.response
}

/// Purge stored `TextEditState` entries and stop active text input in `egui`.
pub fn clear_egui_sensitive_memory(ctx: &egui::Context) {
    ctx.memory_mut(|mem| {
        mem.data
            .remove_by_type::<egui::widgets::text_edit::TextEditState>();
        mem.stop_text_input();
    });
}

/// Render a compact, non-clipping status or metadata pill.
pub fn badge_pill(ui: &mut egui::Ui, text: &str, bg: Color32, fg: Color32) -> egui::Response {
    let font_id = egui::FontId::proportional(CAPTION_SIZE);
    let container_w = if ui.max_rect().width().is_finite() {
        ui.max_rect().width()
    } else {
        ui.available_width()
    };
    let max_text_w = if container_w.is_finite() {
        (container_w - 16.0).max(24.0)
    } else {
        f32::INFINITY
    };
    let galley = ui
        .painter()
        .layout(text.to_string(), font_id, fg, max_text_w);
    let pad = egui::vec2(16.0, 6.0);
    let desired = galley.size() + pad;
    let (rect, response) = ui.allocate_exact_size(desired, egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().rect_filled(rect, CornerRadius::same(10), bg);
        let text_pos = egui::pos2(rect.left() + 8.0, rect.center().y - galley.size().y * 0.5);
        ui.painter().galley(text_pos, galley, fg);
    }
    response
}

/// Render a framed content card with consistent padding, fill, border, and corner radius.
pub fn section_card<R>(
    ui: &mut egui::Ui,
    palette: &ThemePalette,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    let radius = CornerRadius::same(CORNER_RADIUS as u8);
    let margin = Margin::same(CARD_PADDING as i8);
    egui::Frame::NONE
        .fill(palette.bg_card)
        .stroke(Stroke::new(1.0_f32, palette.border_subtle))
        .corner_radius(radius)
        .inner_margin(margin)
        .show(ui, |ui| {
            let max_w = ui.available_width();
            if max_w.is_finite() {
                ui.set_max_width(max_w);
                if ui.layout().main_dir() == egui::Direction::TopDown {
                    ui.set_min_width(max_w);
                }
            }
            add_contents(ui)
        })
}

fn alert_box(
    ui: &mut egui::Ui,
    message: &str,
    bg: Color32,
    _border: Color32,
    fg: Color32,
    prefix: &str,
) -> egui::Response {
    egui::Frame::NONE
        .fill(bg)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(RADIUS_SMALL))
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            let max_w = ui.available_width();
            if max_w.is_finite() {
                ui.set_max_width(max_w);
                ui.set_min_width(max_w);
            }
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    egui::RichText::new(format!("{prefix}:"))
                        .font(font_medium_for(ui, BODY_MEDIUM_SIZE))
                        .color(fg),
                );
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(message)
                            .font(font_regular(BODY_MEDIUM_SIZE))
                            .color(fg),
                    )
                    .wrap(),
                );
            });
        })
        .response
}

/// Render a wrapped error alert banner.
pub fn error_alert(ui: &mut egui::Ui, palette: &ThemePalette, message: &str) -> egui::Response {
    alert_box(
        ui,
        message,
        palette.danger_bg,
        palette.danger,
        palette.danger_fg,
        "Error",
    )
}

/// Render a wrapped warning alert banner.
pub fn warning_alert(ui: &mut egui::Ui, palette: &ThemePalette, message: &str) -> egui::Response {
    alert_box(
        ui,
        message,
        palette.warning_bg,
        palette.warning,
        palette.warning_fg,
        "Warning",
    )
}

/// Render a wrapped informational alert banner.
pub fn info_alert(ui: &mut egui::Ui, palette: &ThemePalette, message: &str) -> egui::Response {
    alert_box(
        ui,
        message,
        palette.info_bg,
        palette.info,
        palette.info_fg,
        "Info",
    )
}

/// Render an inline validation error message directly below a form field.
pub fn field_error_text(ui: &mut egui::Ui, palette: &ThemePalette, err: Option<&str>) {
    if let Some(msg) = err {
        ui.add(
            egui::Label::new(
                egui::RichText::new(msg)
                    .size(CAPTION_SIZE)
                    .color(palette.danger),
            )
            .wrap(),
        );
    }
}

/// Render an M3 3 px pill countdown bar that shifts to `warning` at `<= 5 s`.
pub fn countdown_bar(
    ui: &mut egui::Ui,
    palette: &ThemePalette,
    remaining_secs: u64,
    total_secs: u64,
    label: &str,
) {
    let fraction = if total_secs == 0 {
        0.0
    } else {
        (remaining_secs as f32 / total_secs as f32).clamp(0.0, 1.0)
    };
    let urgent = remaining_secs <= 5;
    let bar_fill = if urgent { palette.warning } else { palette.primary };
    let time_color = if urgent { palette.warning } else { palette.on_surface_muted };

    ui.vertical(|ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new(label)
                    .font(font_regular(BODY_SMALL_SIZE))
                    .color(if urgent { palette.warning } else { palette.on_surface_variant }),
            );
            ui.label(
                egui::RichText::new(format!("{remaining_secs}s"))
                    .font(font_medium_for(ui, LABEL_SMALL_SIZE))
                    .color(time_color),
            );
        });
        ui.add_space(SPACE_1);
        let bar_w = ui.available_width().max(60.0);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(bar_w, 3.0), egui::Sense::hover());
        if ui.is_rect_visible(rect) {
            let r = CornerRadius::same(2);
            ui.painter().rect_filled(rect, r, palette.surface_container_highest);
            if fraction > 0.0 {
                let fill_rect = egui::Rect::from_min_size(rect.min, egui::vec2(rect.width() * fraction, rect.height()));
                ui.painter().rect_filled(fill_rect, r, bar_fill);
            }
        }
    });
}

/// Render the receiver mode selector, quick presets, live `argv` preview, and cached path probe.
pub fn receiver_builder_ui(
    ui: &mut egui::Ui,
    palette: &ThemePalette,
    form_receiver: &mut String,
    mode: &mut ReceiverMode,
    preset: &mut ReceiverPreset,
    probe_cache: &mut ReceiverProbeCache,
    field_error: Option<&str>,
) {
    if !form_receiver.trim().is_empty() {
        *mode = ReceiverMode::Command;
    }

    ui.vertical(|ui| {
        ui.horizontal_wrapped(|ui| {
            if ui
                .radio(*mode == ReceiverMode::None, "Secret only")
                .clicked()
            {
                *mode = ReceiverMode::None;
                form_receiver.clear();
            }
            if ui
                .radio(*mode == ReceiverMode::Command, "Deliver to command on stdin")
                .clicked()
            {
                *mode = ReceiverMode::Command;
            }
        });

        if *mode == ReceiverMode::Command {
            ui.add_space(SPACE_XS);
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    egui::RichText::new("Presets:")
                        .size(CAPTION_SIZE)
                        .color(palette.text_muted),
                );
                for candidate in ReceiverPreset::all() {
                    let active = *preset == *candidate;
                    if ui.selectable_label(active, candidate.label()).clicked() {
                        *preset = *candidate;
                        *mode = ReceiverMode::Command;
                        *form_receiver = candidate.template().to_string();
                    }
                }
            });

            ui.add_space(SPACE_XS);
            m3_text_input(
                ui,
                palette,
                ui.make_persistent_id("receiver_builder_cmd"),
                form_receiver,
                "Executable path or command with arguments",
                true,
                field_error.is_some(),
                false,
                None,
            );
            field_error_text(ui, palette, field_error);

            ui.add_space(SPACE_XS);
            match tokenize_receiver_preview(form_receiver) {
                Ok(argv) if argv.is_empty() => {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new("Enter an executable path or command name.")
                                .size(CAPTION_SIZE)
                                .color(palette.text_muted),
                        )
                        .wrap(),
                    );
                }
                Ok(argv) => {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            egui::RichText::new("argv preview:")
                                .size(CAPTION_SIZE)
                                .color(palette.text_secondary),
                        );
                        for (index, token) in argv.iter().enumerate() {
                            badge_pill(
                                ui,
                                &format!("[{index}] {token}"),
                                palette.bg_elevated,
                                palette.text_primary,
                            );
                        }
                    });

                    ui.add_space(SPACE_XS);
                    if let Some(program) = argv.first() {
                        match probe_cache.probe(program) {
                            ReceiverProbeResult::Found(path) => {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(format!(
                                            "Executable ready: {}",
                                            path.display()
                                        ))
                                        .size(CAPTION_SIZE)
                                        .color(palette.success),
                                    )
                                    .wrap(),
                                );
                            }
                            ReceiverProbeResult::Error(msg) => {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(msg.as_str())
                                            .size(CAPTION_SIZE)
                                            .color(palette.warning),
                                    )
                                    .wrap(),
                                );
                            }
                        }
                    }
                }
                Err(msg) => {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(msg)
                                .size(CAPTION_SIZE)
                                .color(palette.danger),
                        )
                        .wrap(),
                    );
                }
            }
        } else {
            ui.add_space(SPACE_XS);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(
                        "Secret stays encrypted without an external receiver command.",
                    )
                    .size(CAPTION_SIZE)
                    .color(palette.text_muted),
                )
                .wrap(),
            );
            field_error_text(ui, palette, field_error);
        }

        ui.add_space(SPACE_SM);
    });
}

/// Semantic tone for M3 inline status badges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusTone {
    Neutral,
    Success,
    Warning,
    Error,
}

/// One captured output line rendered inside `collapsible_output_box`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputLine {
    pub label: String,
    pub stream: OutputStream,
    pub text: Zeroizing<String>,
}

/// Filter selection for `collapsible_output_box`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputFilter {
    All,
    Failed,
    Label(String),
}

fn pill_button(
    ui: &mut egui::Ui,
    p: &ThemePalette,
    label: &str,
    bg: Color32,
    fg: Color32,
    enabled: bool,
) -> egui::Response {
    let (fill, text_color) = if enabled {
        (bg, fg)
    } else if bg == Color32::TRANSPARENT {
        (Color32::TRANSPARENT, p.on_surface_muted)
    } else {
        (p.surface_container_highest, p.on_surface_muted)
    };
    let text = egui::RichText::new(label)
        .font(font_medium_for(ui, LABEL_LARGE_SIZE))
        .color(text_color);
    let btn = egui::Button::new(text)
        .fill(fill)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(RADIUS_PILL))
        .min_size(egui::vec2(0.0, 40.0));
    ui.add_enabled(enabled, btn)
}

/// Render an M3 filled primary pill button (`height: 40 px`, `Stroke::NONE`).
pub fn filled_button(ui: &mut egui::Ui, p: &ThemePalette, label: &str, enabled: bool) -> egui::Response {
    pill_button(ui, p, label, p.primary, p.on_primary, enabled)
}

/// Render an M3 tonal secondary pill button (`height: 40 px`, `Stroke::NONE`).
pub fn tonal_button(ui: &mut egui::Ui, p: &ThemePalette, label: &str, enabled: bool) -> egui::Response {
    pill_button(ui, p, label, p.primary_container, p.on_primary_container, enabled)
}

/// Render an M3 ghost text pill button (`height: 40 px`, `Stroke::NONE`).
pub fn text_button(ui: &mut egui::Ui, p: &ThemePalette, label: &str, enabled: bool) -> egui::Response {
    pill_button(ui, p, label, Color32::TRANSPARENT, p.primary, enabled)
}

/// Render an M3 destructive filled pill button (`height: 40 px`, `Stroke::NONE`).
pub fn danger_filled_button(ui: &mut egui::Ui, p: &ThemePalette, label: &str, enabled: bool) -> egui::Response {
    let on_err = if p.is_dark { Color32::from_rgb(0x41, 0x0E, 0x0B) } else { Color32::WHITE };
    pill_button(ui, p, label, p.error, on_err, enabled)
}

/// Render an M3 filter chip (`height: 32 px`, `radius: 8 px`).
pub fn filter_chip(ui: &mut egui::Ui, p: &ThemePalette, label: &str, selected: bool) -> egui::Response {
    let (bg, fg) = if selected { (p.primary_container, p.on_primary_container) } else { (p.surface_container, p.on_surface_variant) };
    let text = egui::RichText::new(label).font(font_medium_for(ui, LABEL_SMALL_SIZE)).color(fg);
    ui.add(egui::Button::new(text).fill(bg).stroke(Stroke::NONE).corner_radius(CornerRadius::same(RADIUS_CHIP)).min_size(egui::vec2(0.0, 32.0)))
}

/// Render a semantic M3 inline status badge.
pub fn status_badge(ui: &mut egui::Ui, p: &ThemePalette, text: &str, tone: StatusTone) -> egui::Response {
    let (bg, fg) = match tone {
        StatusTone::Neutral => (p.surface_container, p.on_surface_variant),
        StatusTone::Success => (p.success_container, p.on_success_container),
        StatusTone::Warning => (p.warning_container, p.on_warning_container),
        StatusTone::Error => (p.error_container, p.on_error_container),
    };
    badge_pill(ui, text, bg, fg)
}

/// Render an M3 tactile PIN input container (`48 px` height) with vector eye toggle and undoer wipe.
#[allow(clippy::too_many_arguments)]
pub fn tactile_pin_field(
    ui: &mut egui::Ui,
    p: &ThemePalette,
    id: egui::Id,
    pin: &mut String,
    show_pin: &mut bool,
    hint: &str,
    auto_focus: bool,
    has_error: bool,
) -> egui::Response {
    let focused = ui.memory(|m| m.has_focus(id));
    let stroke = if has_error {
        Stroke::new(2.0_f32, p.error)
    } else if focused {
        Stroke::new(2.0_f32, p.primary)
    } else {
        Stroke::new(1.0_f32, p.outline_variant)
    };
    let mut input_response = None;
    egui::Frame::NONE
        .fill(p.surface_container_lowest)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(RADIUS_SMALL))
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.spacing_mut().interact_size.y = 24.0;
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 32.0).max(80.0);
                input_response = Some(show_sensitive_singleline(ui, id, pin, hint, auto_focus, !*show_pin, Some(w)));
                let revealed = *show_pin;
                let eye = icon_button(ui, 24.0, Color32::TRANSPARENT, p.surface_container, |painter, c| {
                    paint_eye_icon(painter, c, 17.0, revealed, p.on_surface_variant);
                })
                .on_hover_text(if revealed { "Hide PIN" } else { "Show PIN" });
                if eye.clicked() {
                    *show_pin = !*show_pin;
                }
            });
        });
    input_response.expect("tactile_pin_field renders input")
}

fn m3_input_frame(p: &ThemePalette, focused: bool, has_error: bool, margin: Margin) -> egui::Frame {
    let stroke = if has_error { Stroke::new(2.0_f32, p.error) } else if focused { Stroke::new(2.0_f32, p.primary) } else { Stroke::new(1.0_f32, p.outline_variant) };
    egui::Frame::NONE.fill(p.surface_container_lowest).stroke(stroke).corner_radius(CornerRadius::same(RADIUS_SMALL)).inner_margin(margin)
}

/// Render an M3 outlined single-line text input with focus and error borders.
#[allow(clippy::too_many_arguments)]
pub fn m3_text_input(ui: &mut egui::Ui, p: &ThemePalette, id: egui::Id, buf: &mut String, hint: &str, monospace: bool, has_error: bool, auto_focus: bool, desired_width: Option<f32>) -> egui::Response {
    m3_text_input_inner(ui, p, id, buf, hint, monospace, has_error, auto_focus, desired_width, Margin::symmetric(12, 10))
}

/// Render a compact M3 outlined single-line text input for nested receiver cards.
#[allow(clippy::too_many_arguments)]
pub fn m3_compact_text_input(ui: &mut egui::Ui, p: &ThemePalette, id: egui::Id, buf: &mut String, hint: &str, monospace: bool, has_error: bool, auto_focus: bool, desired_width: Option<f32>) -> egui::Response {
    m3_text_input_inner(ui, p, id, buf, hint, monospace, has_error, auto_focus, desired_width, Margin::symmetric(10, 5))
}

#[allow(clippy::too_many_arguments)]
fn m3_text_input_inner(ui: &mut egui::Ui, p: &ThemePalette, id: egui::Id, buf: &mut String, hint: &str, monospace: bool, has_error: bool, auto_focus: bool, desired_width: Option<f32>, margin: Margin) -> egui::Response {
    let focused = ui.memory(|m| m.has_focus(id));
    let pad_x = f32::from(margin.left) + f32::from(margin.right);
    let mut out = None;
    m3_input_frame(p, focused, has_error, margin).show(ui, |ui| {
        let inner_w = desired_width.map_or_else(|| ui.available_width().max(40.0), |w| (w - pad_x).max(40.0));
        let mut edit = egui::TextEdit::singleline(buf).id(id).frame(false).margin(Margin::ZERO).min_size(egui::vec2(0.0, 18.0)).hint_text(hint).desired_width(inner_w);
        if monospace { edit = edit.font(egui::TextStyle::Monospace); }
        let resp = ui.add(edit);
        if auto_focus { resp.request_focus(); }
        out = Some(resp);
    });
    out.expect("m3_text_input renders input")
}

/// Render an M3 outlined sensitive single-line input that clears undo history each frame.
#[allow(clippy::too_many_arguments)]
pub fn m3_sensitive_input(ui: &mut egui::Ui, p: &ThemePalette, id: egui::Id, buf: &mut String, hint: &str, password: bool, has_error: bool, auto_focus: bool, desired_width: Option<f32>) -> egui::Response {
    let focused = ui.memory(|m| m.has_focus(id));
    let mut out = None;
    m3_input_frame(p, focused, has_error, Margin::symmetric(12, 10)).show(ui, |ui| {
        let inner_w = desired_width.map_or_else(|| ui.available_width().max(40.0), |w| (w - 24.0).max(40.0));
        out = Some(show_sensitive_singleline(ui, id, buf, hint, auto_focus, password, Some(inner_w)));
    });
    out.expect("m3_sensitive_input renders input")
}

/// Render an M3 outlined sensitive input with an inline vector eye toggle button.
#[allow(clippy::too_many_arguments)]
pub fn m3_sensitive_toggle_input(ui: &mut egui::Ui, p: &ThemePalette, id: egui::Id, buf: &mut String, revealed: &mut bool, hint: &str, has_error: bool, auto_focus: bool) -> (egui::Response, egui::Response) {
    let focused = ui.memory(|m| m.has_focus(id));
    let (mut inp, mut tog) = (None, None);
    m3_input_frame(p, focused, has_error, Margin::symmetric(12, 8)).show(ui, |ui| {
        ui.spacing_mut().interact_size.y = 20.0;
        ui.horizontal(|ui| {
            let w = (ui.available_width() - 30.0).max(80.0);
            inp = Some(show_sensitive_singleline(ui, id, buf, hint, auto_focus, !*revealed, Some(w)));
            let is_shown = *revealed;
            let t = icon_button(ui, 20.0, Color32::TRANSPARENT, p.surface_container, |painter, c| {
                paint_eye_icon(painter, c, 16.0, is_shown, p.on_surface_variant);
            })
            .on_hover_text(if is_shown { "Hide" } else { "Show" });
            if t.clicked() { *revealed = !*revealed; }
            tog = Some(t);
        });
    });
    (inp.expect("renders input"), tog.expect("renders toggle"))
}

/// Render an M3 search pill (`height: 44 px`) with leading search icon and trailing clear `X`.
pub fn m3_search_pill(ui: &mut egui::Ui, p: &ThemePalette, id: egui::Id, query: &mut String, hint: &str) -> egui::Response {
    let stroke = if ui.memory(|m| m.has_focus(id)) { Stroke::new(2.0_f32, p.primary) } else { Stroke::NONE };
    let mut resp = None;
    egui::Frame::NONE.fill(p.surface_container).stroke(stroke).corner_radius(CornerRadius::same(RADIUS_SEARCH_PILL)).inner_margin(Margin::symmetric(14, 8)).show(ui, |ui| {
        ui.spacing_mut().interact_size.y = 28.0;
        ui.horizontal(|ui| {
            let (icon_rect, _) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::hover());
            paint_search_icon(ui.painter(), icon_rect.center(), 18.0, p.on_surface_variant);
            let has_text = !query.is_empty();
            let w = (ui.available_width() - if has_text { 32.0 } else { 4.0 }).max(60.0);
            resp = Some(ui.add(egui::TextEdit::singleline(query).id(id).frame(false).margin(Margin::ZERO).hint_text(hint).desired_width(w)));
            if has_text && icon_button(ui, 24.0, Color32::TRANSPARENT, p.surface_container_high, |pt, c| paint_close_x(pt, c, 12.0, p.on_surface_variant)).on_hover_text("Clear search").clicked() {
                query.clear();
            }
        });
    });
    resp.expect("m3_search_pill renders input")
}

/// Paint a crisp vector gear icon for Settings.
pub fn paint_gear_icon(painter: &egui::Painter, c: egui::Pos2, size: f32, color: Color32) {
    let s = Stroke::new(1.75_f32, color);
    painter.circle_stroke(c, size * 0.16, s);
    painter.circle_stroke(c, size * 0.31, s);
    for i in 0..8 {
        let (dx, dy) = ((i as f32 * std::f32::consts::FRAC_PI_4).cos(), (i as f32 * std::f32::consts::FRAC_PI_4).sin());
        painter.line_segment([egui::pos2(c.x + dx * size * 0.32, c.y + dy * size * 0.32), egui::pos2(c.x + dx * size * 0.44, c.y + dy * size * 0.44)], Stroke::new(2.0_f32, color));
    }
}

/// Paint a crisp vector magnifying glass icon.
pub fn paint_search_icon(painter: &egui::Painter, c: egui::Pos2, size: f32, color: Color32) {
    let (s, r, lens) = (Stroke::new(1.75_f32, color), size * 0.27, egui::pos2(c.x - size * 0.08, c.y - size * 0.08));
    painter.circle_stroke(lens, r, s);
    let d = r * std::f32::consts::FRAC_1_SQRT_2;
    painter.line_segment([egui::pos2(lens.x + d, lens.y + d), egui::pos2(c.x + size * 0.36, c.y + size * 0.36)], s);
}

/// Paint a crisp vector eye icon (slashed when `revealed` is true so clicking hides).
pub fn paint_eye_icon(painter: &egui::Painter, c: egui::Pos2, size: f32, revealed: bool, color: Color32) {
    let (s, rx, ry) = (Stroke::new(1.75_f32, color), size * 0.42, size * 0.25);
    let (mut top, mut bot) = (Vec::with_capacity(9), Vec::with_capacity(9));
    for i in 0..=8 {
        let t = i as f32 / 8.0;
        let (x, arc) = (c.x - rx + 2.0 * rx * t, (t * std::f32::consts::PI).sin() * ry);
        top.push(egui::pos2(x, c.y - arc));
        bot.push(egui::pos2(x, c.y + arc));
    }
    painter.add(egui::Shape::line(top, s));
    painter.add(egui::Shape::line(bot, s));
    painter.circle_filled(c, size * 0.12, color);
    if revealed {
        painter.line_segment([egui::pos2(c.x - rx * 0.85, c.y + ry * 1.15), egui::pos2(c.x + rx * 0.85, c.y - ry * 1.15)], s);
    }
}

/// Paint a crisp vector copy icon, or a checkmark when `copied` is true.
pub fn paint_copy_icon(painter: &egui::Painter, c: egui::Pos2, size: f32, copied: bool, color: Color32) {
    let s = Stroke::new(1.75_f32, color);
    if copied {
        let p1 = egui::pos2(c.x - size * 0.08, c.y + size * 0.26);
        painter.line_segment([egui::pos2(c.x - size * 0.32, c.y + size * 0.02), p1], s);
        painter.line_segment([p1, egui::pos2(c.x + size * 0.34, c.y - size * 0.24)], s);
        return;
    }
    painter.rect_stroke(egui::Rect::from_min_max(egui::pos2(c.x - size * 0.14, c.y - size * 0.14), egui::pos2(c.x + size * 0.34, c.y + size * 0.38)), CornerRadius::same(2), s, egui::StrokeKind::Middle);
    let b = egui::pos2(c.x - size * 0.34, c.y - size * 0.36);
    painter.line_segment([b, egui::pos2(c.x + size * 0.12, b.y)], s);
    painter.line_segment([b, egui::pos2(b.x, c.y + size * 0.14)], s);
}

/// Paint a crisp vector pencil edit icon.
pub fn paint_edit_icon(painter: &egui::Painter, c: egui::Pos2, size: f32, color: Color32) {
    let s = Stroke::new(1.75_f32, color);
    painter.add(egui::Shape::closed_line(vec![
        egui::pos2(c.x - size * 0.36, c.y + size * 0.36), egui::pos2(c.x - size * 0.28, c.y + size * 0.12),
        egui::pos2(c.x + size * 0.16, c.y - size * 0.32), egui::pos2(c.x + size * 0.32, c.y - size * 0.16),
        egui::pos2(c.x - size * 0.12, c.y + size * 0.28),
    ], s));
    painter.line_segment([egui::pos2(c.x + size * 0.06, c.y - size * 0.22), egui::pos2(c.x + size * 0.22, c.y - size * 0.06)], s);
}

/// Paint a crisp vector trash bin icon.
pub fn paint_trash_icon(painter: &egui::Painter, c: egui::Pos2, size: f32, color: Color32) {
    let (s, top_y, bot_y) = (Stroke::new(1.75_f32, color), c.y - size * 0.24, c.y + size * 0.36);
    painter.line_segment([egui::pos2(c.x - size * 0.36, top_y), egui::pos2(c.x + size * 0.36, top_y)], s);
    painter.line_segment([egui::pos2(c.x - size * 0.14, c.y - size * 0.36), egui::pos2(c.x + size * 0.14, c.y - size * 0.36)], s);
    painter.add(egui::Shape::line(vec![egui::pos2(c.x - size * 0.26, top_y), egui::pos2(c.x - size * 0.22, bot_y), egui::pos2(c.x + size * 0.22, bot_y), egui::pos2(c.x + size * 0.26, top_y)], s));
    painter.line_segment([egui::pos2(c.x - size * 0.08, top_y + size * 0.12), egui::pos2(c.x - size * 0.07, bot_y - size * 0.10)], s);
    painter.line_segment([egui::pos2(c.x + size * 0.08, top_y + size * 0.12), egui::pos2(c.x + size * 0.07, bot_y - size * 0.10)], s);
}

/// Paint a crisp vector padlock icon.
pub fn paint_lock_icon(painter: &egui::Painter, c: egui::Pos2, size: f32, color: Color32) {
    let s = Stroke::new(1.75_f32, color);
    let body = egui::Rect::from_min_max(egui::pos2(c.x - size * 0.30, c.y - size * 0.04), egui::pos2(c.x + size * 0.30, c.y + size * 0.36));
    painter.rect_stroke(body, CornerRadius::same(2), s, egui::StrokeKind::Middle);
    let (r, arch_c) = (size * 0.18, egui::pos2(c.x, c.y - size * 0.16));
    let mut arch = vec![egui::pos2(arch_c.x - r, body.top())];
    for i in 0..=6 {
        let a = std::f32::consts::PI + (i as f32) * std::f32::consts::PI / 6.0;
        arch.push(egui::pos2(arch_c.x + a.cos() * r, arch_c.y + a.sin() * r));
    }
    arch.push(egui::pos2(arch_c.x + r, body.top()));
    painter.add(egui::Shape::line(arch, s));
    painter.circle_filled(egui::pos2(c.x, body.center().y), size * 0.06, color);
}

/// Paint a crisp vector chevron pointing right or down.
pub fn paint_chevron(painter: &egui::Painter, c: egui::Pos2, size: f32, down: bool, color: Color32) {
    let (r, s) = (size * 0.35, Stroke::new(1.75_f32, color));
    let (p0, p1, p2) = if down {
        (egui::pos2(c.x - r, c.y - r * 0.5), egui::pos2(c.x, c.y + r * 0.55), egui::pos2(c.x + r, c.y - r * 0.5))
    } else {
        (egui::pos2(c.x - r * 0.5, c.y - r), egui::pos2(c.x + r * 0.55, c.y), egui::pos2(c.x - r * 0.5, c.y + r))
    };
    painter.line_segment([p0, p1], s);
    painter.line_segment([p1, p2], s);
}

/// Paint a crisp vector left-pointing arrow.
pub fn paint_back_arrow(painter: &egui::Painter, c: egui::Pos2, size: f32, color: Color32) {
    let (r, s) = (size * 0.38, Stroke::new(1.75_f32, color));
    let left = egui::pos2(c.x - r, c.y);
    painter.line_segment([left, egui::pos2(c.x + r, c.y)], s);
    painter.line_segment([left, egui::pos2(left.x + r * 0.75, c.y - r * 0.75)], s);
    painter.line_segment([left, egui::pos2(left.x + r * 0.75, c.y + r * 0.75)], s);
}

/// Paint a crisp vector close `X` glyph.
pub fn paint_close_x(painter: &egui::Painter, c: egui::Pos2, size: f32, color: Color32) {
    let (r, s) = (size * 0.32, Stroke::new(1.75_f32, color));
    painter.line_segment([egui::pos2(c.x - r, c.y - r), egui::pos2(c.x + r, c.y + r)], s);
    painter.line_segment([egui::pos2(c.x + r, c.y - r), egui::pos2(c.x - r, c.y + r)], s);
}

/// Paint three vertical overflow dots.
pub fn paint_more_dots(painter: &egui::Painter, c: egui::Pos2, color: Color32) {
    for dy in [-4.5_f32, 0.0, 4.5] { painter.circle_filled(egui::pos2(c.x, c.y + dy), 1.6, color); }
}

/// Paint a clean vector key (secret) or terminal chevron (receiver) glyph inside an entry avatar.
pub fn paint_entry_avatar_glyph(painter: &egui::Painter, c: egui::Pos2, has_receiver: bool, color: Color32) {
    let s = Stroke::new(1.75_f32, color);
    if has_receiver {
        painter.line_segment([egui::pos2(c.x - 5.0, c.y - 3.5), egui::pos2(c.x - 1.0, c.y)], s);
        painter.line_segment([egui::pos2(c.x - 1.0, c.y), egui::pos2(c.x - 5.0, c.y + 3.5)], s);
        painter.line_segment([egui::pos2(c.x + 0.5, c.y + 3.5), egui::pos2(c.x + 5.5, c.y + 3.5)], s);
    } else {
        painter.circle_stroke(egui::pos2(c.x - 3.0, c.y), 3.2, s);
        painter.line_segment([egui::pos2(c.x + 0.2, c.y), egui::pos2(c.x + 6.5, c.y)], s);
        painter.line_segment([egui::pos2(c.x + 4.0, c.y), egui::pos2(c.x + 4.0, c.y + 2.8)], s);
        painter.line_segment([egui::pos2(c.x + 6.2, c.y), egui::pos2(c.x + 6.2, c.y + 2.4)], s);
    }
}

/// Render a circular vector icon button without Unicode font dependencies.
pub fn icon_button(ui: &mut egui::Ui, size: f32, bg: Color32, hover_bg: Color32, paint: impl FnOnce(&egui::Painter, egui::Pos2)) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if resp.hovered() { hover_bg } else { bg };
        if fill != Color32::TRANSPARENT { ui.painter().circle_filled(rect.center(), size * 0.5, fill); }
        paint(ui.painter(), rect.center());
    }
    resp
}

/// Render a collapsible section toggle with a vector chevron and text label.
pub fn collapsible_toggle_button(ui: &mut egui::Ui, open: bool, label: &str, color: Color32, font_size: f32, _strong: bool) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(label.to_string(), egui::FontId::proportional(font_size), color);
    let desired = egui::vec2(20.0 + galley.size().x + 4.0, galley.size().y.max(22.0) + 4.0);
    let (rect, resp) = ui.allocate_exact_size(desired, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        paint_chevron(ui.painter(), egui::pos2(rect.left() + 7.0, rect.center().y), 11.0, open, color);
        ui.painter().galley(egui::pos2(rect.left() + 20.0, rect.center().y - galley.size().y * 0.5), galley, color);
    }
    resp
}

/// Render a tonal pill button with a vector left arrow and text label.
pub fn back_tonal_button(ui: &mut egui::Ui, p: &ThemePalette, label: &str) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(label.to_string(), font_medium_for(ui, LABEL_LARGE_SIZE), p.on_primary_container);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(48.0 + galley.size().x, 40.0), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if resp.hovered() { p.surface_container_high } else { p.primary_container };
        ui.painter().rect_filled(rect, CornerRadius::same(RADIUS_PILL), fill);
        paint_back_arrow(ui.painter(), egui::pos2(rect.left() + 21.0, rect.center().y), 12.0, p.on_primary_container);
        ui.painter().galley(egui::pos2(rect.left() + 34.0, rect.center().y - galley.size().y * 0.5), galley, p.on_primary_container);
    }
    resp
}

/// Render a single-row filter chip bar (`All` + up to 5 chips + `+N more` popup, zero scrollbars).
pub fn single_row_chip_bar(ui: &mut egui::Ui, p: &ThemePalette, id: egui::Id, chips: &[String], selected: &mut Option<String>) -> bool {
    let (mut changed, visible, open_id) = (false, chips.len().min(5), id.with("overflow_open"));
    let overflow = &chips[visible..];
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = SPACE_2;
        if filter_chip(ui, p, "All", selected.is_none()).clicked() { *selected = None; changed = true; }
        for chip in &chips[..visible] {
            let active = selected.as_deref() == Some(chip.as_str());
            if filter_chip(ui, p, chip, active).clicked() { *selected = if active { None } else { Some(chip.clone()) }; changed = true; }
        }
        if !overflow.is_empty() {
            let active = selected.as_deref().is_some_and(|s| overflow.iter().any(|c| c == s));
            let btn = filter_chip(ui, p, &format!("+{} more", overflow.len()), active);
            let mut is_open = ui.data(|d| d.get_temp::<bool>(open_id).unwrap_or(false));
            if btn.clicked() { is_open = !is_open; }
            if is_open {
                let inner = m3_menu_popup(ui.ctx(), p, id.with("popup"), egui::pos2(btn.rect.left(), btn.rect.bottom() + SPACE_1), |ui| {
                    for chip in overflow {
                        let sel = selected.as_deref() == Some(chip.as_str());
                        if filter_chip(ui, p, chip, sel).clicked() { *selected = if sel { None } else { Some(chip.clone()) }; changed = true; is_open = false; }
                    }
                });
                if ui.input(|i| i.pointer.any_click()) && !btn.hovered() && !inner.response.hovered() { is_open = false; }
            }
            ui.data_mut(|d| d.insert_temp(open_id, is_open));
        }
    });
    changed
}

/// Render an M3 unified pill segmented control (`System | Light | Dark` or scope switches).
pub fn segmented_control<T: Copy + PartialEq>(ui: &mut egui::Ui, p: &ThemePalette, _id: egui::Id, options: &[(T, &str)], current: &mut T) -> bool {
    let mut changed = false;
    egui::Frame::NONE.fill(p.surface_container).corner_radius(CornerRadius::same(RADIUS_PILL)).inner_margin(Margin::same(3)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for &(val, label) in options {
                let active = *current == val;
                let (bg, fg) = if active { (p.primary_container, p.on_primary_container) } else { (Color32::TRANSPARENT, p.on_surface_variant) };
                let btn = egui::Button::new(egui::RichText::new(label).font(font_medium_for(ui, LABEL_SMALL_SIZE)).color(fg)).fill(bg).stroke(Stroke::NONE).corner_radius(CornerRadius::same(17)).min_size(egui::vec2(0.0, 32.0));
                if ui.add(btn).clicked() && !active { *current = val; changed = true; }
            }
        });
    });
    changed
}

/// Render the single tonal M3 list container (`surface_container_lowest`, `radius: 16 px`).
pub fn m3_list_card<R>(ui: &mut egui::Ui, p: &ThemePalette, add_contents: impl FnOnce(&mut egui::Ui) -> R) -> egui::InnerResponse<R> {
    let stroke = if p.is_dark { Stroke::new(1.0_f32, p.outline_variant) } else { Stroke::NONE };
    egui::Frame::NONE.fill(p.surface_container_lowest).stroke(stroke).corner_radius(CornerRadius::same(RADIUS_MEDIUM)).inner_margin(Margin::ZERO).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        add_contents(ui)
    })
}

/// Render a corner-clipped M3 entry row with `36 px` avatar, `56 px` inset divider, and `<= 1` trailing cue.
#[allow(clippy::too_many_arguments)]
pub fn m3_entry_row(ui: &mut egui::Ui, p: &ThemePalette, title: &str, subtitle: &str, trailing_cue: Option<&str>, has_receiver: bool, selected: bool, is_first: bool, is_last: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width().max(180.0), 62.0), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let (top_r, bot_r) = (if is_first { RADIUS_MEDIUM } else { 0 }, if is_last { RADIUS_MEDIUM } else { 0 });
        let corners = CornerRadius { nw: top_r, ne: top_r, sw: bot_r, se: bot_r };
        if selected { painter.rect_filled(rect, corners, p.primary_container); } else if resp.hovered() { painter.rect_filled(rect, corners, p.surface_container); }
        let avatar_c = egui::pos2(rect.left() + 30.0, rect.center().y);
        painter.circle_filled(avatar_c, 18.0, if selected { p.primary } else { p.surface_container });
        paint_entry_avatar_glyph(painter, avatar_c, has_receiver, if selected { p.on_primary } else { p.on_surface_variant });
        let chevron_c = egui::pos2(rect.right() - 20.0, rect.center().y);
        paint_chevron(painter, chevron_c, 12.0, false, if selected { p.on_primary_container } else { p.on_surface_muted });
        let mut right_edge = chevron_c.x - 14.0;
        if let Some(cue) = trailing_cue {
            let (cue_fg, cue_bg) = if selected { (p.on_primary_container, p.surface_container_lowest) } else { (p.on_surface_variant, p.surface_container) };
            let galley = painter.layout_no_wrap(cue.to_string(), font_medium_for(ui, LABEL_SMALL_SIZE), cue_fg);
            let pill_w = galley.size().x + 16.0;
            let pill = egui::Rect::from_center_size(egui::pos2(right_edge - pill_w * 0.5, rect.center().y), egui::vec2(pill_w, 24.0));
            painter.rect_filled(pill, CornerRadius::same(RADIUS_CHIP), cue_bg);
            painter.galley(egui::pos2(pill.left() + 8.0, pill.center().y - galley.size().y * 0.5), galley, cue_fg);
            right_edge = pill.left() - 10.0;
        }
        let (text_left, max_text_w) = (rect.left() + 58.0, (right_edge - (rect.left() + 58.0)).max(40.0));
        let (title_fg, sub_fg) = if selected { (p.on_primary_container, p.on_primary_container) } else { (p.on_surface, p.on_surface_variant) };
        let tg = painter.layout(title.to_string(), font_medium_for(ui, TITLE_SMALL_SIZE), title_fg, max_text_w);
        let sg = painter.layout(subtitle.to_string(), font_regular(BODY_SMALL_SIZE), sub_fg, max_text_w);
        let top_y = rect.center().y - (tg.size().y + 2.0 + sg.size().y) * 0.5;
        let sub_y = top_y + tg.size().y + 2.0;
        painter.galley(egui::pos2(text_left, top_y), tg, title_fg);
        painter.galley(egui::pos2(text_left, sub_y), sg, sub_fg);
        if !is_last {
            painter.line_segment([egui::pos2(rect.left() + 56.0, rect.bottom() - 0.5), egui::pos2(rect.right() - 16.0, rect.bottom() - 0.5)], Stroke::new(1.0_f32, p.outline_variant));
        }
    }
    resp
}

/// Render an M3 tonal settings group card (zero `1 px` Light border).
pub fn m3_settings_group<R>(ui: &mut egui::Ui, p: &ThemePalette, title: &str, add_contents: impl FnOnce(&mut egui::Ui) -> R) -> egui::InnerResponse<R> {
    ui.vertical(|ui| {
        ui.label(egui::RichText::new(title).font(font_medium_for(ui, TITLE_SMALL_SIZE)).color(p.on_surface_variant));
        ui.add_space(SPACE_2);
        let inner_w = (ui.available_width() - 32.0).max(160.0);
        let stroke = if p.is_dark { Stroke::new(1.0_f32, p.outline_variant) } else { Stroke::NONE };
        egui::Frame::NONE.fill(p.surface_container_lowest).stroke(stroke).corner_radius(CornerRadius::same(RADIUS_MEDIUM)).inner_margin(Margin::symmetric(16, 4)).show(ui, |ui| {
            ui.set_width(inner_w);
            add_contents(ui)
        }).inner
    })
}

/// Render one settings row with left label/subtitle and right-aligned control.
pub fn m3_settings_row<R>(ui: &mut egui::Ui, p: &ThemePalette, label: &str, subtitle: Option<&str>, show_divider: bool, right_control: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.vertical(|ui| {
        ui.add_space(SPACE_3);
        let row_w = ui.available_width().max(200.0);
        let res = ui.allocate_ui_with_layout(egui::vec2(row_w, 36.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.allocate_ui(egui::vec2((row_w * 0.48).max(110.0), 36.0), |ui| {
                ui.vertical(|ui| {
                    ui.label(egui::RichText::new(label).font(font_medium_for(ui, BODY_MEDIUM_SIZE)).color(p.on_surface));
                    if let Some(sub) = subtitle { ui.label(egui::RichText::new(sub).font(font_regular(BODY_SMALL_SIZE)).color(p.on_surface_variant)); }
                });
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), right_control).inner
        }).inner;
        ui.add_space(SPACE_3);
        if show_divider {
            let (div, _) = ui.allocate_exact_size(egui::vec2(row_w, 1.0), egui::Sense::hover());
            ui.painter().line_segment([div.left_center(), div.right_center()], Stroke::new(1.0_f32, p.outline_variant));
        }
        res
    }).inner
}

fn m3_elevated_frame(p: &ThemePalette, radius: u8, margin: Margin) -> egui::Frame {
    let fill = if p.is_dark { p.surface_container_high } else { p.surface_container_lowest };
    let stroke = if p.is_dark { Stroke::new(1.0_f32, p.outline_variant) } else { Stroke::NONE };
    let shadow = if p.is_dark { Shadow::NONE } else { Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(30) } };
    egui::Frame::NONE.fill(fill).stroke(stroke).shadow(shadow).corner_radius(CornerRadius::same(radius)).inner_margin(margin)
}

/// Render an M3 menu surface frame (`radius: 12 px`, `surface_container_high`, soft Light shadow).
pub fn m3_menu_surface<R>(ui: &mut egui::Ui, p: &ThemePalette, add_contents: impl FnOnce(&mut egui::Ui) -> R) -> egui::InnerResponse<R> {
    m3_elevated_frame(p, RADIUS_SMALL, Margin::same(6)).show(ui, |ui| ui.vertical(|ui| { ui.set_width(176.0); add_contents(ui) }).inner)
}

/// Render a floating M3 menu popup anchored at `pos`.
pub fn m3_menu_popup<R>(ctx: &egui::Context, p: &ThemePalette, id: egui::Id, pos: egui::Pos2, add_contents: impl FnOnce(&mut egui::Ui) -> R) -> egui::InnerResponse<R> {
    egui::Area::new(id).order(egui::Order::Foreground).fixed_pos(pos).show(ctx, |ui| m3_menu_surface(ui, p, add_contents).inner)
}

/// Render one M3 menu item with leading vector icon and rounded hover fill.
pub fn m3_menu_item(ui: &mut egui::Ui, p: &ThemePalette, label: &str, destructive: bool, paint_icon: impl FnOnce(&egui::Painter, egui::Pos2, Color32)) -> egui::Response {
    let fg = if destructive { p.error } else { p.on_surface };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font_regular(BODY_MEDIUM_SIZE), fg);
    let w = (galley.size().x + 48.0).max(ui.available_width().min(168.0)).max(132.0);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 36.0), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        if resp.hovered() { ui.painter().rect_filled(rect, CornerRadius::same(RADIUS_CHIP), if destructive { p.error_container } else { p.surface_container }); }
        paint_icon(ui.painter(), egui::pos2(rect.left() + 18.0, rect.center().y), fg);
        ui.painter().galley(egui::pos2(rect.left() + 36.0, rect.center().y - galley.size().y * 0.5), galley, fg);
    }
    resp
}

/// Render an M3 rounded modal card surface (`radius: 24 px`).
pub fn m3_modal_surface<R>(ui: &mut egui::Ui, p: &ThemePalette, width: f32, add_contents: impl FnOnce(&mut egui::Ui) -> R) -> egui::InnerResponse<R> {
    m3_elevated_frame(p, RADIUS_LARGE, Margin::same(SPACE_6 as i8)).show(ui, |ui| ui.vertical(|ui| { ui.set_width(width); add_contents(ui) }).inner)
}

/// Render a full-screen scrim and centered M3 modal sheet at `Order::Foreground`.
pub fn m3_modal_sheet<R>(ctx: &egui::Context, p: &ThemePalette, id: egui::Id, width: f32, dismissible: bool, add_contents: impl FnOnce(&mut egui::Ui) -> R) -> (Option<R>, bool) {
    let (mut dismissed, screen) = (false, ctx.screen_rect());
    egui::Area::new(id.with("scrim")).order(egui::Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
        let (rect, resp) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
        ui.painter().rect_filled(rect, CornerRadius::ZERO, p.scrim);
        if dismissible && resp.clicked() { dismissed = true; }
    });
    if dismissible && ctx.input(|i| i.key_pressed(egui::Key::Escape)) { dismissed = true; }
    let inner = egui::Area::new(id.with("sheet")).order(egui::Order::Foreground).anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ctx, |ui| m3_modal_surface(ui, p, width.min(screen.width() - 48.0), add_contents).inner).inner;
    (Some(inner), dismissed)
}

/// Render an M3 snackbar pill inline; returns `true` if dismiss `X` was clicked.
pub fn m3_snackbar_inline(ui: &mut egui::Ui, p: &ThemePalette, message: &str, tone: StatusTone) -> bool {
    let (bg, fg) = if p.is_dark { (p.surface_container_high, p.on_surface) } else { (Color32::from_rgb(0x1F, 0x1F, 0x1F), Color32::from_rgb(0xF8, 0xFA, 0xFD)) };
    let dot = match tone { StatusTone::Neutral => p.primary, StatusTone::Success => p.success, StatusTone::Warning => p.warning, StatusTone::Error => p.error };
    let mut dismissed = false;
    egui::Frame::NONE.fill(bg).corner_radius(CornerRadius::same(RADIUS_PILL)).inner_margin(Margin::symmetric(14, 8)).show(ui, |ui| {
        ui.horizontal(|ui| {
            let (dot_r, _) = ui.allocate_exact_size(egui::vec2(10.0, 18.0), egui::Sense::hover());
            ui.painter().circle_filled(dot_r.center(), 4.0, dot);
            ui.label(egui::RichText::new(message).font(font_regular(BODY_SMALL_SIZE)).color(fg));
            ui.add_space(SPACE_2);
            if icon_button(ui, 20.0, Color32::TRANSPARENT, Color32::from_white_alpha(24), |pt, c| paint_close_x(pt, c, 11.0, fg)).clicked() { dismissed = true; }
        });
    });
    dismissed
}

/// Render a floating bottom-center M3 snackbar; returns `true` if dismissed.
pub fn m3_snackbar(ctx: &egui::Context, p: &ThemePalette, message: &str, tone: StatusTone) -> bool {
    egui::Area::new(egui::Id::new("pin_vault_m3_snackbar")).order(egui::Order::Foreground).anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -20.0))
        .show(ctx, |ui| m3_snackbar_inline(ui, p, message, tone)).inner
}

/// Render a centered M3 empty state with Option B emblem, headline, 1-line copy, and primary CTA.
pub fn empty_state(ui: &mut egui::Ui, p: &ThemePalette, title: &str, subtitle: &str, cta_label: &str) -> egui::Response {
    let mut cta = None;
    ui.vertical_centered(|ui| {
        crate::icon::draw_brand_emblem(ui, 48.0, p);
        ui.add_space(SPACE_4);
        ui.label(egui::RichText::new(title).font(font_medium_for(ui, HEADLINE_SMALL_SIZE)).color(p.on_surface));
        ui.add_space(SPACE_2);
        ui.label(egui::RichText::new(subtitle).font(font_regular(BODY_MEDIUM_SIZE)).color(p.on_surface_variant));
        ui.add_space(SPACE_4);
        cta = Some(filled_button(ui, p, cta_label, true));
    });
    cta.expect("empty_state renders CTA")
}

/// Render a 3 px M3 indeterminate linear progress bar for background Argon2id work.
pub fn indeterminate_bar(ui: &mut egui::Ui, p: &ThemePalette, active: bool) {
    let width = ui.available_width().max(60.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 3.0), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let radius = CornerRadius::same(2);
    ui.painter().rect_filled(rect, radius, p.surface_container_highest);
    if active {
        let t = (ui.input(|i| i.time) * 0.9).fract() as f32;
        let seg_w = rect.width() * 0.35;
        let start = rect.left() + (rect.width() + seg_w) * t - seg_w;
        let seg = egui::Rect::from_min_max(egui::pos2(start.max(rect.left()), rect.top()), egui::pos2((start + seg_w).min(rect.right()), rect.bottom()));
        if seg.width() > 0.0 {
            ui.painter().rect_filled(seg, radius, p.primary);
        }
        ui.ctx().request_repaint_after(Duration::from_millis(33));
    }
}

/// Render a collapsible monospace output log; returns copied text if `Copy output` is clicked.
pub fn collapsible_output_box(
    ui: &mut egui::Ui,
    p: &ThemePalette,
    title: &str,
    lines: &[OutputLine],
    filter: &mut OutputFilter,
    expanded: &mut bool,
) -> Option<String> {
    let matches_filter = |l: &OutputLine, f: &OutputFilter| match f {
        OutputFilter::All => true,
        OutputFilter::Failed => l.stream == OutputStream::Stderr,
        OutputFilter::Label(target) => &l.label == target,
    };
    let mut copied = None;
    ui.horizontal(|ui| {
        let toggle = format!("{title} \u{00b7} {} lines", lines.len());
        if collapsible_toggle_button(ui, *expanded, &toggle, p.on_surface_variant, LABEL_SMALL_SIZE, false).clicked() {
            *expanded = !*expanded;
        }
        if *expanded && !lines.is_empty() {
            ui.add_space(SPACE_2);
            if filter_chip(ui, p, "All", *filter == OutputFilter::All).clicked() { *filter = OutputFilter::All; }
            if filter_chip(ui, p, "Errors", *filter == OutputFilter::Failed).clicked() { *filter = OutputFilter::Failed; }
            if ui.add(egui::Button::new(egui::RichText::new("Copy output").size(LABEL_SMALL_SIZE).color(p.primary)).frame(false)).clicked() {
                copied = Some(lines.iter().filter(|l| matches_filter(l, filter)).map(|l| format!("[{}] {}", l.label, l.text.as_str())).collect::<Vec<_>>().join("\n"));
            }
        }
    });
    if *expanded {
        ui.add_space(SPACE_1);
        egui::Frame::NONE
            .fill(p.surface_container_lowest)
            .stroke(Stroke::new(1.0_f32, p.outline_variant))
            .corner_radius(CornerRadius::same(RADIUS_SMALL))
            .inner_margin(Margin::symmetric(10, 8))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                    for line in lines.iter().filter(|l| matches_filter(l, filter)) {
                        let color = if line.stream == OutputStream::Stderr { p.error } else { p.on_surface };
                        ui.add(egui::Label::new(egui::RichText::new(format!("[{}] {}", line.label, line.text.as_str())).size(MONO_BODY_SIZE).family(egui::FontFamily::Monospace).color(color)).wrap());
                    }
                });
            });
    }
    copied
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::ThemePreference;
    use crate::theme::apply_theme;

    fn run_frame(ctx: &egui::Context, mut draw: impl FnMut(&mut egui::Ui)) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                draw(ui);
            });
        });
    }

    #[test]
    fn sensitive_singleline_clears_undoer_and_purge_wipes_text_edit_state() {
        let ctx = egui::Context::default();
        let _ = apply_theme(&ctx, ThemePreference::Dark);
        let id = egui::Id::new("test_sensitive_input");
        let mut secret = "super-secret-value".to_string();

        // Frame 1 focuses the sensitive field; Frame 2 simulates typed input.
        run_frame(&ctx, |ui| {
            let resp = show_sensitive_singleline(ui, id, &mut secret, "Secret", true, true, None);
            assert!(resp.rect.width() > 0.0);
        });

        let text_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            events: vec![egui::Event::Text("xyz".to_string())],
            ..Default::default()
        };
        let _ = ctx.run(text_input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let _ = show_sensitive_singleline(
                    ui,
                    id,
                    &mut secret,
                    "Secret",
                    false,
                    true,
                    Some(240.0),
                );
            });
        });

        let undoer_is_empty = ctx.memory_mut(|mem| {
            let mut state = mem
                .data
                .get_temp::<egui::widgets::text_edit::TextEditState>(id)
                .expect("TextEditState should be stored");
            let before = format!("{:?}", state.undoer());
            state.clear_undoer();
            let after = format!("{:?}", state.undoer());
            before == after
        });
        assert!(undoer_is_empty);

        clear_egui_sensitive_memory(&ctx);
        let still_stored = ctx.memory(|mem| {
            mem.data
                .get_temp::<egui::widgets::text_edit::TextEditState>(id)
                .is_some()
        });
        assert!(!still_stored);
    }

    #[test]
    fn design_system_widgets_render_without_panics_in_dark_and_light() {
        let ctx = egui::Context::default();
        for pref in [ThemePreference::Dark, ThemePreference::Light] {
            let palette = apply_theme(&ctx, pref);
            run_frame(&ctx, |ui| {
                let pill = badge_pill(ui, "v4", palette.info_bg, palette.info_fg);
                assert!(pill.rect.width() > 0.0);
                assert!(pill.rect.height() > 0.0);

                let card = section_card(ui, &palette, |ui| {
                    ui.label("Inside section card");
                });
                assert!(card.response.rect.width() > 0.0);

                let err = error_alert(ui, &palette, "Incorrect PIN.");
                assert!(err.rect.height() > 0.0);

                let warn = warning_alert(ui, &palette, "Configure PIN_VAULT_WRAP.");
                assert!(warn.rect.height() > 0.0);

                let info = info_alert(ui, &palette, "Auto-clears in 30 seconds.");
                assert!(info.rect.height() > 0.0);

                field_error_text(ui, &palette, Some("Field error text"));
                field_error_text(ui, &palette, None);
                countdown_bar(ui, &palette, 12, 30, "Secret auto-clear");
                countdown_bar(ui, &palette, 3, 30, "Urgent countdown");
                countdown_bar(ui, &palette, 0, 0, "Zero total");
            });
        }
    }

    #[test]
    fn receiver_builder_caches_executable_probe_across_frames() {
        let ctx = egui::Context::default();
        let palette = apply_theme(&ctx, ThemePreference::Light);
        let mut receiver = "definitely-nonexistent-pin-vault-probe-tool --flag".to_string();
        let mut mode = ReceiverMode::None;
        let mut preset = ReceiverPreset::CustomPath;
        let mut cache = ReceiverProbeCache::new();

        for _ in 0..5 {
            run_frame(&ctx, |ui| {
                receiver_builder_ui(
                    ui,
                    &palette,
                    &mut receiver,
                    &mut mode,
                    &mut preset,
                    &mut cache,
                    Some("Receiver missing"),
                );
            });
        }

        assert_eq!(mode, ReceiverMode::Command);
        assert_eq!(cache.probe_count(), 1);
        assert_eq!(cache.cached_len(), 1);

        receiver = "\"unclosed quote".to_string();
        run_frame(&ctx, |ui| {
            receiver_builder_ui(
                ui,
                &palette,
                &mut receiver,
                &mut mode,
                &mut preset,
                &mut cache,
                None,
            );
        });
        assert_eq!(cache.probe_count(), 1);

        receiver.clear();
        mode = ReceiverMode::None;
        run_frame(&ctx, |ui| {
            receiver_builder_ui(
                ui,
                &palette,
                &mut receiver,
                &mut mode,
                &mut preset,
                &mut cache,
                None,
            );
        });
        assert_eq!(mode, ReceiverMode::None);
    }

    #[test]
    fn long_badge_pill_and_receiver_builder_wrap_inside_narrow_container() {
        let ctx = egui::Context::default();
        let palette = apply_theme(&ctx, ThemePreference::Dark);
        let mut receiver =
            "nonexistent-very-long-receiver-executable-name-exceeding-width --very-long-flag-token-value"
                .to_string();
        let mut mode = ReceiverMode::Command;
        let mut preset = ReceiverPreset::CustomPath;
        let mut cache = ReceiverProbeCache::new();

        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(240.0, 480.0),
            )),
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let avail_w = ui.available_width();
                let mut pill_rect = egui::Rect::NOTHING;
                ui.horizontal_wrapped(|ui| {
                    let pill = badge_pill(
                        ui,
                        "Very long failure reason or tag label that exceeds 240 pixels in width",
                        palette.danger_bg,
                        palette.danger_fg,
                    );
                    pill_rect = pill.rect;
                });
                assert!(
                    pill_rect.width() <= avail_w + 0.5,
                    "pill width {} exceeded container width {}",
                    pill_rect.width(),
                    avail_w
                );

                let inner = ui.scope(|ui| {
                    ui.set_max_width(avail_w);
                    receiver_builder_ui(
                        ui,
                        &palette,
                        &mut receiver,
                        &mut mode,
                        &mut preset,
                        &mut cache,
                        None,
                    );
                });
                assert!(
                    inner.response.rect.width() <= avail_w + 0.5,
                    "receiver_builder width {} exceeded container width {}",
                    inner.response.rect.width(),
                    avail_w
                );
            });
        });
    }
}
