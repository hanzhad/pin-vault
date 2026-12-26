//! Zone A1: Option C (Borderless Tonal Master-Detail) UI primitives composed from Zone A0 tokens.

use std::time::Duration;

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, Id, InnerResponse, Layout, Margin, Order, Pos2,
    Rect, Response, RichText, Sense, Stroke, Vec2, WidgetInfo, WidgetType,
};
use pin_vault_core::delivery::OutputStream;

use crate::kit::icons::{paint_icon, Icon};
use crate::kit::tokens::{
    font_body_md, font_body_sm, font_headline_md, font_label_lg, font_label_md, font_label_sm,
    font_mono_md, font_mono_sm, font_title_md, font_title_sm, Palette, CHIP_HEIGHT, CONTROL_HEIGHT,
    ICON_BTN_SIZE, MODAL_MAX_WIDTH, MODAL_MIN_WIDTH, RADIUS_DEFAULT, RADIUS_FULL, RADIUS_LG,
    RADIUS_MD, RADIUS_SM, RADIUS_XL, SPACE_COMPACT, SPACE_LG, SPACE_MD, SPACE_SM, SPACE_XS,
};

pub use crate::output_model::{OutputFilter, OutputLine};

/// Button hierarchy variants matching Option C DESIGN.md control hierarchy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonVariant {
    Primary,
    Secondary,
    Elevated,
    Tonal,
    Ghost,
    Danger,
    DangerTonal,
}

fn button_colors(p: &Palette, variant: ButtonVariant) -> (Color32, Color32, Color32) {
    let subtle_hover = if p.is_dark { p.surface_container_high } else { p.surface_container };
    match variant {
        ButtonVariant::Primary => (p.primary, p.on_primary_container, p.on_primary),
        ButtonVariant::Secondary => (
            p.surface_container_high,
            p.surface_container_highest,
            p.on_surface,
        ),
        ButtonVariant::Elevated => (
            p.elevated_surface_fill(),
            subtle_hover,
            p.on_surface,
        ),
        ButtonVariant::Tonal => (
            p.secondary_container,
            p.surface_container_highest,
            p.on_secondary_container,
        ),
        ButtonVariant::Ghost => (
            Color32::TRANSPARENT,
            subtle_hover,
            p.on_surface_variant,
        ),
        ButtonVariant::Danger => (p.error, p.on_error_container, p.on_error),
        ButtonVariant::DangerTonal => (
            p.error_container,
            p.surface_container_highest,
            p.on_error_container,
        ),
    }
}

/// Render a styled Option C button with optional leading vector icon.
pub fn styled_button(
    ui: &mut egui::Ui,
    p: &Palette,
    variant: ButtonVariant,
    icon: Option<Icon>,
    label: &str,
    enabled: bool,
) -> Response {
    let (bg, bg_hover, fg) = button_colors(p, variant);
    let fg_eff = if enabled { fg } else { p.on_surface_variant };
    let font_id = font_label_lg();
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font_id, fg_eff);

    let icon_w = if icon.is_some() { 16.0 + SPACE_SM } else { 0.0 };
    let pad_x = 14.0;
    let desired = Vec2::new(
        (galley.size().x + icon_w + pad_x * 2.0).max(CONTROL_HEIGHT),
        CONTROL_HEIGHT,
    );

    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(desired, sense);
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, label));

    if ui.is_rect_visible(rect) {
        let fill = if !enabled {
            if variant == ButtonVariant::Ghost {
                Color32::TRANSPARENT
            } else {
                p.surface_container
            }
        } else if response.hovered() || response.is_pointer_button_down_on() {
            bg_hover
        } else {
            bg
        };
        let radius = CornerRadius::same(RADIUS_DEFAULT);
        if enabled && matches!(variant, ButtonVariant::Primary | ButtonVariant::Elevated) {
            let sh = p.control_shadow();
            if sh != egui::Shadow::NONE {
                ui.painter().add(sh.as_shape(rect, radius));
            }
        }
        if fill != Color32::TRANSPARENT {
            ui.painter().rect_filled(rect, radius, fill);
        }
        if response.has_focus() && enabled {
            ui.painter().rect_stroke(
                rect,
                radius,
                Stroke::new(2.0_f32, p.primary),
                egui::StrokeKind::Outside,
            );
        } else if variant == ButtonVariant::Secondary && p.is_dark && enabled {
            ui.painter().rect_stroke(rect, radius, p.subtle_border_stroke(), egui::StrokeKind::Inside);
        }

        let content_w = galley.size().x + icon_w;
        let mut x = rect.center().x - content_w * 0.5;
        if let Some(ic) = icon {
            let icon_rect =
                Rect::from_center_size(Pos2::new(x + 8.0, rect.center().y), Vec2::splat(16.0));
            paint_icon(ui.painter(), icon_rect, ic, fg_eff);
            x += icon_w;
        }
        let text_pos = Pos2::new(x, rect.center().y - galley.size().y * 0.5);
        ui.painter().galley(text_pos, galley, fg_eff);
    }

    response
}

/// Primary CTA button (max 1 per active layer).
pub fn primary_button(ui: &mut egui::Ui, p: &Palette, label: &str, enabled: bool) -> Response {
    styled_button(ui, p, ButtonVariant::Primary, None, label, enabled)
}

/// Primary CTA button with leading vector icon.
pub fn primary_button_with_icon(
    ui: &mut egui::Ui,
    p: &Palette,
    icon: Icon,
    label: &str,
    enabled: bool,
) -> Response {
    styled_button(ui, p, ButtonVariant::Primary, Some(icon), label, enabled)
}

/// Secondary button (`surface-container-high`).
pub fn secondary_button(ui: &mut egui::Ui, p: &Palette, label: &str, enabled: bool) -> Response {
    styled_button(ui, p, ButtonVariant::Secondary, None, label, enabled)
}

/// Secondary button with leading vector icon.
pub fn secondary_button_with_icon(
    ui: &mut egui::Ui,
    p: &Palette,
    icon: Icon,
    label: &str,
    enabled: bool,
) -> Response {
    styled_button(ui, p, ButtonVariant::Secondary, Some(icon), label, enabled)
}

/// Quiet elevated button (`surface-container-lowest` + subtle shadow, used for `+ Add` and `Check`).
pub fn elevated_button(
    ui: &mut egui::Ui,
    p: &Palette,
    icon: Option<Icon>,
    label: &str,
    enabled: bool,
) -> Response {
    styled_button(ui, p, ButtonVariant::Elevated, icon, label, enabled)
}

/// Tonal button (`secondary-container`).
pub fn tonal_button(ui: &mut egui::Ui, p: &Palette, label: &str, enabled: bool) -> Response {
    styled_button(ui, p, ButtonVariant::Tonal, None, label, enabled)
}

/// Tonal button with leading vector icon.
pub fn tonal_button_with_icon(
    ui: &mut egui::Ui,
    p: &Palette,
    icon: Icon,
    label: &str,
    enabled: bool,
) -> Response {
    styled_button(ui, p, ButtonVariant::Tonal, Some(icon), label, enabled)
}

/// Quiet ghost button (transparent fill, hover tint).
pub fn ghost_button(ui: &mut egui::Ui, p: &Palette, label: &str, enabled: bool) -> Response {
    styled_button(ui, p, ButtonVariant::Ghost, None, label, enabled)
}

/// Quiet ghost button with leading vector icon.
pub fn ghost_button_with_icon(
    ui: &mut egui::Ui,
    p: &Palette,
    icon: Icon,
    label: &str,
    enabled: bool,
) -> Response {
    styled_button(ui, p, ButtonVariant::Ghost, Some(icon), label, enabled)
}

/// Solid danger button for destructive confirmation.
pub fn danger_button(ui: &mut egui::Ui, p: &Palette, label: &str, enabled: bool) -> Response {
    styled_button(ui, p, ButtonVariant::Danger, None, label, enabled)
}

/// Tonal danger button for destructive triggers.
pub fn danger_tonal_button(ui: &mut egui::Ui, p: &Palette, label: &str, enabled: bool) -> Response {
    styled_button(ui, p, ButtonVariant::DangerTonal, None, label, enabled)
}

#[cfg(feature = "test-seams")]
#[derive(Clone, Default)]
struct RecordedA11yControls {
    pass: u64,
    items: Vec<(String, Rect)>,
}

