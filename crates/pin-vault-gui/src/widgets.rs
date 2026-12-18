use std::time::Duration;

use eframe::egui::{self, Color32, CornerRadius, Margin, Stroke};
use pin_vault_core::delivery::OutputStream;
use zeroize::Zeroizing;

use crate::state::{
    tokenize_receiver_preview, ReceiverMode, ReceiverPreset, ReceiverProbeCache,
    ReceiverProbeResult,
};
use crate::theme::{
    ThemePalette, BODY_SIZE, CAPTION_SIZE, CARD_PADDING, CORNER_RADIUS, LABEL_LARGE_SIZE,
    LABEL_SMALL_SIZE, MONO_BODY_SIZE, RADIUS_CHIP, RADIUS_PILL, RADIUS_SMALL, SPACE_1, SPACE_2,
    SPACE_SM, SPACE_XS,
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
    border: Color32,
    fg: Color32,
    prefix: &str,
) -> egui::Response {
    egui::Frame::NONE
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            let max_w = ui.available_width();
            if max_w.is_finite() {
                ui.set_max_width(max_w);
                ui.set_min_width(max_w);
            }
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    egui::RichText::new(format!("{prefix}:"))
                        .size(BODY_SIZE)
                        .strong()
                        .color(fg),
                );
                ui.add(
                    egui::Label::new(egui::RichText::new(message).size(BODY_SIZE).color(fg)).wrap(),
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

/// Render a progress bar with a label and remaining seconds counter.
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
    let bar_fill = if remaining_secs <= 5 {
        palette.warning
    } else {
        palette.accent_primary
    };
    let time_color = if remaining_secs <= 5 {
        palette.warning
    } else {
        palette.text_muted
    };

    ui.vertical(|ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new(label)
                    .size(BODY_SIZE)
                    .color(palette.text_secondary),
            );
            ui.label(
                egui::RichText::new(format!("({remaining_secs}s)"))
                    .size(CAPTION_SIZE)
                    .color(time_color),
            );
        });
        ui.add_space(SPACE_XS);
        let bar_w = ui.available_width().max(60.0);
        ui.add(
            egui::ProgressBar::new(fraction)
                .desired_width(bar_w)
                .fill(bar_fill),
        );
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

fn pill_button(ui: &mut egui::Ui, label: &str, bg: Color32, fg: Color32, enabled: bool) -> egui::Response {
    let text = egui::RichText::new(label).size(LABEL_LARGE_SIZE).color(fg);
    let btn = egui::Button::new(text)
        .fill(bg)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(RADIUS_PILL))
        .min_size(egui::vec2(0.0, 40.0));
    ui.add_enabled(enabled, btn)
}

/// Render an M3 filled primary pill button (`height: 40 px`, `Stroke::NONE`).
pub fn filled_button(ui: &mut egui::Ui, p: &ThemePalette, label: &str, enabled: bool) -> egui::Response {
    pill_button(ui, label, p.primary, p.on_primary, enabled)
}

/// Render an M3 tonal secondary pill button (`height: 40 px`, `Stroke::NONE`).
pub fn tonal_button(ui: &mut egui::Ui, p: &ThemePalette, label: &str, enabled: bool) -> egui::Response {
    pill_button(ui, label, p.primary_container, p.on_primary_container, enabled)
}

/// Render an M3 filter chip (`height: 32 px`, `radius: 8 px`).
pub fn filter_chip(ui: &mut egui::Ui, p: &ThemePalette, label: &str, selected: bool) -> egui::Response {
    let (bg, fg) = if selected { (p.primary_container, p.on_primary_container) } else { (p.surface_container, p.on_surface_variant) };
    let text = egui::RichText::new(label).size(LABEL_SMALL_SIZE).color(fg);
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

/// Render an M3 tactile PIN input container with Show/Hide toggle and undoer wipe.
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
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.spacing_mut().interact_size.y = 18.0;
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 60.0).max(80.0);
                input_response = Some(show_sensitive_singleline(ui, id, pin, hint, auto_focus, !*show_pin, Some(w)));
                let lbl = if *show_pin { "Hide" } else { "Show" };
                if ui.add(egui::Button::new(egui::RichText::new(lbl).size(LABEL_SMALL_SIZE).color(p.on_surface_variant)).frame(false).min_size(egui::vec2(0.0, 18.0))).clicked() {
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

/// Render an M3 outlined sensitive input with an inline Show/Hide toggle button.
#[allow(clippy::too_many_arguments)]
pub fn m3_sensitive_toggle_input(ui: &mut egui::Ui, p: &ThemePalette, id: egui::Id, buf: &mut String, revealed: &mut bool, hint: &str, has_error: bool, auto_focus: bool) -> (egui::Response, egui::Response) {
    let focused = ui.memory(|m| m.has_focus(id));
    let (mut inp, mut tog) = (None, None);
    m3_input_frame(p, focused, has_error, Margin::symmetric(12, 10)).show(ui, |ui| {
        ui.spacing_mut().interact_size.y = 18.0;
        ui.horizontal(|ui| {
            let w = (ui.available_width() - 60.0).max(80.0);
            inp = Some(show_sensitive_singleline(ui, id, buf, hint, auto_focus, !*revealed, Some(w)));
            let lbl = if *revealed { "Hide" } else { "Show" };
            let t = ui.add(egui::Button::new(egui::RichText::new(lbl).size(LABEL_SMALL_SIZE).color(p.on_surface_variant)).frame(false).min_size(egui::vec2(0.0, 18.0)));
            if t.clicked() { *revealed = !*revealed; }
            tog = Some(t);
        });
    });
    (inp.expect("renders input"), tog.expect("renders toggle"))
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
    let galley = ui.painter().layout_no_wrap(label.to_string(), egui::FontId::proportional(LABEL_LARGE_SIZE), p.on_primary_container);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(48.0 + galley.size().x, 40.0), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if resp.hovered() { p.surface_container_high } else { p.primary_container };
        ui.painter().rect_filled(rect, CornerRadius::same(RADIUS_PILL), fill);
        paint_back_arrow(ui.painter(), egui::pos2(rect.left() + 21.0, rect.center().y), 12.0, p.on_primary_container);
        ui.painter().galley(egui::pos2(rect.left() + 34.0, rect.center().y - galley.size().y * 0.5), galley, p.on_primary_container);
    }
    resp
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
