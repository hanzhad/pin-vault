//! Zone A1: 100% vector `egui::Painter` icons for Option C (zero Unicode dingbats).

use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, Shape, Stroke, Vec2};

use crate::kit::tokens::{Palette, RADIUS_DEFAULT};

/// Canonical vector icon set for PinVault Option C screens and floating sheets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Icon {
    Key,
    Receiver,
    Search,
    Close,
    ChevronRight,
    ChevronDown,
    ArrowBack,
    MoreVert,
    Eye,
    EyeOff,
    Copy,
    Check,
    CheckCircle,
    Plus,
    Settings,
    Shield,
    ShieldLock,
    Lock,
    Unlock,
    Trash,
    Edit,
    Refresh,
    Warning,
    Error,
    Info,
    Terminal,
    Tag,
    Person,
    Database,
    Cloud,
    Package,
    Send,
    App,
    Timer,
    Note,
    Undo,
}

fn pt(rect: Rect, x: f32, y: f32) -> Pos2 {
    Pos2::new(
        rect.left() + rect.width() * x,
        rect.top() + rect.height() * y,
    )
}

fn stroke_width(rect: Rect) -> f32 {
    (rect.width().min(rect.height()) * 0.11).clamp(1.25, 2.2)
}

/// Paint a crisp vector icon inside `rect` using `color`.
pub fn paint_icon(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    let sw = stroke_width(rect);
    let st = Stroke::new(sw, color);
    let r = rect.width().min(rect.height());

    match icon {
        Icon::Key => {
            let head = pt(rect, 0.34, 0.42);
            painter.circle_stroke(head, r * 0.19, st);
            painter.line_segment([pt(rect, 0.48, 0.56), pt(rect, 0.84, 0.84)], st);
            painter.line_segment([pt(rect, 0.68, 0.72), pt(rect, 0.78, 0.62)], st);
            painter.line_segment([pt(rect, 0.77, 0.79), pt(rect, 0.86, 0.70)], st);
        }
        Icon::Receiver | Icon::Terminal => {
            let frame = Rect::from_min_max(pt(rect, 0.12, 0.18), pt(rect, 0.88, 0.82));
            painter.rect_stroke(
                frame,
                CornerRadius::same((r * 0.14).round() as u8),
                st,
                egui::StrokeKind::Inside,
            );
            painter.add(Shape::line(
                vec![pt(rect, 0.28, 0.38), pt(rect, 0.44, 0.50), pt(rect, 0.28, 0.62)],
                st,
            ));
            painter.line_segment([pt(rect, 0.52, 0.62), pt(rect, 0.72, 0.62)], st);
        }
        Icon::Search => {
            painter.circle_stroke(pt(rect, 0.44, 0.44), r * 0.26, st);
            painter.line_segment([pt(rect, 0.63, 0.63), pt(rect, 0.84, 0.84)], st);
        }
        Icon::Close => {
            painter.line_segment([pt(rect, 0.24, 0.24), pt(rect, 0.76, 0.76)], st);
            painter.line_segment([pt(rect, 0.76, 0.24), pt(rect, 0.24, 0.76)], st);
        }
        Icon::ChevronRight => {
            painter.add(Shape::line(
                vec![pt(rect, 0.36, 0.22), pt(rect, 0.64, 0.50), pt(rect, 0.36, 0.78)],
                st,
            ));
        }
        Icon::ChevronDown => {
            painter.add(Shape::line(
                vec![pt(rect, 0.22, 0.36), pt(rect, 0.50, 0.64), pt(rect, 0.78, 0.36)],
                st,
            ));
        }
        Icon::ArrowBack => {
            painter.line_segment([pt(rect, 0.78, 0.50), pt(rect, 0.24, 0.50)], st);
            painter.add(Shape::line(
                vec![pt(rect, 0.48, 0.24), pt(rect, 0.22, 0.50), pt(rect, 0.48, 0.76)],
                st,
            ));
        }
        Icon::MoreVert => {
            let dot_r = (r * 0.085).max(1.3);
            painter.circle_filled(pt(rect, 0.50, 0.24), dot_r, color);
            painter.circle_filled(pt(rect, 0.50, 0.50), dot_r, color);
            painter.circle_filled(pt(rect, 0.50, 0.76), dot_r, color);
        }
        Icon::Eye => {
            painter.add(Shape::line(
                vec![
                    pt(rect, 0.12, 0.50),
                    pt(rect, 0.30, 0.30),
                    pt(rect, 0.50, 0.24),
                    pt(rect, 0.70, 0.30),
                    pt(rect, 0.88, 0.50),
                    pt(rect, 0.70, 0.70),
                    pt(rect, 0.50, 0.76),
                    pt(rect, 0.30, 0.70),
                    pt(rect, 0.12, 0.50),
                ],
                st,
            ));
            painter.circle_filled(pt(rect, 0.50, 0.50), r * 0.13, color);
        }
        Icon::EyeOff => {
            paint_icon(painter, rect, Icon::Eye, color);
            painter.line_segment([pt(rect, 0.18, 0.82), pt(rect, 0.82, 0.18)], st);
        }
        Icon::Copy => {
            let back = Rect::from_min_max(pt(rect, 0.18, 0.16), pt(rect, 0.66, 0.68));
            let front = Rect::from_min_max(pt(rect, 0.34, 0.32), pt(rect, 0.82, 0.84));
            let cr = CornerRadius::same((r * 0.10).round() as u8);
            painter.rect_stroke(back, cr, st, egui::StrokeKind::Inside);
            painter.rect_stroke(front, cr, st, egui::StrokeKind::Inside);
        }
        Icon::Check => {
            painter.add(Shape::line(
                vec![pt(rect, 0.20, 0.52), pt(rect, 0.42, 0.74), pt(rect, 0.82, 0.28)],
                st,
            ));
        }
        Icon::CheckCircle => {
            painter.circle_stroke(pt(rect, 0.50, 0.50), r * 0.38, st);
            painter.add(Shape::line(
                vec![pt(rect, 0.32, 0.52), pt(rect, 0.45, 0.65), pt(rect, 0.70, 0.38)],
                st,
            ));
        }
        Icon::Plus => {
            painter.line_segment([pt(rect, 0.50, 0.20), pt(rect, 0.50, 0.80)], st);
            painter.line_segment([pt(rect, 0.20, 0.50), pt(rect, 0.80, 0.50)], st);
        }
        Icon::Settings => {
            for (y, knob_x) in [(0.26, 0.36), (0.50, 0.66), (0.74, 0.42)] {
                painter.line_segment([pt(rect, 0.16, y), pt(rect, 0.84, y)], st);
                painter.circle_filled(pt(rect, knob_x, y), r * 0.10, color);
            }
        }
        Icon::Shield => {
            painter.add(Shape::line(
                vec![
                    pt(rect, 0.50, 0.14),
                    pt(rect, 0.82, 0.26),
                    pt(rect, 0.80, 0.56),
                    pt(rect, 0.50, 0.86),
                    pt(rect, 0.20, 0.56),
                    pt(rect, 0.18, 0.26),
                    pt(rect, 0.50, 0.14),
                ],
                st,
            ));
        }
        Icon::ShieldLock => {
            paint_icon(painter, rect, Icon::Shield, color);
            let inner_st = Stroke::new((sw * 0.85).max(1.1), color);
            let lock_body = Rect::from_min_max(pt(rect, 0.37, 0.48), pt(rect, 0.63, 0.68));
            painter.rect_stroke(
                lock_body,
                CornerRadius::same(2),
                inner_st,
                egui::StrokeKind::Inside,
            );
            painter.add(Shape::line(
                vec![
                    pt(rect, 0.43, 0.48),
                    pt(rect, 0.43, 0.38),
                    pt(rect, 0.50, 0.33),
                    pt(rect, 0.57, 0.38),
                    pt(rect, 0.57, 0.48),
                ],
                inner_st,
            ));
        }
        Icon::Lock => {
            let body = Rect::from_min_max(pt(rect, 0.20, 0.46), pt(rect, 0.80, 0.86));
            painter.rect_stroke(
                body,
                CornerRadius::same((r * 0.12).round() as u8),
                st,
                egui::StrokeKind::Inside,
            );
            painter.add(Shape::line(
                vec![
                    pt(rect, 0.34, 0.46),
                    pt(rect, 0.34, 0.30),
                    pt(rect, 0.42, 0.20),
                    pt(rect, 0.58, 0.20),
                    pt(rect, 0.66, 0.30),
                    pt(rect, 0.66, 0.46),
                ],
                st,
            ));
        }
        Icon::Unlock => {
            let body = Rect::from_min_max(pt(rect, 0.20, 0.46), pt(rect, 0.80, 0.86));
            painter.rect_stroke(
                body,
                CornerRadius::same((r * 0.12).round() as u8),
                st,
                egui::StrokeKind::Inside,
            );
            painter.add(Shape::line(
                vec![
                    pt(rect, 0.34, 0.46),
                    pt(rect, 0.34, 0.28),
                    pt(rect, 0.42, 0.18),
                    pt(rect, 0.58, 0.18),
                    pt(rect, 0.66, 0.26),
                ],
                st,
            ));
        }
        Icon::Trash => {
            painter.line_segment([pt(rect, 0.18, 0.28), pt(rect, 0.82, 0.28)], st);
            painter.line_segment([pt(rect, 0.38, 0.18), pt(rect, 0.62, 0.18)], st);
            painter.add(Shape::line(
                vec![
                    pt(rect, 0.26, 0.28),
                    pt(rect, 0.30, 0.84),
                    pt(rect, 0.70, 0.84),
                    pt(rect, 0.74, 0.28),
                ],
                st,
            ));
        }
        Icon::Edit => {
            painter.add(Shape::line(
                vec![
                    pt(rect, 0.20, 0.80),
                    pt(rect, 0.26, 0.60),
                    pt(rect, 0.68, 0.18),
                    pt(rect, 0.82, 0.32),
                    pt(rect, 0.40, 0.74),
                    pt(rect, 0.20, 0.80),
                ],
                st,
            ));
        }
        Icon::Refresh => {
            painter.add(Shape::line(
                vec![
                    pt(rect, 0.78, 0.36),
                    pt(rect, 0.66, 0.22),
                    pt(rect, 0.44, 0.20),
                    pt(rect, 0.24, 0.34),
                    pt(rect, 0.22, 0.58),
                    pt(rect, 0.36, 0.78),
                    pt(rect, 0.60, 0.80),
                    pt(rect, 0.78, 0.66),
                ],
                st,
            ));
            painter.add(Shape::line(
                vec![pt(rect, 0.64, 0.36), pt(rect, 0.80, 0.36), pt(rect, 0.80, 0.20)],
                st,
            ));
        }
        Icon::Warning => {
            painter.add(Shape::line(
                vec![
                    pt(rect, 0.50, 0.16),
                    pt(rect, 0.86, 0.82),
                    pt(rect, 0.14, 0.82),
                    pt(rect, 0.50, 0.16),
                ],
                st,
            ));
            painter.line_segment([pt(rect, 0.50, 0.40), pt(rect, 0.50, 0.60)], st);
            painter.circle_filled(pt(rect, 0.50, 0.72), (r * 0.06).max(1.1), color);
        }
        Icon::Error => {
            painter.circle_stroke(pt(rect, 0.50, 0.50), r * 0.36, st);
            painter.line_segment([pt(rect, 0.36, 0.36), pt(rect, 0.64, 0.64)], st);
            painter.line_segment([pt(rect, 0.64, 0.36), pt(rect, 0.36, 0.64)], st);
        }
        Icon::Info => {
            painter.circle_stroke(pt(rect, 0.50, 0.50), r * 0.36, st);
            painter.circle_filled(pt(rect, 0.50, 0.34), (r * 0.06).max(1.1), color);
            painter.line_segment([pt(rect, 0.50, 0.46), pt(rect, 0.50, 0.68)], st);
        }
        Icon::Tag => {
            painter.add(Shape::line(
                vec![
                    pt(rect, 0.18, 0.20),
                    pt(rect, 0.50, 0.20),
                    pt(rect, 0.84, 0.54),
                    pt(rect, 0.54, 0.84),
                    pt(rect, 0.20, 0.50),
                    pt(rect, 0.18, 0.20),
                ],
                st,
            ));
            painter.circle_filled(pt(rect, 0.34, 0.34), (r * 0.06).max(1.1), color);
        }
        Icon::Person => {
            painter.circle_stroke(pt(rect, 0.50, 0.33), r * 0.16, st);
            painter.add(Shape::line(
                vec![
                    pt(rect, 0.20, 0.82),
                    pt(rect, 0.24, 0.68),
                    pt(rect, 0.36, 0.60),
                    pt(rect, 0.64, 0.60),
                    pt(rect, 0.76, 0.68),
                    pt(rect, 0.80, 0.82),
                ],
                st,
            ));
        }
        Icon::Database => {
            let body = Rect::from_min_max(pt(rect, 0.20, 0.22), pt(rect, 0.80, 0.80));
            painter.rect_stroke(
                body,
                CornerRadius::same((r * 0.16).round() as u8),
                st,
                egui::StrokeKind::Inside,
            );
            painter.line_segment([pt(rect, 0.20, 0.42), pt(rect, 0.80, 0.42)], st);
            painter.line_segment([pt(rect, 0.20, 0.61), pt(rect, 0.80, 0.61)], st);
        }
        Icon::Cloud => {
            painter.add(Shape::line(
                vec![
                    pt(rect, 0.26, 0.74),
                    pt(rect, 0.16, 0.66),
                    pt(rect, 0.18, 0.50),
                    pt(rect, 0.32, 0.44),
                    pt(rect, 0.42, 0.28),
                    pt(rect, 0.62, 0.28),
                    pt(rect, 0.74, 0.44),
                    pt(rect, 0.84, 0.52),
                    pt(rect, 0.82, 0.68),
                    pt(rect, 0.72, 0.74),
                    pt(rect, 0.26, 0.74),
                ],
                st,
            ));
        }
        Icon::Package => {
            painter.add(Shape::line(
                vec![
                    pt(rect, 0.50, 0.14),
                    pt(rect, 0.84, 0.32),
                    pt(rect, 0.84, 0.68),
                    pt(rect, 0.50, 0.86),
                    pt(rect, 0.16, 0.68),
                    pt(rect, 0.16, 0.32),
                    pt(rect, 0.50, 0.14),
                ],
                st,
            ));
            painter.add(Shape::line(
                vec![pt(rect, 0.16, 0.32), pt(rect, 0.50, 0.50), pt(rect, 0.84, 0.32)],
                st,
            ));
            painter.line_segment([pt(rect, 0.50, 0.50), pt(rect, 0.50, 0.86)], st);
        }
        Icon::Send => {
            painter.add(Shape::line(
                vec![
                    pt(rect, 0.16, 0.22),
                    pt(rect, 0.86, 0.50),
                    pt(rect, 0.16, 0.78),
                    pt(rect, 0.30, 0.50),
                    pt(rect, 0.16, 0.22),
                ],
                st,
            ));
            painter.line_segment([pt(rect, 0.30, 0.50), pt(rect, 0.82, 0.50)], st);
        }
        Icon::App => {
            let outer = Rect::from_min_max(pt(rect, 0.18, 0.18), pt(rect, 0.82, 0.82));
            painter.rect_stroke(
                outer,
                CornerRadius::same((r * 0.16).round() as u8),
                st,
                egui::StrokeKind::Inside,
            );
            painter.line_segment([pt(rect, 0.18, 0.38), pt(rect, 0.82, 0.38)], st);
            painter.circle_filled(pt(rect, 0.34, 0.58), (r * 0.06).max(1.2), color);
            painter.line_segment([pt(rect, 0.48, 0.58), pt(rect, 0.68, 0.58)], st);
        }
        Icon::Timer => {
            painter.circle_stroke(pt(rect, 0.50, 0.56), r * 0.30, st);
            painter.line_segment([pt(rect, 0.40, 0.18), pt(rect, 0.60, 0.18)], st);
            painter.line_segment([pt(rect, 0.50, 0.56), pt(rect, 0.50, 0.38)], st);
            painter.line_segment([pt(rect, 0.50, 0.56), pt(rect, 0.64, 0.56)], st);
        }
        Icon::Note => {
            painter.line_segment([pt(rect, 0.18, 0.28), pt(rect, 0.82, 0.28)], st);
            painter.line_segment([pt(rect, 0.18, 0.50), pt(rect, 0.82, 0.50)], st);
            painter.line_segment([pt(rect, 0.18, 0.72), pt(rect, 0.60, 0.72)], st);
        }
        Icon::Undo => {
            painter.add(Shape::line(vec![
                pt(rect, 0.22, 0.42), pt(rect, 0.56, 0.42), pt(rect, 0.72, 0.48),
                pt(rect, 0.78, 0.62), pt(rect, 0.72, 0.76), pt(rect, 0.56, 0.80), pt(rect, 0.34, 0.80),
            ], st));
            painter.add(Shape::line(vec![pt(rect, 0.40, 0.24), pt(rect, 0.20, 0.42), pt(rect, 0.40, 0.60)], st));
        }
    }
}

/// Paint the Option C Calm Local Vault brand emblem (`primary-container` badge + `ShieldLock`).
pub fn paint_brand_emblem(painter: &egui::Painter, rect: Rect, p: &Palette) {
    let side = rect.width().min(rect.height());
    let cr = CornerRadius::same((side * 0.25).round().clamp(f32::from(RADIUS_DEFAULT), 16.0) as u8);
    painter.rect_filled(rect, cr, p.primary_container);
    let icon_size = (side * 0.58).max(12.0);
    let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(icon_size));
    paint_icon(painter, icon_rect, Icon::ShieldLock, p.on_primary_container);
}

/// Allocate `size x size` and paint a vector `Icon`.
pub fn draw_icon(ui: &mut egui::Ui, icon: Icon, size: f32, color: Color32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        paint_icon(ui.painter(), rect, icon, color);
    }
    response
}

/// Allocate `size x size` and paint the Option C brand emblem.
pub fn draw_brand_emblem(ui: &mut egui::Ui, size: f32, p: &Palette) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        paint_brand_emblem(ui.painter(), rect, p);
    }
    response
}