#[cfg(feature = "test-seams")]
fn record_a11y_control(ctx: &egui::Context, label: &str, rect: Rect) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| {
        let id = Id::new("pin_vault_kit_a11y_controls");
        let mut entry = d.get_temp::<RecordedA11yControls>(id).unwrap_or_default();
        if entry.pass != pass {
            entry.pass = pass;
            entry.items.clear();
        }
        entry.items.push((label.to_owned(), rect));
        d.insert_temp(id, entry);
    });
}

/// Return accessible icon-button controls `(label, rect)` recorded on the latest frame.
#[cfg(feature = "test-seams")]
pub fn recorded_a11y_controls(ctx: &egui::Context) -> Vec<(String, Rect)> {
    ctx.data(|d| {
        d.get_temp::<RecordedA11yControls>(Id::new("pin_vault_kit_a11y_controls"))
            .map(|e| e.items)
            .unwrap_or_default()
    })
}

/// Accessible square vector icon button (`32x32`, zero text dingbats).
pub fn icon_button(
    ui: &mut egui::Ui,
    p: &Palette,
    icon: Icon,
    accessible_label: &str,
    enabled: bool,
) -> Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(ICON_BTN_SIZE), sense);
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, accessible_label));
    #[cfg(feature = "test-seams")]
    record_a11y_control(ui.ctx(), accessible_label, rect);

    if ui.is_rect_visible(rect) {
        let radius = CornerRadius::same(RADIUS_DEFAULT);
        if enabled && (response.hovered() || response.is_pointer_button_down_on()) {
            let hover = if p.is_dark { p.surface_container_high } else { p.surface_container };
            ui.painter().rect_filled(rect, radius, hover);
        }
        if response.has_focus() && enabled {
            ui.painter().rect_stroke(
                rect,
                radius,
                Stroke::new(2.0_f32, p.primary),
                egui::StrokeKind::Outside,
            );
        }
        let icon_color = if !enabled {
            p.outline
        } else if response.hovered() {
            p.on_surface
        } else {
            p.on_surface_variant
        };
        let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(18.0));
        paint_icon(ui.painter(), icon_rect, icon, icon_color);
    }

    response.on_hover_text(accessible_label)
}

/// Primary elevated tonal card (`focus_card_fill` + Light-mode soft elevation shadow, 0 border).
pub fn tonal_card<R>(
    ui: &mut egui::Ui,
    p: &Palette,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> InnerResponse<R> {
    let margin = Margin::same(SPACE_LG as i8);
    let outer_w = ui.available_width();
    let inner_w = if outer_w.is_finite() {
        Some((outer_w - f32::from(margin.left) - f32::from(margin.right)).max(0.0))
    } else {
        None
    };
    egui::Frame::NONE
        .fill(p.focus_card_fill())
        .shadow(p.card_shadow())
        .corner_radius(CornerRadius::same(RADIUS_LG))
        .inner_margin(margin)
        .show(ui, |ui| {
            if let Some(w) = inner_w {
                ui.set_max_width(w);
                if ui.layout().main_dir() == egui::Direction::TopDown {
                    ui.set_min_width(w);
                }
            }
            add_contents(ui)
        })
}

/// Option C left borderless tonal master-list surface (`surface-container-low`, zero 1px splitter).
pub fn master_list_surface<R>(
    ui: &mut egui::Ui,
    p: &Palette,
    width: f32,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> InnerResponse<R> {
    let pad = 20_i8;
    let inner_w = (width - f32::from(pad) * 2.0).max(160.0);
    egui::Frame::NONE
        .fill(p.master_list_fill())
        .corner_radius(CornerRadius::ZERO)
        .inner_margin(Margin::same(pad))
        .show(ui, |ui| {
            ui.vertical(|ui| {
                ui.set_min_width(inner_w);
                ui.set_max_width(inner_w);
                ui.set_min_height(ui.available_height());
                add_contents(ui)
            })
            .inner
        })
}

/// Option C compact entry row inside `master_list_surface`.
pub fn master_list_row(
    ui: &mut egui::Ui,
    p: &Palette,
    icon: Icon,
    title: &str,
    subtitle: &str,
    selected: bool,
) -> Response {
    let width = ui.available_width().max(160.0);
    let text_max_w = (width - SPACE_COMPACT * 3.0 - 32.0).max(40.0);
    let title_galley = ui
        .painter()
        .layout(title.to_owned(), font_title_md(), p.on_surface, text_max_w);
    let sub_galley = ui.painter().layout(
        subtitle.to_owned(),
        font_body_sm(),
        p.on_surface_variant,
        text_max_w,
    );
    let title_h = title_galley.size().y;
    let total_h = title_h + 2.0 + sub_galley.size().y;
    let height = (total_h + 18.0).max(58.0);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    response.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, selected, title));

    if ui.is_rect_visible(rect) {
        let radius = CornerRadius::same(RADIUS_MD);
        if selected {
            let sh = p.selected_row_shadow();
            if sh != egui::Shadow::NONE {
                ui.painter().add(sh.as_shape(rect, radius));
            }
            ui.painter()
                .rect_filled(rect, radius, p.elevated_surface_fill());
        } else if response.hovered() {
            ui.painter().rect_filled(rect, radius, p.surface_container);
        }

        if response.has_focus() {
            ui.painter().rect_stroke(
                rect,
                radius,
                Stroke::new(2.0_f32, p.primary),
                egui::StrokeKind::Outside,
            );
        }

        let badge_rect = Rect::from_min_size(
            Pos2::new(rect.left() + SPACE_COMPACT, rect.center().y - 16.0),
            Vec2::splat(32.0),
        );
        let (badge_bg, badge_fg) = if selected {
            (p.primary_container, p.on_primary_container)
        } else {
            (p.surface_container, p.on_surface_variant)
        };
        ui.painter()
            .rect_filled(badge_rect, CornerRadius::same(RADIUS_DEFAULT), badge_bg);
        let icon_rect = Rect::from_center_size(badge_rect.center(), Vec2::splat(18.0));
        paint_icon(ui.painter(), icon_rect, icon, badge_fg);

        let text_left = badge_rect.right() + SPACE_COMPACT;
        let top_y = rect.center().y - total_h * 0.5;
        ui.painter()
            .galley(Pos2::new(text_left, top_y), title_galley, p.on_surface);
        ui.painter().galley(
            Pos2::new(text_left, top_y + title_h + 2.0),
            sub_galley,
            p.on_surface_variant,
        );
    }

    response
}

/// Option C elevated detail focus card (`max_width`, `RADIUS_XL`, generous `32px` padding).
pub fn detail_focus_card<R>(
    ui: &mut egui::Ui,
    p: &Palette,
    max_width: f32,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> InnerResponse<R> {
    let margin = Margin::same(SPACE_LG as i8);
    let avail_w = ui.available_width();
    let card_w = if avail_w.is_finite() {
        avail_w.min(max_width).max(260.0)
    } else {
        max_width
    };
    let inner_w = (card_w - f32::from(margin.left) - f32::from(margin.right)).max(160.0);

    egui::Frame::NONE
        .fill(p.focus_card_fill())
        .shadow(p.card_shadow())
        .corner_radius(CornerRadius::same(RADIUS_XL))
        .inner_margin(margin)
        .show(ui, |ui| {
            ui.vertical(|ui| {
                ui.set_min_width(inner_w);
                ui.set_max_width(inner_w);
                add_contents(ui)
            })
            .inner
        })
}

/// Option C tonal copyable metadata field (`Service`, `Login`) with inline copy icon button.
/// Returns `true` when the user clicks the copy button.
pub fn inline_copy_field(
    ui: &mut egui::Ui,
    p: &Palette,
    label: &str,
    value: &str,
    copy_accessible_label: &str,
) -> bool {
    let mut copied = false;
    surface_panel(
        ui,
        p.field_fill(),
        RADIUS_MD,
        Margin::symmetric(14, SPACE_COMPACT as i8),
        |ui| {
            ui.horizontal(|ui| {
                let text_w = (ui.available_width() - ICON_BTN_SIZE - SPACE_SM).max(60.0);
                ui.vertical(|ui| {
                    ui.set_min_width(text_w);
                    ui.set_max_width(text_w);
                    ui.label(
                        RichText::new(label)
                            .font(font_label_md())
                            .color(p.on_surface_variant),
                    );
                    ui.add_space(2.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(value).font(font_body_md()).color(p.on_surface),
                        )
                        .wrap()
                        .selectable(true),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icon_button(ui, p, Icon::Copy, copy_accessible_label, !value.is_empty())
                        .clicked()
                    {
                        copied = true;
                    }
                });
            });
        },
    );
    copied
}

/// Action outcome returned by `secret_value_box`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SecretValueAction {
    pub toggle_reveal: bool,
    pub copy: bool,
}

