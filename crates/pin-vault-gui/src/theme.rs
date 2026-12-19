use std::sync::Arc;

use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Margin, Shadow, Stroke, TextStyle, Visuals};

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

/// M3 typography, spacing, and corner-radius tokens.
pub const HEADLINE_SMALL_SIZE: f32 = 22.0;
pub const TITLE_MEDIUM_SIZE: f32 = 16.0;
pub const TITLE_SMALL_SIZE: f32 = 14.0;
pub const BODY_MEDIUM_SIZE: f32 = 14.0;
pub const BODY_SMALL_SIZE: f32 = 12.5;
pub const LABEL_LARGE_SIZE: f32 = 14.0;
pub const LABEL_SMALL_SIZE: f32 = 11.5;
pub const MONO_BODY_SIZE: f32 = 13.0;
pub const SPACE_1: f32 = 4.0;
pub const SPACE_2: f32 = 8.0;
pub const SPACE_3: f32 = 12.0;
pub const SPACE_4: f32 = 16.0;
pub const SPACE_6: f32 = 24.0;
pub const SPACE_8: f32 = 32.0;
pub const RADIUS_CHIP: u8 = 8;
pub const RADIUS_SMALL: u8 = 12;
pub const RADIUS_MEDIUM: u8 = 16;
pub const RADIUS_PILL: u8 = 20;
pub const RADIUS_SEARCH_PILL: u8 = 22;
pub const RADIUS_LARGE: u8 = 24;

/// M3 font family name for Medium (500) headings, buttons, and titles.
pub const MEDIUM_FONT_FAMILY: &str = "Medium";

/// Return a Medium-weight `FontId` at the given point size.
pub fn font_medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(MEDIUM_FONT_FAMILY.into()))
}

/// Return a Medium-weight `FontId` if registered in `ui`, else fall back to Regular.
pub fn font_medium_for(ui: &egui::Ui, size: f32) -> FontId {
    let target = FontFamily::Name(MEDIUM_FONT_FAMILY.into());
    if ui.fonts(|f| f.families().iter().any(|fam| *fam == target)) {
        FontId::new(size, target)
    } else {
        font_regular(size)
    }
}

/// Return a Regular-weight proportional `FontId` at the given point size.
pub fn font_regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

/// Return a Monospace `FontId` at the given point size.
pub fn font_mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

/// Map raw outer-layer identifiers to human-readable labels for Settings UI.
pub fn human_outer_layer_name(raw: &str) -> String {
    match raw {
        "windows-dpapi" => "Windows DPAPI".to_string(),
        "wsl-dpapi" => "WSL DPAPI".to_string(),
        "macos-keychain" => "macOS Keychain".to_string(),
        "PIN_VAULT_WRAP" => "Custom wrapper (PIN_VAULT_WRAP)".to_string(),
        "headless-linux" => "Headless Linux (setup required)".to_string(),
        other => other.to_string(),
    }
}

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
    // Material 3 surface, text, accent, and semantic tokens
    pub surface: Color32,
    pub surface_container_lowest: Color32,
    pub surface_container_low: Color32,
    pub surface_container: Color32,
    pub surface_container_high: Color32,
    pub surface_container_highest: Color32,
    pub outline_variant: Color32,
    pub outline: Color32,
    pub scrim: Color32,
    pub on_surface: Color32,
    pub on_surface_variant: Color32,
    pub on_surface_muted: Color32,
    pub primary: Color32,
    pub on_primary: Color32,
    pub primary_hover: Color32,
    pub primary_container: Color32,
    pub on_primary_container: Color32,
    pub success_container: Color32,
    pub on_success_container: Color32,
    pub warning_container: Color32,
    pub on_warning_container: Color32,
    pub error: Color32,
    pub error_container: Color32,
    pub on_error_container: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb(((hex >> 16) & 0xFF) as u8, ((hex >> 8) & 0xFF) as u8, (hex & 0xFF) as u8)
}

impl ThemePalette {
    #[allow(clippy::too_many_arguments)]
    const fn from_m3(
        is_dark: bool,
        surface: Color32, surface_container_lowest: Color32, surface_container_low: Color32,
        surface_container: Color32, surface_container_high: Color32, surface_container_highest: Color32,
        outline_variant: Color32, outline: Color32, scrim: Color32,
        on_surface: Color32, on_surface_variant: Color32, on_surface_muted: Color32,
        primary: Color32, on_primary: Color32, primary_hover: Color32,
        primary_container: Color32, on_primary_container: Color32,
        success: Color32, success_container: Color32, on_success_container: Color32,
        warning: Color32, warning_container: Color32, on_warning_container: Color32,
        error: Color32, error_container: Color32, on_error_container: Color32,
        accent_primary: Color32,
    ) -> Self {
        Self {
            is_dark, bg_canvas: surface, bg_sidebar: surface_container_low,
            bg_card: surface_container_lowest, bg_elevated: surface_container,
            bg_input: surface_container_lowest, border_subtle: outline_variant,
            border_strong: outline, text_primary: on_surface, text_secondary: on_surface_variant,
            text_muted: on_surface_muted, accent_primary, accent_text: primary,
            success, success_bg: success_container, success_fg: on_success_container,
            warning, warning_bg: warning_container, warning_fg: on_warning_container,
            danger: error, danger_bg: error_container, danger_fg: on_error_container,
            info: primary, info_bg: primary_container, info_fg: on_primary_container,
            surface, surface_container_lowest, surface_container_low, surface_container,
            surface_container_high, surface_container_highest, outline_variant, outline, scrim,
            on_surface, on_surface_variant, on_surface_muted, primary, on_primary, primary_hover,
            primary_container, on_primary_container, success_container, on_success_container,
            warning_container, on_warning_container, error, error_container, on_error_container,
        }
    }

