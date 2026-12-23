//! Leaf geometry telemetry types collected during a rendered GUI frame.

use eframe::egui;

const RECT_TOLERANCE: f32 = 0.5;

/// Geometry and clipping telemetry collected during a rendered GUI frame.
#[derive(Debug, Clone)]
pub struct FrameLayoutReport {
    pub screen_rect: egui::Rect,
    pub header_rect: Option<egui::Rect>,
    pub sidebar_rect: Option<egui::Rect>,
    pub central_rect: Option<egui::Rect>,
    pub modal_rects: Vec<egui::Rect>,
    pub clipped_or_empty_controls: Vec<String>,
    pub interactive_rects: Vec<(String, egui::Rect)>,
}

impl Default for FrameLayoutReport {
    fn default() -> Self {
        Self::new(egui::Rect::NOTHING)
    }
}

impl FrameLayoutReport {
    /// Initialize a layout report for the current frame screen bounds.
    pub fn new(screen_rect: egui::Rect) -> Self {
        Self {
            screen_rect,
            header_rect: None,
            sidebar_rect: None,
            central_rect: None,
            modal_rects: Vec::new(),
            clipped_or_empty_controls: Vec::new(),
            interactive_rects: Vec::new(),
        }
    }

    /// Record a top-level panel rectangle and flag empty or overflowing bounds.
    pub fn record_panel(&mut self, name: &str, rect: egui::Rect) {
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            self.clipped_or_empty_controls
                .push(format!("{name}: empty panel rect ({rect:?})"));
            return;
        }
        if !rect_inside(rect, self.screen_rect, RECT_TOLERANCE) {
            self.clipped_or_empty_controls.push(format!(
                "{name}: panel outside screen ({rect:?} vs {:?})",
                self.screen_rect
            ));
        }
    }

    /// Record a modal window rectangle and flag empty or overflowing bounds.
    pub fn record_modal(&mut self, name: &str, rect: egui::Rect) {
        self.modal_rects.push(rect);
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            self.clipped_or_empty_controls
                .push(format!("{name}: empty modal rect ({rect:?})"));
            return;
        }
        if !rect_inside(rect, self.screen_rect, RECT_TOLERANCE) {
            self.clipped_or_empty_controls.push(format!(
                "{name}: modal outside screen ({rect:?} vs {:?})",
                self.screen_rect
            ));
        }
    }

    /// Record an interactive control rectangle and verify visibility bounds.
    pub fn record_control(
        &mut self,
        ui: &egui::Ui,
        label: &str,
        rect: egui::Rect,
        inside_vertical_scroll: bool,
    ) {
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            self.interactive_rects.push((label.to_string(), rect));
            self.clipped_or_empty_controls
                .push(format!("{label}: empty control rect ({rect:?})"));
            return;
        }
        if inside_vertical_scroll {
            let clip = ui.clip_rect();
            let horiz_screen = rect.min.x >= self.screen_rect.min.x - RECT_TOLERANCE
                && rect.max.x <= self.screen_rect.max.x + RECT_TOLERANCE;
            let horiz_clip = rect.min.x >= clip.min.x - RECT_TOLERANCE
                && rect.max.x <= clip.max.x + RECT_TOLERANCE;
            if !horiz_screen || !horiz_clip {
                self.interactive_rects.push((label.to_string(), rect));
                self.clipped_or_empty_controls.push(format!(
                    "{label}: horizontally clipped ({rect:?} vs screen {:?}, clip {clip:?})",
                    self.screen_rect
                ));
                return;
            }
            let visible = rect.intersect(clip);
            if visible.width() > 0.0 && visible.height() > 0.0 {
                self.interactive_rects.push((label.to_string(), visible));
            }
        } else {
            self.interactive_rects.push((label.to_string(), rect));
            if !rect_inside(rect, self.screen_rect, RECT_TOLERANCE) {
                self.clipped_or_empty_controls.push(format!(
                    "{label}: control outside screen ({rect:?} vs {:?})",
                    self.screen_rect
                ));
            }
        }
    }
}

fn rect_inside(inner: egui::Rect, outer: egui::Rect, tolerance: f32) -> bool {
    inner.min.x >= outer.min.x - tolerance
        && inner.min.y >= outer.min.y - tolerance
        && inner.max.x <= outer.max.x + tolerance
        && inner.max.y <= outer.max.y + tolerance
}