/// Option C tonal secret value box with inline reveal toggle (`Eye`/`EyeOff`) and `Copy` button.
#[allow(clippy::too_many_arguments)]
pub fn secret_value_box(
    ui: &mut egui::Ui,
    p: &Palette,
    label: &str,
    value: &str,
    revealed: bool,
    can_reveal: bool,
    can_copy: bool,
) -> SecretValueAction {
    let mut action = SecretValueAction::default();
    let display_text = if revealed {
        value
    } else {
        "••••••••••••••••••••••••"
    };

    surface_panel(
        ui,
        p.field_fill(),
        RADIUS_MD,
        Margin::symmetric(SPACE_MD as i8, 14),
        |ui| {
            ui.horizontal(|ui| {
                let buttons_w = ICON_BTN_SIZE * 2.0 + SPACE_SM + SPACE_COMPACT;
                let text_w = (ui.available_width() - buttons_w).max(80.0);
                ui.vertical(|ui| {
                    ui.set_max_width(text_w);
                    ui.label(
                        RichText::new(label)
                            .font(font_label_md())
                            .color(p.on_surface_variant),
                    );
                    ui.add_space(2.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(display_text)
                                .font(font_mono_md())
                                .color(p.on_surface),
                        )
                        .wrap()
                        .selectable(revealed),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icon_button(ui, p, Icon::Copy, "Copy value", can_copy).clicked() {
                        action.copy = true;
                    }
                    let (eye_icon, eye_lbl) = if revealed {
                        (Icon::EyeOff, "Hide value")
                    } else {
                        (Icon::Eye, "Reveal value")
                    };
                    if icon_button(ui, p, eye_icon, eye_lbl, can_reveal).clicked() {
                        action.toggle_reveal = true;
                    }
                });
            });
        },
    );

    action
}

/// Compact pill countdown badge (`Auto-clear in {secs}s`) with leading `Timer` vector icon.
pub fn auto_clear_pill(ui: &mut egui::Ui, p: &Palette, remaining_secs: u64) -> Response {
    let urgent = remaining_secs <= 5;
    let (bg, fg) = if urgent {
        (p.warning_container, p.on_warning_container)
    } else {
        (p.primary_container, p.on_primary_container)
    };
    let text = format!("Auto-clear in {remaining_secs}s");
    let galley = ui
        .painter()
        .layout_no_wrap(text, font_label_sm(), fg);
    let desired = Vec2::new(galley.size().x + 34.0, 24.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(RADIUS_FULL), bg);
        let icon_rect = Rect::from_center_size(
            Pos2::new(rect.left() + 14.0, rect.center().y),
            Vec2::splat(14.0),
        );
        paint_icon(ui.painter(), icon_rect, Icon::Timer, fg);
        let text_pos = Pos2::new(rect.left() + 24.0, rect.center().y - galley.size().y * 0.5);
        ui.painter().galley(text_pos, galley, fg);
    }
    response
}

/// Option C tonal encrypted note block (`Note` icon + label + wrapped note text).
pub fn note_block(ui: &mut egui::Ui, p: &Palette, title: &str, body: &str) -> Response {
    surface_panel(
        ui,
        p.field_fill(),
        RADIUS_MD,
        Margin::same(SPACE_MD as i8),
        |ui| {
            ui.horizontal(|ui| {
                let (ic_rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                paint_icon(ui.painter(), ic_rect, Icon::Note, p.on_surface_variant);
                ui.label(
                    RichText::new(title)
                        .font(font_label_md())
                        .color(p.on_surface_variant),
                );
            });
            ui.add_space(6.0);
            ui.add(
                egui::Label::new(RichText::new(body).font(font_body_md()).color(p.on_surface))
                    .wrap()
                    .selectable(true),
            );
        },
    )
    .response
}

/// Compact `RADIUS_FULL` tag pill (`secondary-container` / `on-secondary-container`).
pub fn tag_pill(ui: &mut egui::Ui, p: &Palette, text: &str) -> Response {
    status_badge(ui, p, text, BadgeTone::Tonal)
}

/// Borderless tonal segmented switcher (`Secret | Login` or `System | Light | Dark`).
/// Returns `Some(index)` when the user selects a different segment.
pub fn segmented_control(
    ui: &mut egui::Ui,
    p: &Palette,
    labels: &[&str],
    selected_idx: usize,
) -> Option<usize> {
    if labels.is_empty() {
        return None;
    }
    let mut next_selected = None;
    let avail_w = ui.available_width().max(120.0);
    let inner_pad = SPACE_XS;
    let gap = SPACE_XS;
    let seg_count = labels.len() as f32;
    let seg_w = ((avail_w - inner_pad * 2.0 - gap * (seg_count - 1.0)) / seg_count).max(48.0);

    let frame_resp = egui::Frame::NONE
        .fill(p.segmented_track_fill())
        .corner_radius(CornerRadius::same(RADIUS_MD))
        .inner_margin(Margin::same(inner_pad as i8))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (idx, label) in labels.iter().enumerate() {
                    let selected = idx == selected_idx;
                    let (rect, resp) =
                        ui.allocate_exact_size(Vec2::new(seg_w, 30.0), Sense::click());
                    resp.widget_info(|| {
                        WidgetInfo::selected(WidgetType::Button, true, selected, *label)
                    });
                    if ui.is_rect_visible(rect) {
                        let radius = CornerRadius::same(RADIUS_DEFAULT);
                        if selected {
                            let sh = p.control_shadow();
                            if sh != egui::Shadow::NONE {
                                ui.painter().add(sh.as_shape(rect, radius));
                            }
                            ui.painter()
                                .rect_filled(rect, radius, p.segmented_thumb_fill());
                        } else if resp.hovered() {
                            let hover = if p.is_dark { p.surface_container_high } else { p.surface_container_low };
                            ui.painter().rect_filled(rect, radius, hover);
                        }
                        if resp.has_focus() {
                            ui.painter().rect_stroke(
                                rect,
                                radius,
                                Stroke::new(2.0_f32, p.primary),
                                egui::StrokeKind::Outside,
                            );
                        }
                        let fg = if selected || resp.hovered() {
                            p.on_surface
                        } else {
                            p.on_surface_variant
                        };
                        let galley = ui.painter().layout_no_wrap(
                            (*label).to_owned(),
                            font_label_md(),
                            fg,
                        );
                        let pos = Pos2::new(
                            rect.center().x - galley.size().x * 0.5,
                            rect.center().y - galley.size().y * 0.5,
                        );
                        ui.painter().galley(pos, galley, fg);
                    }
                    if resp.clicked() && !selected {
                        next_selected = Some(idx);
                    }
                }
            });
        });
    ui.painter().rect_stroke(frame_resp.response.rect, CornerRadius::same(RADIUS_MD), p.subtle_border_stroke(), egui::StrokeKind::Inside);

    next_selected
}

