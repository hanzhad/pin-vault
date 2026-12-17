use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Margin, Stroke, TextStyle, Visuals};

/// Page title font size in logical points.
pub const PAGE_TITLE_SIZE: f32 = 20.0;

/// Section heading font size in logical points.
pub const SECTION_HEADING_SIZE: f32 = 15.0;

/// Standard body font size in logical points.
pub const BODY_SIZE: f32 = 13.5;

/// Caption and badge font size in logical points.
pub const CAPTION_SIZE: f32 = 11.5;

/// Monospace font size in logical points.
pub const MONO_SIZE: f32 = 13.0;

/// Extra-small spacing unit in logical points.
pub const SPACE_XS: f32 = 4.0;

/// Small spacing unit in logical points.
pub const SPACE_SM: f32 = 8.0;

/// Medium spacing unit in logical points.
pub const SPACE_MD: f32 = 12.0;

/// Large spacing unit in logical points.
pub const SPACE_LG: f32 = 16.0;

/// Inner padding for section cards in logical points.
pub const CARD_PADDING: f32 = 16.0;

/// Standard height for buttons and single-line inputs in logical points.
pub const CONTROL_HEIGHT: f32 = 32.0;

/// Corner radius for cards, alerts, and controls in logical points.
pub const CORNER_RADIUS: f32 = 8.0;

/// Theme preference for GUI windows.
pub use crate::state::ThemePreference;

/// Semantic color tokens for Dark and Light themes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemePalette {
    pub is_dark: bool,
    pub bg_canvas: Color32,
    pub bg_sidebar: Color32,
    pub bg_card: Color32,
    pub bg_elevated: Color32,
    pub bg_input: Color32,
    pub border_subtle: Color32,
    pub border_strong: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub accent_primary: Color32,
    pub accent_text: Color32,
    pub success: Color32,
    pub success_bg: Color32,
    pub success_fg: Color32,
    pub warning: Color32,
    pub warning_bg: Color32,
    pub warning_fg: Color32,
    pub danger: Color32,
    pub danger_bg: Color32,
    pub danger_fg: Color32,
    pub info: Color32,
    pub info_bg: Color32,
    pub info_fg: Color32,
}

impl ThemePalette {
    /// Return the dark theme color palette with WCAG AA contrast ratios.
    pub const fn dark() -> Self {
        Self {
            is_dark: true,
            bg_canvas: Color32::from_rgb(17, 21, 28),
            bg_sidebar: Color32::from_rgb(22, 27, 36),
            bg_card: Color32::from_rgb(27, 34, 45),
            bg_elevated: Color32::from_rgb(34, 43, 57),
            bg_input: Color32::from_rgb(19, 24, 32),
            border_subtle: Color32::from_rgb(44, 55, 72),
            border_strong: Color32::from_rgb(67, 83, 107),
            text_primary: Color32::from_rgb(241, 245, 249),
            text_secondary: Color32::from_rgb(203, 213, 225),
            text_muted: Color32::from_rgb(154, 168, 189),
            accent_primary: Color32::from_rgb(37, 99, 235),
            accent_text: Color32::from_rgb(147, 197, 253),
            success: Color32::from_rgb(52, 211, 153),
            success_bg: Color32::from_rgb(15, 46, 36),
            success_fg: Color32::from_rgb(110, 231, 183),
            warning: Color32::from_rgb(251, 191, 36),
            warning_bg: Color32::from_rgb(51, 35, 10),
            warning_fg: Color32::from_rgb(253, 230, 138),
            danger: Color32::from_rgb(248, 113, 113),
            danger_bg: Color32::from_rgb(56, 20, 25),
            danger_fg: Color32::from_rgb(254, 202, 202),
            info: Color32::from_rgb(56, 189, 248),
            info_bg: Color32::from_rgb(14, 41, 59),
            info_fg: Color32::from_rgb(186, 230, 253),
        }
    }