    /// Return the Material 3 Dark theme palette with WCAG AA contrast ratios.
    pub const fn dark() -> Self {
        Self::from_m3(
            true, rgb(0x131314), rgb(0x0E0E0F), rgb(0x1B1C1E), rgb(0x202124), rgb(0x282A2D),
            rgb(0x33363A), rgb(0x444746), rgb(0x8E918F), Color32::from_black_alpha(133),
            rgb(0xE3E3E3), rgb(0xC4C7C5), rgb(0x9AA0A6), rgb(0xA8C7FA), rgb(0x062E6F),
            rgb(0xC2D7FC), rgb(0x004A77), rgb(0xC2E7FF), rgb(0x6DD58C), rgb(0x0F5223),
            rgb(0xC4EED0), rgb(0xFDD663), rgb(0x5C3800), rgb(0xFEEFC3), rgb(0xF2B8B5),
            rgb(0x8C1D18), rgb(0xF9DEDC), rgb(0x0B57D0),
        )
    }

    /// Return the Material 3 Light theme palette with WCAG AA contrast ratios.
    pub const fn light() -> Self {
        Self::from_m3(
            false, rgb(0xF8FAFD), rgb(0xFFFFFF), rgb(0xF0F4F9), rgb(0xE9EEF6), rgb(0xDDE3EA),
            rgb(0xD3DCE6), rgb(0xC4C7C5), rgb(0x747775), Color32::from_black_alpha(82),
            rgb(0x1F1F1F), rgb(0x444746), rgb(0x5E6368), rgb(0x0B57D0), rgb(0xFFFFFF),
            rgb(0x0842A0), rgb(0xD3E3FD), rgb(0x041E49), rgb(0x146C2E), rgb(0xC4EED0),
            rgb(0x072711), rgb(0x9A5B00), rgb(0xFEEFC3), rgb(0x3F2400), rgb(0xB3261E),
            rgb(0xF9DEDC), rgb(0x410E0B), rgb(0x0B57D0),
        )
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

/// Load native OS sans-serif (Regular + Medium) and monospace fonts when available.
pub fn configure_system_fonts(ctx: &egui::Context) {
    let loaded_id = egui::Id::new("pin_vault_system_fonts_loaded_frame");
    let pass_nr = ctx.cumulative_pass_nr();
    if ctx.data_mut(|d| {
        if d.get_temp::<u64>(loaded_id).is_some() {
            true
        } else {
            d.insert_temp(loaded_id, pass_nr);
            false
        }
    }) {
        return;
    }

    let mut fonts = egui::FontDefinitions::default();
    if let Some(bytes) = load_first_valid_font(system_sans_candidates()) {
        fonts.font_data.insert("pin_vault_system_sans".into(), Arc::new(egui::FontData::from_owned(bytes)));
        fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "pin_vault_system_sans".into());
    }
    let mut medium_chain = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    if let Some(bytes) = load_first_valid_font(system_medium_candidates()) {
        fonts.font_data.insert("pin_vault_system_medium".into(), Arc::new(egui::FontData::from_owned(bytes)));
        medium_chain.insert(0, "pin_vault_system_medium".into());
    }
    fonts.families.insert(FontFamily::Name(MEDIUM_FONT_FAMILY.into()), medium_chain);
    if let Some(bytes) = load_first_valid_font(system_mono_candidates()) {
        fonts.font_data.insert("pin_vault_system_mono".into(), Arc::new(egui::FontData::from_owned(bytes)));
        fonts.families.entry(FontFamily::Monospace).or_default().insert(0, "pin_vault_system_mono".into());
    }
    ctx.set_fonts(fonts);
}

fn load_first_valid_font(candidates: &[&str]) -> Option<Vec<u8>> {
    candidates.iter().find_map(|path| {
        let bytes = std::fs::read(path).ok()?;
        let valid = bytes.len() >= 4
            && matches!(&bytes[..4], [0x00, 0x01, 0x00, 0x00] | b"OTTO" | b"true" | b"ttcf");
        valid.then_some(bytes)
    })
}

fn system_sans_candidates() -> &'static [&'static str] {
    #[cfg(target_os = "macos")]
    { &["/System/Library/Fonts/SFNS.ttf", "/System/Library/Fonts/HelveticaNeue.ttc", "/System/Library/Fonts/Supplemental/Arial.ttf", "/System/Library/Fonts/SFNSText.ttf"] }
    #[cfg(target_os = "windows")]
    { &[r"C:\Windows\Fonts\segoeui.ttf", r"C:\Windows\Fonts\arial.ttf"] }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    { &["/usr/share/fonts/truetype/inter/Inter-Regular.ttf", "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf", "/usr/share/fonts/opentype/noto/NotoSans-Regular.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", "/usr/share/fonts/TTF/DejaVuSans.ttf"] }
}