/// Borderless tonal surface container with explicit fill, corner radius, and padding.
pub fn surface_panel<R>(
    ui: &mut egui::Ui,
    fill: Color32,
    radius: u8,
    margin: Margin,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> InnerResponse<R> {
    let outer_w = ui.available_width();
    let inner_w = if outer_w.is_finite() {
        Some((outer_w - f32::from(margin.left) - f32::from(margin.right)).max(0.0))
    } else {
        None
    };
    egui::Frame::NONE
        .fill(fill)
        .corner_radius(CornerRadius::same(radius))
        .inner_margin(margin)
        .show(ui, |ui| {
            if let Some(w) = inner_w {
                ui.set_max_width(w);
                if ui.layout().main_dir() == egui::Direction::TopDown {
                    ui.set_min_width(w);
                }
            }
            add_contents(ui)
        })
}

/// Nested item card (`nested_card_fill` + `subtle_border_stroke`, `RADIUS_DEFAULT`).
pub fn nested_item_card<R>(ui: &mut egui::Ui, p: &Palette, add_contents: impl FnOnce(&mut egui::Ui) -> R) -> InnerResponse<R> {
    let resp = surface_panel(ui, p.nested_card_fill(), RADIUS_DEFAULT, Margin::same(SPACE_COMPACT as i8), add_contents);
    ui.painter().rect_stroke(resp.response.rect, CornerRadius::same(RADIUS_DEFAULT), p.subtle_border_stroke(), egui::StrokeKind::Inside);
    resp
}

/// Borderless tonal top header bar (`surface-container-low`, zero 1px bottom divider).
pub fn header_bar<R>(
    ui: &mut egui::Ui,
    p: &Palette,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> InnerResponse<R> {
    surface_panel(
        ui,
        p.surface_container_low,
        0,
        Margin::symmetric(SPACE_LG as i8, SPACE_COMPACT as i8),
        add_contents,
    )
}

/// Tonal progressive disclosure card (`Icon · Label · Summary >`) replacing naked links.
#[allow(clippy::too_many_arguments)]
pub fn disclosure_card<R>(
    ui: &mut egui::Ui,
    p: &Palette,
    id: Id,
    icon: Icon,
    label: &str,
    summary: &str,
    expanded: &mut bool,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    let mut inner = None;
    let panel = surface_panel(
        ui,
        p.disclosure_card_fill(),
        RADIUS_MD,
        Margin::symmetric(SPACE_MD as i8, SPACE_SM as i8),
        |ui| {
            let avail_w = ui.available_width().max(120.0);
            let (rect, response) =
                ui.allocate_exact_size(Vec2::new(avail_w, CONTROL_HEIGHT), Sense::click());
            response.widget_info(|| {
                WidgetInfo::labeled(
                    WidgetType::Button,
                    true,
                    format!("{label}: {summary}"),
                )
            });

            if ui.is_rect_visible(rect) {
                if response.hovered() {
                    let hover = if p.is_dark { p.surface_container_high } else { p.surface_container };
                    ui.painter().rect_filled(rect, CornerRadius::same(RADIUS_DEFAULT), hover);
                }
                let icon_rect = Rect::from_center_size(
                    Pos2::new(rect.left() + 14.0, rect.center().y),
                    Vec2::splat(16.0),
                );
                paint_icon(ui.painter(), icon_rect, icon, p.on_surface_variant);

                let lbl_galley = ui.painter().layout_no_wrap(
                    label.to_owned(),
                    font_title_sm(),
                    p.on_surface,
                );
                let lbl_pos = Pos2::new(
                    rect.left() + 32.0,
                    rect.center().y - lbl_galley.size().y * 0.5,
                );
                ui.painter().galley(lbl_pos, lbl_galley, p.on_surface);

                let chevron = if *expanded {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronRight
                };
                let chev_rect = Rect::from_center_size(
                    Pos2::new(rect.right() - 14.0, rect.center().y),
                    Vec2::splat(18.0),
                );
                paint_icon(ui.painter(), chev_rect, chevron, p.on_surface_variant);

                if !summary.is_empty() {
                    let sum_galley = ui.painter().layout_no_wrap(
                        summary.to_owned(),
                        font_body_sm(),
                        p.on_surface_variant,
                    );
                    let sum_x =
                        (rect.right() - 34.0 - sum_galley.size().x).max(rect.left() + 120.0);
                    let sum_pos = Pos2::new(sum_x, rect.center().y - sum_galley.size().y * 0.5);
                    ui.painter()
                        .galley(sum_pos, sum_galley, p.on_surface_variant);
                }
            }

            if response.clicked() {
                *expanded = !*expanded;
            }

            if *expanded {
                ui.add_space(SPACE_SM);
                ui.push_id(id, |ui| {
                    inner = Some(add_contents(ui));
                });
            }
        },
    );
    ui.painter().rect_stroke(panel.response.rect, CornerRadius::same(RADIUS_MD), p.subtle_border_stroke(), egui::StrokeKind::Inside);
    inner
}

/// Outcome returned by `floating_sheet` and `modal_sheet`.
pub struct ModalSheetOutcome<R> {
    pub inner: R,
    pub closed: bool,
    pub rect: Rect,
}

/// Option C centered floating modal sheet (`bg-scrim/20`, `RADIUS_XL`, `title`, `subtitle`, `Close`).
#[allow(clippy::too_many_arguments)]
pub fn floating_sheet<R>(
    ctx: &egui::Context,
    p: &Palette,
    id: Id,
    title: &str,
    subtitle: &str,
    max_width: f32,
    can_close: bool,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> ModalSheetOutcome<R> {
    let screen = ctx.screen_rect();
    let mut closed = false;

    egui::Area::new(id.with("scrim"))
        .order(Order::Middle)
        .fixed_pos(screen.min)
        .fade_in(false)
        .interactable(true)
        .show(ctx, |ui| {
            let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter()
                .rect_filled(rect, CornerRadius::ZERO, p.scrim_backdrop());
            if can_close && resp.clicked() {
                closed = true;
            }
        });

    let clamped_w = max_width
        .clamp(MODAL_MIN_WIDTH, MODAL_MAX_WIDTH)
        .min((screen.width() - 32.0).max(280.0));
    let max_sheet_h = (screen.height() - 32.0).max(200.0);
    let body_h_id = id.with("content_h");
    let header_h_id = id.with("header_h");
    let prev_content_h = ctx.data(|d| d.get_temp::<f32>(body_h_id));
    let est_sheet_h = prev_content_h
        .map(|content_h| {
            let prev_header_h = ctx.data(|d| d.get_temp::<f32>(header_h_id).unwrap_or(0.0));
            (content_h + prev_header_h + SPACE_LG * 2.0).min(max_sheet_h)
        })
        .unwrap_or(max_sheet_h);
    let sheet_pos = Pos2::new(
        (screen.center().x - clamped_w * 0.5).max(screen.min.x + 16.0),
        (screen.center().y - est_sheet_h * 0.5).max(screen.min.y + 16.0),
    );

    let area_resp = egui::Area::new(id.with("sheet"))
        .order(Order::Foreground)
        .fixed_pos(sheet_pos)
        .fade_in(false)
        .interactable(true)
        .show(ctx, |ui| {
            egui::Frame::NONE
                .fill(p.focus_card_fill())
                .shadow(p.modal_shadow())
                .corner_radius(CornerRadius::same(RADIUS_XL))
                .inner_margin(Margin::same(SPACE_LG as i8))
                .show(ui, |ui| {
                    ui.set_width(clamped_w - SPACE_LG * 2.0);
                    ui.set_max_width(clamped_w - SPACE_LG * 2.0);
                    let sheet_top = ui.cursor().top();

                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.set_max_width((clamped_w - SPACE_LG * 2.0 - 44.0).max(120.0));
                            ui.label(
                                RichText::new(title)
                                    .font(font_headline_md())
                                    .color(p.on_surface),
                            );
                            if !subtitle.is_empty() {
                                ui.add_space(2.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(subtitle)
                                            .font(font_body_sm())
                                            .color(p.on_surface_variant),
                                    )
                                    .wrap(),
                                );
                            }
                        });
                        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                            if icon_button(ui, p, Icon::Close, "Close dialog", can_close).clicked()
                            {
                                closed = true;
                            }
                        });
                    });

                    ui.add_space(SPACE_MD);

                    let header_h = (ui.cursor().top() - sheet_top).max(0.0);
                    let max_body_h =
                        (screen.max.y - 16.0 - sheet_pos.y - header_h - SPACE_LG * 2.0)
                            .min(max_sheet_h - header_h - SPACE_LG * 2.0)
                            .max(96.0);

                    let scroll_out = egui::ScrollArea::vertical()
                        .id_salt(id.with("scroll"))
                        .min_scrolled_height(max_body_h)
                        .max_height(max_body_h)
                        .auto_shrink([false, true])
                        .show(ui, |ui| add_contents(ui));
                    if prev_content_h
                        .map_or(true, |prev| (scroll_out.content_size.y - prev).abs() > 1.0)
                    {
                        ui.ctx().request_repaint();
                    }
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(body_h_id, scroll_out.content_size.y);
                        d.insert_temp(header_h_id, header_h);
                    });
                    scroll_out.inner
                })
                .inner
        });

    if (area_resp.response.rect.height() - est_sheet_h).abs() > 1.0 {
        ctx.request_repaint();
    }

    ModalSheetOutcome {
        inner: area_resp.inner,
        closed,
        rect: area_resp.response.rect,
    }
}

/// Centered floating `ModalSheet` alias preserving existing caller signatures.
#[allow(clippy::too_many_arguments)]
pub fn modal_sheet<R>(
    ctx: &egui::Context,
    p: &Palette,
    id: Id,
    title: &str,
    subtitle: &str,
    max_width: f32,
    can_close: bool,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> ModalSheetOutcome<R> {
    floating_sheet(ctx, p, id, title, subtitle, max_width, can_close, add_contents)
}

/// Semantic tone for inline `alert_banner`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertTone {
    Info,
    Success,
    Warning,
    Error,
}