    /// Return the light theme color palette with WCAG AA contrast ratios.
    pub const fn light() -> Self {
        Self {
            is_dark: false,
            bg_canvas: Color32::from_rgb(244, 246, 250),
            bg_sidebar: Color32::from_rgb(235, 240, 247),
            bg_card: Color32::from_rgb(255, 255, 255),
            bg_elevated: Color32::from_rgb(248, 250, 252),
            bg_input: Color32::from_rgb(255, 255, 255),
            border_subtle: Color32::from_rgb(208, 217, 230),
            border_strong: Color32::from_rgb(148, 163, 184),
            text_primary: Color32::from_rgb(15, 23, 42),
            text_secondary: Color32::from_rgb(51, 65, 85),
            text_muted: Color32::from_rgb(71, 85, 105),
            accent_primary: Color32::from_rgb(29, 78, 216),
            accent_text: Color32::from_rgb(29, 78, 216),
            success: Color32::from_rgb(4, 120, 87),
            success_bg: Color32::from_rgb(220, 252, 231),
            success_fg: Color32::from_rgb(6, 95, 70),
            warning: Color32::from_rgb(146, 64, 14),
            warning_bg: Color32::from_rgb(254, 243, 199),
            warning_fg: Color32::from_rgb(120, 53, 15),
            danger: Color32::from_rgb(185, 28, 28),
            danger_bg: Color32::from_rgb(254, 226, 226),
            danger_fg: Color32::from_rgb(153, 27, 27),
            info: Color32::from_rgb(3, 105, 161),
            info_bg: Color32::from_rgb(224, 242, 254),
            info_fg: Color32::from_rgb(7, 89, 133),
        }
    }

    /// Resolve a `ThemePalette` from a preference and system dark-mode flag.
    pub const fn resolve(pref: ThemePreference, system_dark: bool) -> Self {
        match pref {
            ThemePreference::System => {
                if system_dark {
                    Self::dark()
                } else {
                    Self::light()
                }
            }
            ThemePreference::Light => Self::light(),
            ThemePreference::Dark => Self::dark(),
        }
    }
}

/// Apply the design-system palette, typography, and spacing to an `egui::Context`.
pub fn apply_theme(ctx: &egui::Context, pref: ThemePreference) -> ThemePalette {
    let initial_system_dark_id = egui::Id::new("pin_vault_initial_system_dark");
    let pre_overwrite_dark = ctx.style().visuals.dark_mode;
    let fallback_system_dark = ctx.data_mut(|data| {
        if let Some(cached) = data.get_temp::<bool>(initial_system_dark_id) {
            cached
        } else {
            data.insert_temp(initial_system_dark_id, pre_overwrite_dark);
            pre_overwrite_dark
        }
    });
    let system_dark = match ctx.input(|i| i.raw.system_theme) {
        Some(egui::Theme::Dark) => true,
        Some(egui::Theme::Light) => false,
        None => fallback_system_dark,
    };
    let palette = ThemePalette::resolve(pref, system_dark);

    let radius = CornerRadius::same(CORNER_RADIUS as u8);
    let control_radius = CornerRadius::same(6);

    let mut visuals = if palette.is_dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    visuals.dark_mode = palette.is_dark;
    visuals.override_text_color = Some(palette.text_primary);
    visuals.panel_fill = palette.bg_canvas;
    visuals.window_fill = palette.bg_card;
    visuals.extreme_bg_color = palette.bg_input;
    visuals.faint_bg_color = palette.bg_elevated;
    visuals.code_bg_color = palette.bg_elevated;
    visuals.window_corner_radius = radius;
    visuals.window_stroke = Stroke::new(1.0_f32, palette.border_subtle);
    visuals.menu_corner_radius = control_radius;
    visuals.hyperlink_color = palette.accent_text;
    visuals.warn_fg_color = palette.warning;
    visuals.error_fg_color = palette.danger;

    visuals.selection.bg_fill = palette.accent_primary;
    visuals.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);

    visuals.widgets.noninteractive.bg_fill = palette.bg_card;
    visuals.widgets.noninteractive.weak_bg_fill = palette.bg_elevated;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, palette.border_subtle);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, palette.text_secondary);
    visuals.widgets.noninteractive.corner_radius = control_radius;

    visuals.widgets.inactive.bg_fill = palette.bg_elevated;
    visuals.widgets.inactive.weak_bg_fill = palette.bg_elevated;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, palette.border_subtle);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, palette.text_primary);
    visuals.widgets.inactive.corner_radius = control_radius;

    visuals.widgets.hovered.bg_fill = palette.bg_elevated;
    visuals.widgets.hovered.weak_bg_fill = palette.bg_elevated;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, palette.border_strong);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.5_f32, palette.text_primary);
    visuals.widgets.hovered.corner_radius = control_radius;

    visuals.widgets.active.bg_fill = palette.accent_primary;
    visuals.widgets.active.weak_bg_fill = palette.accent_primary;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, palette.accent_primary);
    visuals.widgets.active.fg_stroke = Stroke::new(1.5_f32, Color32::WHITE);
    visuals.widgets.active.corner_radius = control_radius;

    visuals.widgets.open.bg_fill = palette.bg_elevated;
    visuals.widgets.open.weak_bg_fill = palette.bg_elevated;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, palette.border_strong);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, palette.text_primary);
    visuals.widgets.open.corner_radius = control_radius;

    ctx.style_mut(|style| {
        style.visuals = visuals;
        style.spacing.item_spacing = egui::vec2(SPACE_SM, SPACE_SM);
        style.spacing.window_margin = Margin::same(CARD_PADDING as i8);
        style.spacing.button_padding = egui::vec2(10.0, 6.0);
        style.spacing.interact_size = egui::vec2(40.0, CONTROL_HEIGHT);

        style
            .text_styles
            .insert(TextStyle::Heading, FontId::new(PAGE_TITLE_SIZE, FontFamily::Proportional));
        style
            .text_styles
            .insert(TextStyle::Body, FontId::new(BODY_SIZE, FontFamily::Proportional));
        style
            .text_styles
            .insert(TextStyle::Button, FontId::new(BODY_SIZE, FontFamily::Proportional));
        style
            .text_styles
            .insert(TextStyle::Small, FontId::new(CAPTION_SIZE, FontFamily::Proportional));
        style
            .text_styles
            .insert(TextStyle::Monospace, FontId::new(MONO_SIZE, FontFamily::Monospace));
    });

    palette
}