fn system_medium_candidates() -> &'static [&'static str] {
    #[cfg(target_os = "macos")]
    { &["/System/Library/Fonts/Supplemental/Arial Bold.ttf", "/System/Library/Fonts/SFNS.ttf", "/System/Library/Fonts/HelveticaNeue.ttc"] }
    #[cfg(target_os = "windows")]
    { &[r"C:\Windows\Fonts\seguisb.ttf", r"C:\Windows\Fonts\segoeuib.ttf", r"C:\Windows\Fonts\arialbd.ttf"] }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    { &["/usr/share/fonts/truetype/inter/Inter-Medium.ttf", "/usr/share/fonts/truetype/inter/Inter-SemiBold.ttf", "/usr/share/fonts/truetype/noto/NotoSans-Medium.ttf", "/usr/share/fonts/truetype/noto/NotoSans-SemiBold.ttf", "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf", "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf"] }
}

fn system_mono_candidates() -> &'static [&'static str] {
    #[cfg(target_os = "macos")]
    { &["/System/Library/Fonts/SFNSMono.ttf", "/System/Library/Fonts/Menlo.ttc", "/System/Library/Fonts/Supplemental/Courier New.ttf"] }
    #[cfg(target_os = "windows")]
    { &[r"C:\Windows\Fonts\consola.ttf", r"C:\Windows\Fonts\CascadiaMono.ttf"] }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    { &["/usr/share/fonts/truetype/jetbrains-mono/JetBrainsMono-Regular.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf", "/usr/share/fonts/TTF/DejaVuSansMono.ttf"] }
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

    let radius = CornerRadius::same(RADIUS_LARGE);
    let control_radius = CornerRadius::same(RADIUS_PILL);

    let mut visuals = if palette.is_dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    visuals.dark_mode = palette.is_dark;
    visuals.override_text_color = Some(palette.text_primary);
    visuals.panel_fill = palette.bg_canvas;
    visuals.window_fill = palette.surface_container_high;
    visuals.extreme_bg_color = palette.bg_input;
    visuals.faint_bg_color = palette.surface_container_low;
    visuals.code_bg_color = palette.bg_elevated;
    visuals.window_corner_radius = radius;
    visuals.window_stroke = if palette.is_dark { Stroke::new(1.0_f32, palette.outline_variant) } else { Stroke::NONE };
    visuals.window_shadow = if palette.is_dark { Shadow::NONE } else { Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(30) } };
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
    visuals.widgets.inactive.bg_stroke = Stroke::NONE;
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, palette.text_primary);
    visuals.widgets.inactive.corner_radius = control_radius;

    visuals.widgets.hovered.bg_fill = palette.surface_container_high;
    visuals.widgets.hovered.weak_bg_fill = palette.surface_container_high;
    visuals.widgets.hovered.bg_stroke = Stroke::NONE;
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

    let loaded_frame = ctx.data(|d| {
        d.get_temp::<u64>(egui::Id::new("pin_vault_system_fonts_loaded_frame"))
            .unwrap_or(u64::MAX)
    });
    let use_medium = ctx.cumulative_pass_nr() > loaded_frame;
    let heading_font = if use_medium { font_medium(PAGE_TITLE_SIZE) } else { font_regular(PAGE_TITLE_SIZE) };
    let button_font = if use_medium { font_medium(BODY_SIZE) } else { font_regular(BODY_SIZE) };

    ctx.style_mut(|style| {
        style.visuals = visuals;
        style.spacing.item_spacing = egui::vec2(SPACE_SM, SPACE_SM);
        style.spacing.window_margin = Margin::same(CARD_PADDING as i8);
        style.spacing.button_padding = egui::vec2(10.0, 6.0);
        style.spacing.interact_size = egui::vec2(40.0, CONTROL_HEIGHT);

        style.text_styles.insert(TextStyle::Heading, heading_font);
        style.text_styles.insert(TextStyle::Body, font_regular(BODY_SIZE));
        style.text_styles.insert(TextStyle::Button, button_font);
        style.text_styles.insert(TextStyle::Small, font_regular(CAPTION_SIZE));
        style.text_styles.insert(TextStyle::Monospace, font_mono(MONO_SIZE));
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