/// Borderless tonal alert banner with semantic vector icon and wrapped copy.
pub fn alert_banner(ui: &mut egui::Ui, p: &Palette, tone: AlertTone, message: &str) -> Response {
    let (bg, fg, icon) = match tone {
        AlertTone::Info => (p.secondary_container, p.on_secondary_container, Icon::Info),
        AlertTone::Success => (p.success_container, p.on_success_container, Icon::CheckCircle),
        AlertTone::Warning => (p.warning_container, p.on_warning_container, Icon::Warning),
        AlertTone::Error => (p.error_container, p.on_error_container, Icon::Error),
    };

    surface_panel(
        ui,
        bg,
        RADIUS_MD,
        Margin::symmetric(SPACE_MD as i8, SPACE_COMPACT as i8),
        |ui| {
            ui.horizontal(|ui| {
                let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                paint_icon(ui.painter(), icon_rect, icon, fg);
                ui.add_space(SPACE_XS);
                ui.add(
                    egui::Label::new(RichText::new(message).font(font_body_sm()).color(fg)).wrap(),
                );
            });
        },
    )
    .response
}

/// Semantic tone for transient bottom `snackbar`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnackbarTone {
    Neutral,
    Success,
    Error,
}

/// Transient floating bottom `Snackbar` (`inverse-surface` + soft elevation shadow).
/// Returns `true` when the user clicks the dismiss icon button.
pub fn snackbar(
    ctx: &egui::Context,
    p: &Palette,
    id: Id,
    tone: SnackbarTone,
    message: &str,
    dismissible: bool,
) -> bool {
    let mut dismissed = false;
    let icon = match tone {
        SnackbarTone::Neutral => Icon::Info,
        SnackbarTone::Success => Icon::CheckCircle,
        SnackbarTone::Error => Icon::Error,
    };
    let icon_color = match tone {
        SnackbarTone::Neutral => p.inverse_on_surface,
        SnackbarTone::Success => p.inverse_primary,
        SnackbarTone::Error => if p.is_dark { p.error_container } else { p.error },
    };
    let max_w = (ctx.screen_rect().width() - 48.0).clamp(240.0, 520.0);

    egui::Area::new(id)
        .order(Order::Foreground)
        .anchor(Align2::CENTER_BOTTOM, Vec2::new(0.0, -SPACE_LG))
        .fade_in(false)
        .show(ctx, |ui| {
            egui::Frame::NONE
                .fill(p.inverse_surface)
                .shadow(p.snackbar_shadow())
                .corner_radius(CornerRadius::same(RADIUS_MD))
                .inner_margin(Margin::symmetric(SPACE_MD as i8, SPACE_COMPACT as i8))
                .show(ui, |ui| {
                    ui.set_max_width(max_w);
                    ui.horizontal(|ui| {
                        let (icon_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                        paint_icon(ui.painter(), icon_rect, icon, icon_color);
                        ui.add_space(SPACE_XS);
                        ui.add(
                            egui::Label::new(
                                RichText::new(message)
                                    .font(font_body_sm())
                                    .color(p.inverse_on_surface),
                            )
                            .wrap(),
                        );
                        if dismissible {
                            ui.add_space(SPACE_SM);
                            let (btn_rect, resp) =
                                ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
                            resp.widget_info(|| {
                                WidgetInfo::labeled(
                                    WidgetType::Button,
                                    true,
                                    "Dismiss notification",
                                )
                            });
                            if ui.is_rect_visible(btn_rect) {
                                let inner_ic =
                                    Rect::from_center_size(btn_rect.center(), Vec2::splat(14.0));
                                paint_icon(
                                    ui.painter(),
                                    inner_ic,
                                    Icon::Close,
                                    p.inverse_on_surface,
                                );
                            }
                            if resp.on_hover_text("Dismiss notification").clicked() {
                                dismissed = true;
                            }
                        }
                    });
                });
        });

    dismissed
}

/// Semantic tone for compact `status_badge`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadgeTone {
    Neutral,
    Tonal,
    Primary,
    Success,
    Warning,
    Error,
}

/// Compact non-clipping pill status or metadata badge (`RADIUS_FULL`, `Stroke::NONE`).
pub fn status_badge(ui: &mut egui::Ui, p: &Palette, text: &str, tone: BadgeTone) -> Response {
    let (bg, fg) = match tone {
        BadgeTone::Neutral => (p.surface_container, p.on_surface_variant),
        BadgeTone::Tonal => (p.secondary_container, p.on_secondary_container),
        BadgeTone::Primary => (p.primary_container, p.on_primary_container),
        BadgeTone::Success => (p.success_container, p.on_success_container),
        BadgeTone::Warning => (p.warning_container, p.on_warning_container),
        BadgeTone::Error => (p.error_container, p.on_error_container),
    };
    let max_text_w = if ui.available_width().is_finite() {
        (ui.available_width() - 20.0).max(24.0)
    } else {
        f32::INFINITY
    };
    let galley = ui
        .painter()
        .layout(text.to_owned(), font_label_sm(), fg, max_text_w);
    let desired = galley.size() + Vec2::new(20.0, 6.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(RADIUS_FULL), bg);
        let pos = Pos2::new(rect.left() + 10.0, rect.center().y - galley.size().y * 0.5);
        ui.painter().galley(pos, galley, fg);
    }
    response
}

/// Inline validation error caption rendered beneath a form field.
pub fn field_error(ui: &mut egui::Ui, p: &Palette, err: Option<&str>) {
    if let Some(msg) = err {
        ui.add(egui::Label::new(RichText::new(msg).font(font_body_sm()).color(p.error)).wrap());
    }
}

/// Option C pill filter chip (`CHIP_HEIGHT`, `RADIUS_FULL`, `primary`/`on-primary` when selected).
pub fn filter_chip(ui: &mut egui::Ui, p: &Palette, label: &str, selected: bool) -> Response {
    let (bg, fg) = if selected {
        (p.primary, p.on_primary)
    } else {
        (p.surface_container_low, p.on_surface_variant)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font_label_md(), fg);
    let desired = Vec2::new((galley.size().x + 24.0).max(40.0), CHIP_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());
    response.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, selected, label));

    if ui.is_rect_visible(rect) {
        let fill = if response.hovered() && !selected {
            if p.is_dark { p.surface_container_high } else { p.surface_container }
        } else {
            bg
        };
        let radius = CornerRadius::same(RADIUS_FULL);
        ui.painter().rect_filled(rect, radius, fill);
        if response.has_focus() {
            ui.painter().rect_stroke(
                rect,
                radius,
                Stroke::new(2.0_f32, p.primary),
                egui::StrokeKind::Outside,
            );
        } else if !selected {
            ui.painter().rect_stroke(rect, radius, p.subtle_border_stroke(), egui::StrokeKind::Inside);
        }
        let pos = Pos2::new(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        );
        ui.painter().galley(pos, galley, fg);
    }
    response
}

/// Option C horizontal pill filter chip strip (`All`, `Apps`, `Logins`).
/// Returns `Some(index)` when a chip is clicked.
pub fn filter_chip_strip(
    ui: &mut egui::Ui,
    p: &Palette,
    labels: &[&str],
    selected_idx: usize,
) -> Option<usize> {
    let mut clicked = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for (idx, label) in labels.iter().enumerate() {
            if filter_chip(ui, p, label, idx == selected_idx).clicked() {
                clicked = Some(idx);
            }
        }
    });
    clicked
}

/// Result returned by `search_pill`.
pub struct SearchPillResponse {
    pub response: Response,
    pub changed: bool,
    pub cleared: bool,
}