fn srgb_channel_to_linear(channel: u8) -> f32 {
    let c = f32::from(channel) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Compute WCAG relative luminance for an opaque `Color32`.
pub fn relative_luminance(color: Color32) -> f32 {
    let r = srgb_channel_to_linear(color.r());
    let g = srgb_channel_to_linear(color.g());
    let b = srgb_channel_to_linear(color.b());
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// Compute WCAG contrast ratio between two opaque colors.
pub fn contrast_ratio(a: Color32, b: Color32) -> f32 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (lighter, darker) = if la >= lb { (la, lb) } else { (lb, la) };
    (lighter + 0.05) / (darker + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_wcag_aa(label: &str, fg: Color32, bg: Color32) {
        let ratio = contrast_ratio(fg, bg);
        assert!(
            ratio >= 4.5,
            "{label} contrast ratio {ratio:.2}:1 is below WCAG AA 4.5:1 ({fg:?} on {bg:?})"
        );
    }

    fn verify_palette_contrast(name: &str, p: ThemePalette) {
        let surfaces = [
            ("bg_canvas", p.bg_canvas),
            ("bg_sidebar", p.bg_sidebar),
            ("bg_card", p.bg_card),
            ("bg_elevated", p.bg_elevated),
            ("bg_input", p.bg_input),
        ];

        for (surface_name, surface) in surfaces {
            assert_wcag_aa(
                &format!("{name}: text_primary on {surface_name}"),
                p.text_primary,
                surface,
            );
            assert_wcag_aa(
                &format!("{name}: text_secondary on {surface_name}"),
                p.text_secondary,
                surface,
            );
            assert_wcag_aa(
                &format!("{name}: text_muted on {surface_name}"),
                p.text_muted,
                surface,
            );
            assert_wcag_aa(
                &format!("{name}: accent_text on {surface_name}"),
                p.accent_text,
                surface,
            );
            assert_wcag_aa(&format!("{name}: success on {surface_name}"), p.success, surface);
            assert_wcag_aa(&format!("{name}: warning on {surface_name}"), p.warning, surface);
            assert_wcag_aa(&format!("{name}: danger on {surface_name}"), p.danger, surface);
            assert_wcag_aa(&format!("{name}: info on {surface_name}"), p.info, surface);
        }

        assert_wcag_aa(
            &format!("{name}: white on accent_primary"),
            Color32::WHITE,
            p.accent_primary,
        );
        assert_wcag_aa(
            &format!("{name}: success_fg on success_bg"),
            p.success_fg,
            p.success_bg,
        );
        assert_wcag_aa(
            &format!("{name}: warning_fg on warning_bg"),
            p.warning_fg,
            p.warning_bg,
        );
        assert_wcag_aa(
            &format!("{name}: danger_fg on danger_bg"),
            p.danger_fg,
            p.danger_bg,
        );
        assert_wcag_aa(&format!("{name}: info_fg on info_bg"), p.info_fg, p.info_bg);
    }

    #[test]
    fn dark_and_light_palettes_meet_wcag_aa_contrast() {
        verify_palette_contrast("dark", ThemePalette::dark());
        verify_palette_contrast("light", ThemePalette::light());
    }

    #[test]
    fn apply_theme_respects_preference_and_system_fallback() {
        let ctx = egui::Context::default();

        let light = apply_theme(&ctx, ThemePreference::Light);
        assert!(!light.is_dark);
        assert!(!ctx.style().visuals.dark_mode);

        let dark = apply_theme(&ctx, ThemePreference::Dark);
        assert!(dark.is_dark);
        assert!(ctx.style().visuals.dark_mode);

        let resolved_dark = ThemePalette::resolve(ThemePreference::System, true);
        assert_eq!(resolved_dark, ThemePalette::dark());

        let resolved_light = ThemePalette::resolve(ThemePreference::System, false);
        assert_eq!(resolved_light, ThemePalette::light());
    }

    #[test]
    fn apply_theme_system_does_not_latch_after_explicit_light_or_dark() {
        let ctx = egui::Context::default();

        let initial_system = apply_theme(&ctx, ThemePreference::System);
        assert!(initial_system.is_dark);
        assert!(ctx.style().visuals.dark_mode);

        let light = apply_theme(&ctx, ThemePreference::Light);
        assert!(!light.is_dark);
        assert!(!ctx.style().visuals.dark_mode);

        let restored_system = apply_theme(&ctx, ThemePreference::System);
        assert!(restored_system.is_dark);
        assert!(ctx.style().visuals.dark_mode);

        let dark = apply_theme(&ctx, ThemePreference::Dark);
        assert!(dark.is_dark);

        let restored_after_dark = apply_theme(&ctx, ThemePreference::System);
        assert!(restored_after_dark.is_dark);

        let os_light_ctx = egui::Context::default();
        let mut system_is_dark = None;
        let _ = os_light_ctx.run(
            egui::RawInput {
                system_theme: Some(egui::Theme::Light),
                ..Default::default()
            },
            |ctx| {
                let first = apply_theme(ctx, ThemePreference::System);
                assert!(!first.is_dark);

                let explicit_dark = apply_theme(ctx, ThemePreference::Dark);
                assert!(explicit_dark.is_dark);

                let back_to_system = apply_theme(ctx, ThemePreference::System);
                system_is_dark = Some(back_to_system.is_dark);
            },
        );
        assert_eq!(system_is_dark, Some(false));
        assert!(!os_light_ctx.style().visuals.dark_mode);

        // Multi-frame run with RawInput::default() after explicit Light must not lose initial system theme.
        let multi_frame_ctx = egui::Context::default();
        let mut frame_results = Vec::new();
        for pref in [
            ThemePreference::System,
            ThemePreference::Light,
            ThemePreference::System,
        ] {
            let _ = multi_frame_ctx.run(egui::RawInput::default(), |ctx| {
                frame_results.push(apply_theme(ctx, pref).is_dark);
            });
        }
        assert_eq!(frame_results, vec![true, false, true]);
    }
}