/// Option C elevated sidebar search input with leading `Search` icon and inline `Close` clear control.
pub fn search_pill(
    ui: &mut egui::Ui,
    p: &Palette,
    id: Id,
    query: &mut String,
    hint: &str,
) -> SearchPillResponse {
    let focused = ui.memory(|m| m.has_focus(id));
    let stroke = if focused {
        Stroke::new(2.0_f32, p.primary)
    } else {
        Stroke::NONE
    };
    let outer_w = ui.available_width();
    let inner_w = if outer_w.is_finite() {
        (outer_w - SPACE_COMPACT * 2.0).max(120.0)
    } else {
        260.0
    };
    let mut input_resp = None;
    let mut cleared = false;

    egui::Frame::NONE
        .fill(p.search_fill())
        .shadow(p.control_shadow())
        .stroke(stroke)
        .corner_radius(CornerRadius::same(RADIUS_MD))
        .inner_margin(Margin::symmetric(SPACE_COMPACT as i8, SPACE_SM as i8))
        .show(ui, |ui| {
            ui.set_max_width(inner_w);
            ui.horizontal(|ui| {
                let (ic_rect, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                paint_icon(ui.painter(), ic_rect, Icon::Search, p.on_surface_variant);

                let clear_reserve = if query.is_empty() {
                    26.0
                } else {
                    26.0 + ICON_BTN_SIZE + SPACE_SM
                };
                let input_w = (inner_w - clear_reserve).max(60.0);
                let resp = ui.add(
                    egui::TextEdit::singleline(query)
                        .id(id)
                        .frame(false)
                        .font(font_body_sm())
                        .hint_text(hint)
                        .desired_width(input_w),
                );
                resp.widget_info(|| WidgetInfo::labeled(WidgetType::TextEdit, true, hint));
                input_resp = Some(resp);

                if !query.is_empty()
                    && icon_button(ui, p, Icon::Close, "Clear search", true).clicked()
                {
                    query.clear();
                    cleared = true;
                }
            });
        });

    let response = input_resp.expect("search_pill renders text input");
    let changed = response.changed() || cleared;
    SearchPillResponse {
        response,
        changed,
        cleared,
    }
}

fn paint_input_border(ui: &egui::Ui, p: &Palette, rect: Rect, has_error: bool, focused: bool, hovered: bool) {
    let stroke = if has_error { Stroke::new(2.0_f32, p.error) } else if focused { Stroke::new(2.0_f32, p.primary) } else if hovered { p.input_hover_stroke() } else { p.subtle_border_stroke() };
    ui.painter().rect_stroke(rect, CornerRadius::same(RADIUS_DEFAULT), stroke, egui::StrokeKind::Inside);
}

/// Filled single-line text field (`input_fill`, subtle idle border, hover border, 2px focus/error ring).
pub fn text_field(
    ui: &mut egui::Ui,
    p: &Palette,
    id: Id,
    buf: &mut String,
    hint: &str,
    monospace: bool,
    has_error: bool,
) -> Response {
    let focused = ui.memory(|m| m.has_focus(id));
    let outer_w = ui.available_width();
    let inner_w = if outer_w.is_finite() { (outer_w - 28.0).max(80.0) } else { 240.0 };
    let mut input_resp = None;

    let frame_resp = egui::Frame::NONE
        .fill(p.input_fill())
        .corner_radius(CornerRadius::same(RADIUS_DEFAULT))
        .inner_margin(Margin::symmetric(14, SPACE_SM as i8))
        .show(ui, |ui| {
            ui.set_min_width(inner_w);
            ui.set_max_width(inner_w);
            let mut edit = egui::TextEdit::singleline(buf)
                .id(id)
                .frame(false)
                .hint_text(hint)
                .desired_width(inner_w);
            if monospace {
                edit = edit.font(font_mono_md());
            }
            let resp = ui.add(edit);
            resp.widget_info(|| WidgetInfo::labeled(WidgetType::TextEdit, true, hint));
            input_resp = Some(resp);
        });

    let resp = input_resp.expect("text_field renders input");
    paint_input_border(ui, p, frame_resp.response.rect, has_error, focused, resp.hovered() || ui.rect_contains_pointer(frame_resp.response.rect));
    resp
}

/// Options for the multiline wrapping `text_area` primitive.
#[derive(Debug, Clone, Copy)]
pub struct TextAreaOptions<'a> {
    pub hint: &'a str, pub monospace: bool, pub sensitive: bool, pub allow_newlines: bool,
    pub min_rows: usize, pub max_height: f32, pub has_error: bool, pub enabled: bool,
}
impl Default for TextAreaOptions<'_> {
    fn default() -> Self { Self { hint: "", monospace: false, sensitive: false, allow_newlines: true, min_rows: 3, max_height: 160.0, has_error: false, enabled: true } }
}

fn normalize_single_line_text(buf: &mut String) {
    if buf.contains('\r') || buf.contains('\n') { *buf = buf.replace("\r\n", " ").replace(['\r', '\n'], " "); }
}

/// Multiline wrapping text area (`input_fill`, subtle/hover/focus/error border, optional undoer wipe).
pub fn text_area(ui: &mut egui::Ui, p: &Palette, id: Id, buf: &mut String, opts: TextAreaOptions<'_>) -> Response {
    if !opts.allow_newlines { normalize_single_line_text(buf); }
    let focused = ui.memory(|m| m.has_focus(id));
    let outer_w = ui.available_width();
    let inner_w = if outer_w.is_finite() { (outer_w - 28.0).max(80.0) } else { 240.0 };
    let frame_resp = egui::Frame::NONE.fill(p.input_fill()).corner_radius(CornerRadius::same(RADIUS_DEFAULT)).inner_margin(Margin::symmetric(14, 6)).show(ui, |ui| {
        ui.set_min_width(inner_w); ui.set_max_width(inner_w);
        let edit_w = (inner_w - 10.0).max(60.0);
        egui::ScrollArea::vertical().id_salt(id.with("scroll")).min_scrolled_height(0.0).max_height(opts.max_height.max(40.0)).auto_shrink([false, true]).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded).show(ui, |ui| {
            let mut edit = egui::TextEdit::multiline(buf).id(id).frame(false).hint_text(opts.hint).desired_width(edit_w).desired_rows(opts.min_rows.max(1)).interactive(opts.enabled);
            if opts.monospace { edit = edit.font(font_mono_md()); }
            if !opts.allow_newlines { edit = edit.return_key(None); }
            let mut out = edit.show(ui);
            if opts.sensitive { out.state.clear_undoer(); out.state.store(ui.ctx(), id); }
            out.response.widget_info(|| WidgetInfo::labeled(WidgetType::TextEdit, opts.enabled, opts.hint));
            out.response
        }).inner
    });
    if !opts.allow_newlines { normalize_single_line_text(buf); }
    paint_input_border(ui, p, frame_resp.response.rect, opts.has_error, focused, opts.enabled && (frame_resp.inner.hovered() || ui.rect_contains_pointer(frame_resp.response.rect)));
    frame_resp.inner
}

/// Purge stored `TextEditState` undo buffers and stop active text input in `egui`.
pub fn clear_sensitive_memory(ctx: &egui::Context) {
    ctx.memory_mut(|mem| {
        mem.data
            .remove_by_type::<egui::widgets::text_edit::TextEditState>();
        mem.stop_text_input();
    });
}

/// Interactive locked overlay shown in place of an encrypted secret note textarea.
pub fn locked_note_overlay(ui: &mut egui::Ui, p: &Palette, id: Id, min_height: f32) -> Response {
    let enabled = ui.is_enabled();
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width().max(120.0), min_height.max(44.0)), Sense::hover());
    let response = ui.interact(rect, id, sense);
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, "Unlock secret note"));
    if ui.is_rect_visible(rect) {
        let hovered = enabled && (response.hovered() || response.is_pointer_button_down_on());
        let fill = if hovered { p.locked_overlay_hover_fill() } else { p.locked_overlay_fill() };
        let radius = CornerRadius::same(RADIUS_DEFAULT);
        ui.painter().rect_filled(rect, radius, fill);
        let (stroke, kind) = if response.has_focus() && enabled {
            (Stroke::new(2.0_f32, p.primary), egui::StrokeKind::Outside)
        } else {
            (p.subtle_border_stroke(), egui::StrokeKind::Inside)
        };
        ui.painter().rect_stroke(rect, radius, stroke, kind);
        let (icon, label, fg) = if hovered { (Icon::Unlock, "Unlock", p.on_surface) } else { (Icon::Lock, "Locked", p.on_surface_variant) };
        let galley = ui.painter().layout_no_wrap(label.to_owned(), font_label_lg(), fg);
        let icon_w = 16.0;
        let start_x = rect.center().x - (icon_w + SPACE_SM + galley.size().x) * 0.5;
        paint_icon(ui.painter(), Rect::from_center_size(Pos2::new(start_x + 8.0, rect.center().y), Vec2::splat(icon_w)), icon, fg);
        ui.painter().galley(Pos2::new(start_x + icon_w + SPACE_SM, rect.center().y - galley.size().y * 0.5), galley, fg);
    }
    response
}

/// Visual state of a `locked_secret_note_area` composite primitive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretNoteAreaState { Locked, Unlocking, Unlocked, MarkedForClear }

/// Display properties for `locked_secret_note_area`.
#[derive(Debug, Clone, Copy)]
pub struct SecretNoteAreaProps<'a> {
    pub state: SecretNoteAreaState, pub can_clear: bool, pub hint: &'a str, pub has_error: bool, pub enabled: bool,
}

/// User actions emitted by `locked_secret_note_area`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SecretNoteAreaAction {
    pub request_unlock: bool, pub request_cancel_unlock: bool, pub request_lock: bool,
    pub request_clear: bool, pub request_undo_clear: bool, pub changed: bool,
}

/// Secret note field with single-row header actions and locked/unlocking/unlocked/clear states.
pub fn locked_secret_note_area(
    ui: &mut egui::Ui, p: &Palette, id: Id, props: SecretNoteAreaProps<'_>, buf: &mut String,
    inline_pin_slot: impl FnOnce(&mut egui::Ui),
) -> SecretNoteAreaAction {
    locked_secret_note_area_inner(ui, p, id, props, buf, false, 3, inline_pin_slot)
}

/// Multiline secret note field for standalone Note entries (`allow_newlines: true`, `min_rows: 5`).
pub fn locked_secret_note_area_multiline(
    ui: &mut egui::Ui, p: &Palette, id: Id, props: SecretNoteAreaProps<'_>, buf: &mut String,
    inline_pin_slot: impl FnOnce(&mut egui::Ui),
) -> SecretNoteAreaAction {
    locked_secret_note_area_inner(ui, p, id, props, buf, true, 5, inline_pin_slot)
}

#[allow(clippy::too_many_arguments)]
fn locked_secret_note_area_inner(
    ui: &mut egui::Ui, p: &Palette, id: Id, props: SecretNoteAreaProps<'_>, buf: &mut String,
    allow_newlines: bool, min_rows: usize,
    inline_pin_slot: impl FnOnce(&mut egui::Ui),
) -> SecretNoteAreaAction {
    let mut action = SecretNoteAreaAction::default();
    ui.push_id(id, |ui| {
        ui.spacing_mut().item_spacing.y = SPACE_XS;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Secret note").font(font_label_md()).color(p.on_surface_variant));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let trash = props.can_clear && props.state != SecretNoteAreaState::MarkedForClear;
                if trash && icon_button(ui, p, Icon::Trash, "Delete note", props.enabled).clicked() { action.request_clear = true; }
                match props.state {
                    SecretNoteAreaState::Locked => if icon_button(ui, p, Icon::Unlock, "Unlock note", props.enabled).clicked() { action.request_unlock = true; },
                    SecretNoteAreaState::Unlocking => if icon_button(ui, p, Icon::Close, "Cancel unlock", props.enabled).clicked() { action.request_cancel_unlock = true; },
                    SecretNoteAreaState::Unlocked => if icon_button(ui, p, Icon::Lock, "Lock note", props.enabled).clicked() { action.request_lock = true; },
                    SecretNoteAreaState::MarkedForClear => if icon_button(ui, p, Icon::Undo, "Undo delete note", props.enabled).clicked() { action.request_undo_clear = true; },
                }
            });
        });
        match props.state {
            SecretNoteAreaState::Locked => {
                let resp = ui.add_enabled_ui(props.enabled, |ui| locked_note_overlay(ui, p, id.with("overlay"), 64.0)).inner;
                if props.enabled && resp.clicked() { action.request_unlock = true; }
            }
            SecretNoteAreaState::Unlocking => {
                let panel = surface_panel(ui, p.field_fill(), RADIUS_DEFAULT, Margin::same(SPACE_COMPACT as i8), inline_pin_slot);
                ui.painter().rect_stroke(panel.response.rect, CornerRadius::same(RADIUS_DEFAULT), p.subtle_border_stroke(), egui::StrokeKind::Inside);
            }
            SecretNoteAreaState::Unlocked => {
                let opts = TextAreaOptions { hint: props.hint, monospace: false, sensitive: true, allow_newlines, min_rows, max_height: 200.0, has_error: props.has_error, enabled: props.enabled };
                if text_area(ui, p, id.with("editor"), buf, opts).changed() { action.changed = true; }
            }
            SecretNoteAreaState::MarkedForClear => {
                surface_panel(ui, p.warning_container, RADIUS_MD, Margin::symmetric(SPACE_MD as i8, SPACE_COMPACT as i8), |ui| {
                    ui.horizontal(|ui| {
                        let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                        paint_icon(ui.painter(), icon_rect, Icon::Warning, p.on_warning_container);
                        ui.add_space(SPACE_XS);
                        ui.add(egui::Label::new(RichText::new("Note will be deleted on save.").font(font_body_sm()).color(p.on_warning_container)).wrap());
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ghost_button(ui, p, "Undo", props.enabled).clicked() { action.request_undo_clear = true; }
                        });
                    });
                });
            }
        }
    });
    action
}

fn render_sensitive_edit(
    ui: &mut egui::Ui,
    id: Id,
    buf: &mut String,
    hint: &str,
    auto_focus: bool,
    password: bool,
    desired_width: f32,
) -> Response {
    let mut output = egui::TextEdit::singleline(buf)
        .id(id)
        .frame(false)
        .font(font_mono_md())
        .password(password)
        .hint_text(hint)
        .desired_width(desired_width)
        .show(ui);
    output.state.clear_undoer();
    output.state.store(ui.ctx(), id);
    output
        .response
        .widget_info(|| WidgetInfo::labeled(WidgetType::TextEdit, true, hint));
    if auto_focus {
        output.response.request_focus();
    }
    output.response
}

/// Sensitive text input with undoer wipe every frame and inline vector `Eye`/`EyeOff` toggle.
#[allow(clippy::too_many_arguments)]
pub fn sensitive_text_field(
    ui: &mut egui::Ui,
    p: &Palette,
    id: Id,
    buf: &mut String,
    show: &mut bool,
    hint: &str,
    auto_focus: bool,
    has_error: bool,
) -> Response {
    let focused = ui.memory(|m| m.has_focus(id));
    let outer_w = ui.available_width();
    let inner_w = if outer_w.is_finite() {
        (outer_w - 28.0).max(120.0)
    } else {
        260.0
    };
    let mut input_resp = None;

    let frame_resp = egui::Frame::NONE
        .fill(p.input_fill())
        .corner_radius(CornerRadius::same(RADIUS_DEFAULT))
        .inner_margin(Margin::symmetric(14, 6))
        .show(ui, |ui| {
            ui.set_min_width(inner_w);
            ui.set_max_width(inner_w);
            ui.horizontal(|ui| {
                let spacing = ui.spacing().item_spacing.x;
                let w = (inner_w - ICON_BTN_SIZE - spacing - 8.0).max(60.0);
                input_resp = Some(render_sensitive_edit(
                    ui,
                    id,
                    buf,
                    hint,
                    auto_focus,
                    !*show,
                    w,
                ));
                let (icon, toggle_lbl) = if *show {
                    (Icon::EyeOff, "Hide value")
                } else {
                    (Icon::Eye, "Show value")
                };
                if icon_button(ui, p, icon, toggle_lbl, true).clicked() {
                    *show = !*show;
                }
            });
        });

    let resp = input_resp.expect("sensitive_text_field renders input");
    paint_input_border(ui, p, frame_resp.response.rect, has_error, focused, resp.hovered() || ui.rect_contains_pointer(frame_resp.response.rect));
    resp
}

/// Tactile PIN input with leading vector `Lock` icon, undoer wipe, and `Eye`/`EyeOff` toggle.
#[allow(clippy::too_many_arguments)]
pub fn tactile_pin_field(
    ui: &mut egui::Ui,
    p: &Palette,
    id: Id,
    pin: &mut String,
    show_pin: &mut bool,
    hint: &str,
    auto_focus: bool,
    has_error: bool,
) -> Response {
    let focused = ui.memory(|m| m.has_focus(id));
    let outer_w = ui.available_width();
    let inner_w = if outer_w.is_finite() {
        (outer_w - 28.0).max(120.0)
    } else {
        260.0
    };
    let mut input_resp = None;

    let frame_resp = egui::Frame::NONE
        .fill(p.input_fill())
        .corner_radius(CornerRadius::same(RADIUS_DEFAULT))
        .inner_margin(Margin::symmetric(14, 6))
        .show(ui, |ui| {
            ui.set_min_width(inner_w);
            ui.set_max_width(inner_w);
            ui.horizontal(|ui| {
                let spacing = ui.spacing().item_spacing.x;
                let (ic_rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                paint_icon(ui.painter(), ic_rect, Icon::Lock, p.on_surface_variant);

                let w = (inner_w - 16.0 - ICON_BTN_SIZE - spacing * 2.0 - 8.0).max(60.0);
                input_resp = Some(render_sensitive_edit(
                    ui,
                    id,
                    pin,
                    hint,
                    auto_focus,
                    !*show_pin,
                    w,
                ));
                let (icon, toggle_lbl) = if *show_pin {
                    (Icon::EyeOff, "Hide PIN")
                } else {
                    (Icon::Eye, "Show PIN")
                };
                if icon_button(ui, p, icon, toggle_lbl, true).clicked() {
                    *show_pin = !*show_pin;
                }
            });
        });

    let resp = input_resp.expect("tactile_pin_field renders input");
    paint_input_border(ui, p, frame_resp.response.rect, has_error, focused, resp.hovered() || ui.rect_contains_pointer(frame_resp.response.rect));
    resp
}

/// Inline action button descriptor for `value_box`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValueBoxAction {
    pub icon: Icon,
    pub label: &'static str,
    pub enabled: bool,
}

/// Tonal value box with selectable text and right-aligned inline vector icon actions.
/// Returns the index of the clicked action, if any.
pub fn value_box(
    ui: &mut egui::Ui,
    p: &Palette,
    value_text: &str,
    monospace: bool,
    actions: &[ValueBoxAction],
) -> Option<usize> {
    let mut clicked = None;
    surface_panel(
        ui,
        p.field_fill(),
        RADIUS_MD,
        Margin::symmetric(SPACE_MD as i8, SPACE_COMPACT as i8),
        |ui| {
            ui.horizontal(|ui| {
                let actions_w = (actions.len() as f32) * (ICON_BTN_SIZE + SPACE_XS);
                let text_w = (ui.available_width() - actions_w - SPACE_SM).max(80.0);
                ui.vertical(|ui| {
                    ui.set_max_width(text_w);
                    let font = if monospace {
                        font_mono_md()
                    } else {
                        font_body_md()
                    };
                    ui.add(
                        egui::Label::new(
                            RichText::new(value_text).font(font).color(p.on_surface),
                        )
                        .wrap()
                        .selectable(true),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    for (idx, action) in actions.iter().enumerate().rev() {
                        if icon_button(ui, p, action.icon, action.label, action.enabled).clicked() {
                            clicked = Some(idx);
                        }
                    }
                });
            });
        },
    );
    clicked
}

/// Smooth linear countdown bar for 30s auto-clear timers.
pub fn countdown_bar(
    ui: &mut egui::Ui,
    p: &Palette,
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
    let fill = if urgent { p.warning } else { p.primary };
    let time_color = if urgent {
        p.warning
    } else {
        p.on_surface_variant
    };

    ui.vertical(|ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(label)
                    .font(font_body_sm())
                    .color(p.on_surface_variant),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("{remaining_secs}s"))
                        .font(font_label_sm())
                        .color(time_color),
                );
            });
        });
        ui.add_space(SPACE_XS);
        let width = ui.available_width().max(60.0);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 4.0), Sense::hover());
        if ui.is_rect_visible(rect) {
            let r = CornerRadius::same(2);
            ui.painter()
                .rect_filled(rect, r, p.surface_container_highest);
            let fill_w = rect.width() * fraction;
            if fill_w > 0.0 {
                let fill_rect = Rect::from_min_size(rect.min, Vec2::new(fill_w, rect.height()));
                ui.painter().rect_filled(fill_rect, r, fill);
            }
        }
    });
}

/// 3px linear indeterminate progress bar for background Argon2id work.
pub fn indeterminate_bar(ui: &mut egui::Ui, p: &Palette, active: bool) {
    let width = ui.available_width().max(60.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 3.0), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let r = CornerRadius::same(2);
    ui.painter()
        .rect_filled(rect, r, p.surface_container_highest);
    if active {
        let t = (ui.input(|i| i.time) * 0.9).fract() as f32;
        let seg_w = rect.width() * 0.35;
        let start = rect.left() + (rect.width() + seg_w) * t - seg_w;
        let seg = Rect::from_min_max(
            Pos2::new(start.max(rect.left()), rect.top()),
            Pos2::new((start + seg_w).min(rect.right()), rect.bottom()),
        );
        if seg.width() > 0.0 {
            ui.painter().rect_filled(seg, r, p.primary);
        }
        ui.ctx().request_repaint_after(Duration::from_millis(33));
    }
}

/// Live delivery status for a connected app / receiver row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliveryRowState {
    Pending,
    Delivering,
    Delivered,
    Skipped,
    Failed,
}

/// One row displayed in `live_delivery_list`.
#[derive(Debug, Clone, Copy)]
pub struct DeliveryRow<'a> {
    pub label: &'a str,
    pub detail: Option<&'a str>,
    pub state: DeliveryRowState,
}

/// Option C single delivery status row (`Sent`, `Running...`, `Failed`, `Waiting`).
pub fn delivery_status_row(
    ui: &mut egui::Ui,
    p: &Palette,
    label: &str,
    detail: Option<&str>,
    state: DeliveryRowState,
) {
    let (icon, icon_color, badge_label, tone) = match state {
        DeliveryRowState::Pending => (Icon::Terminal, p.on_surface_variant, "Waiting", BadgeTone::Neutral),
        DeliveryRowState::Delivering => (Icon::Refresh, p.primary, "Running...", BadgeTone::Primary),
        DeliveryRowState::Delivered => (Icon::CheckCircle, p.success, "Sent", BadgeTone::Success),
        DeliveryRowState::Skipped => (Icon::Info, p.on_surface_variant, "Skipped", BadgeTone::Neutral),
        DeliveryRowState::Failed => (Icon::Error, p.error, "Failed", BadgeTone::Error),
    };
    surface_panel(
        ui,
        p.field_fill(),
        RADIUS_MD,
        Margin::symmetric(SPACE_MD as i8, SPACE_COMPACT as i8),
        |ui| {
            ui.horizontal(|ui| {
                let (ic_rect, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                paint_icon(ui.painter(), ic_rect, icon, icon_color);
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(label)
                            .font(font_title_md())
                            .color(p.on_surface),
                    );
                    if let Some(detail_text) = detail {
                        if !detail_text.is_empty() {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(detail_text)
                                        .font(font_body_sm())
                                        .color(p.on_surface_variant),
                                )
                                .wrap(),
                            );
                        }
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    status_badge(ui, p, badge_label, tone);
                });
            });
        },
    );
}

/// Tonal streaming receiver delivery list with vector status icons and semantic pill badges.
pub fn live_delivery_list(ui: &mut egui::Ui, p: &Palette, rows: &[DeliveryRow<'_>]) {
    for row in rows {
        delivery_status_row(ui, p, row.label, row.detail, row.state);
        ui.add_space(SPACE_SM);
    }
}

/// Collapsible monospace receiver output viewer using tonal surfaces and vector icons.
/// Returns copied text when the user clicks `Copy output`.
pub fn collapsible_output_box(
    ui: &mut egui::Ui,
    p: &Palette,
    id: Id,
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

    let summary = format!("{} lines", lines.len());
    let mut copied = None;

    disclosure_card(ui, p, id, Icon::Terminal, title, &summary, expanded, |ui| {
        if !lines.is_empty() {
            ui.horizontal(|ui| {
                if filter_chip(ui, p, "All", *filter == OutputFilter::All).clicked() {
                    *filter = OutputFilter::All;
                }
                if filter_chip(ui, p, "Errors", *filter == OutputFilter::Failed).clicked() {
                    *filter = OutputFilter::Failed;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ghost_button_with_icon(ui, p, Icon::Copy, "Copy output", true).clicked() {
                        copied = Some(
                            lines
                                .iter()
                                .filter(|l| matches_filter(l, filter))
                                .map(|l| format!("[{}] {}", l.label, l.text.as_str()))
                                .collect::<Vec<_>>()
                                .join("\n"),
                        );
                    }
                });
            });
            ui.add_space(SPACE_SM);
        }

        surface_panel(
            ui,
            p.elevated_surface_fill(),
            RADIUS_SM,
            Margin::symmetric(SPACE_COMPACT as i8, SPACE_SM as i8),
            |ui| {
                egui::ScrollArea::vertical()
                    .id_salt(id.with("log_scroll"))
                    .max_height(180.0)
                    .show(ui, |ui| {
                        for line in lines.iter().filter(|l| matches_filter(l, filter)) {
                            let color = if line.stream == OutputStream::Stderr {
                                p.error
                            } else {
                                p.on_surface
                            };
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!(
                                        "[{}] {}",
                                        line.label,
                                        line.text.as_str()
                                    ))
                                    .font(font_mono_sm())
                                    .color(color),
                                )
                                .wrap(),
                            );
                        }
                    });
            },
        );
    });

    copied
}
