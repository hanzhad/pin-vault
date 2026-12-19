//! Zone A0: Tactile Vault design tokens, Light-mode elevation shadows, and bundled fonts.

use std::sync::{Arc, OnceLock};

use base64::Engine as _;
use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Shadow,
    Stroke, TextStyle, Visuals,
};

pub use crate::state::ThemePreference;

/// Medium 500 proportional font family name registered via `install_fonts`.
pub const MEDIUM_FONT_FAMILY: &str = "medium";

// Typography scale from DESIGN.md (logical points).
pub const HEADLINE_MD: f32 = 22.0;
pub const HEADLINE_SM: f32 = 18.0;
pub const TITLE_MD: f32 = 16.0;
pub const TITLE_SM: f32 = 14.0;
pub const BODY_MD: f32 = 14.0;
pub const BODY_SM: f32 = 12.0;
pub const LABEL_LG: f32 = 14.0;
pub const LABEL_MD: f32 = 12.0;
pub const LABEL_SM: f32 = 11.5;
pub const MONO_MD: f32 = 13.0;
pub const MONO_SM: f32 = 12.0;

// Spacing scale from DESIGN.md (logical points).
pub const SPACE_XS: f32 = 4.0;
pub const SPACE_SM: f32 = 8.0;
pub const SPACE_MD: f32 = 12.0;
pub const SPACE_LG: f32 = 16.0;
pub const SPACE_XL: f32 = 24.0;
pub const SPACE_SECTION: f32 = 32.0;
pub const PAGE_MARGIN: f32 = 24.0;

// Layout dimensions from DESIGN.md.
pub const LIST_MAX_WIDTH: f32 = 720.0;
pub const SETTINGS_MAX_WIDTH: f32 = 640.0;
pub const MODAL_MIN_WIDTH: f32 = 420.0;
pub const MODAL_DEFAULT_WIDTH: f32 = 560.0;
pub const MODAL_MAX_WIDTH: f32 = 580.0;
pub const CONTROL_HEIGHT: f32 = 36.0;
pub const CHIP_HEIGHT: f32 = 32.0;
pub const ICON_BTN_SIZE: f32 = 32.0;

// Corner radii from DESIGN.md.
pub const RADIUS_SM: u8 = 6;
pub const RADIUS_DEFAULT: u8 = 10;
pub const RADIUS_MD: u8 = 12;
pub const RADIUS_LG: u8 = 16;
pub const RADIUS_XL: u8 = 20;
pub const RADIUS_FULL: u8 = 255;

/// Return the Medium 500 proportional font family.
pub fn font_family_medium() -> FontFamily {
    FontFamily::Name(Arc::from(MEDIUM_FONT_FAMILY))
}

pub fn font_headline_md() -> FontId {
    FontId::new(HEADLINE_MD, font_family_medium())
}

pub fn font_headline_sm() -> FontId {
    FontId::new(HEADLINE_SM, font_family_medium())
}

pub fn font_title_md() -> FontId {
    FontId::new(TITLE_MD, font_family_medium())
}

pub fn font_title_sm() -> FontId {
    FontId::new(TITLE_SM, font_family_medium())
}

pub fn font_body_md() -> FontId {
    FontId::new(BODY_MD, FontFamily::Proportional)
}

pub fn font_body_sm() -> FontId {
    FontId::new(BODY_SM, FontFamily::Proportional)
}

pub fn font_label_lg() -> FontId {
    FontId::new(LABEL_LG, font_family_medium())
}

pub fn font_label_md() -> FontId {
    FontId::new(LABEL_MD, font_family_medium())
}

pub fn font_label_sm() -> FontId {
    FontId::new(LABEL_SM, font_family_medium())
}

pub fn font_mono_md() -> FontId {
    FontId::new(MONO_MD, FontFamily::Monospace)
}

pub fn font_mono_sm() -> FontId {
    FontId::new(MONO_SM, FontFamily::Monospace)
}

/// Canonical Tactile Vault semantic color tokens for Light and Dark modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub is_dark: bool,
    pub primary: Color32,
    pub on_primary: Color32,
    pub primary_container: Color32,
    pub on_primary_container: Color32,
    pub secondary: Color32,
    pub on_secondary: Color32,
    pub secondary_container: Color32,
    pub on_secondary_container: Color32,
    pub tertiary: Color32,
    pub on_tertiary: Color32,
    pub tertiary_container: Color32,
    pub on_tertiary_container: Color32,
    pub error: Color32,
    pub on_error: Color32,
    pub error_container: Color32,
    pub on_error_container: Color32,
    pub success: Color32,
    pub on_success: Color32,
    pub success_container: Color32,
    pub on_success_container: Color32,
    pub warning: Color32,
    pub on_warning: Color32,
    pub warning_container: Color32,
    pub on_warning_container: Color32,
    pub background: Color32,
    pub on_background: Color32,
    pub surface: Color32,
    pub surface_dim: Color32,
    pub surface_bright: Color32,
    pub surface_container_lowest: Color32,
    pub surface_container_low: Color32,
    pub surface_container: Color32,
    pub surface_container_high: Color32,
    pub surface_container_highest: Color32,
    pub on_surface: Color32,
    pub surface_variant: Color32,
    pub on_surface_variant: Color32,
    pub outline: Color32,
    pub outline_variant: Color32,
    pub inverse_surface: Color32,
    pub inverse_on_surface: Color32,
    pub inverse_primary: Color32,
    pub scrim: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb(
        ((hex >> 16) & 0xFF) as u8,
        ((hex >> 8) & 0xFF) as u8,
        (hex & 0xFF) as u8,
    )
}

impl Palette {
    /// Return the canonical Tactile Vault Light palette from DESIGN.md.
    pub const fn light() -> Self {
        Self {
            is_dark: false,
            primary: rgb(0x004E5E),
            on_primary: rgb(0xFFFFFF),
            primary_container: rgb(0x0F5C6E),
            on_primary_container: rgb(0xE0F5FA),
            secondary: rgb(0x4B626A),
            on_secondary: rgb(0xFFFFFF),
            secondary_container: rgb(0xD6E8EF),
            on_secondary_container: rgb(0x1D343B),
            tertiary: rgb(0x5C3305),
            on_tertiary: rgb(0xFFFFFF),
            tertiary_container: rgb(0xFFDCC1),
            on_tertiary_container: rgb(0x2E1500),
            error: rgb(0xBA1A1A),
            on_error: rgb(0xFFFFFF),
            error_container: rgb(0xFFDAD6),
            on_error_container: rgb(0x690005),
            success: rgb(0x046C44),
            on_success: rgb(0xFFFFFF),
            success_container: rgb(0xD3F4E2),
            on_success_container: rgb(0x002111),
            warning: rgb(0x9B4500),
            on_warning: rgb(0xFFFFFF),
            warning_container: rgb(0xFFDBCA),
            on_warning_container: rgb(0x331200),
            background: rgb(0xF2F6F9),
            on_background: rgb(0x111D24),
            surface: rgb(0xF2F6F9),
            surface_dim: rgb(0xD5E0E8),
            surface_bright: rgb(0xFFFFFF),
            surface_container_lowest: rgb(0xFFFFFF),
            surface_container_low: rgb(0xEAF1F6),
            surface_container: rgb(0xE2EBF2),
            surface_container_high: rgb(0xDAE4EC),
            surface_container_highest: rgb(0xD1DCE5),
            on_surface: rgb(0x111D24),
            surface_variant: rgb(0xDCE5EC),
            on_surface_variant: rgb(0x495761),
            outline: rgb(0x6E7B85),
            outline_variant: rgb(0xC3D0D9),
            inverse_surface: rgb(0x1A2730),
            inverse_on_surface: rgb(0xE6F2FD),
            inverse_primary: rgb(0x90D0E5),
            scrim: rgb(0x111D24),
        }
    }

    /// Return the canonical Tactile Vault Dark palette from DESIGN.md.
    pub const fn dark() -> Self {
        Self {
            is_dark: true,
            primary: rgb(0x90D0E5),
            on_primary: rgb(0x003642),
            primary_container: rgb(0x0F5C6E),
            on_primary_container: rgb(0xE0F5FA),
            secondary: rgb(0xB2CAD3),
            on_secondary: rgb(0x1D343B),
            secondary_container: rgb(0x344A52),
            on_secondary_container: rgb(0xCEE7F0),
            tertiary: rgb(0xE0C474),
            on_tertiary: rgb(0x3C2F00),
            tertiary_container: rgb(0x574500),
            on_tertiary_container: rgb(0xFDE08D),
            error: rgb(0xFFB4AB),
            on_error: rgb(0x690005),
            error_container: rgb(0x93000A),
            on_error_container: rgb(0xFFDAD6),
            success: rgb(0x75DAA2),
            on_success: rgb(0x003921),
            success_container: rgb(0x005232),
            on_success_container: rgb(0x9DF5C1),
            warning: rgb(0xFFB68E),
            on_warning: rgb(0x532200),
            warning_container: rgb(0x763300),
            on_warning_container: rgb(0xFFDBCA),
            background: rgb(0x0B151C),
            on_background: rgb(0xD8E4EE),
            surface: rgb(0x0B151C),
            surface_dim: rgb(0x060F15),
            surface_bright: rgb(0x283741),
            surface_container_lowest: rgb(0x060F15),
            surface_container_low: rgb(0x111D24),
            surface_container: rgb(0x16232B),
            surface_container_high: rgb(0x1E2D36),
            surface_container_highest: rgb(0x283741),
            on_surface: rgb(0xD8E4EE),
            surface_variant: rgb(0x1E2D36),
            on_surface_variant: rgb(0x9FB0BC),
            outline: rgb(0x7D8E9A),
            outline_variant: rgb(0x2C3B45),
            inverse_surface: rgb(0xD8E4EE),
            inverse_on_surface: rgb(0x1A2730),
            inverse_primary: rgb(0x004E5E),
            scrim: rgb(0x000000),
        }
    }

    /// Resolve a `Palette` from user preference and OS dark-mode flag.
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

    /// Translucent full-window modal backdrop scrim color.
    pub fn scrim_backdrop(&self) -> Color32 {
        if self.is_dark {
            Color32::from_rgba_unmultiplied(0, 0, 0, 128)
        } else {
            Color32::from_rgba_unmultiplied(17, 29, 36, 51)
        }
    }

    /// Soft elevation shadow for primary cards on tinted Light canvases.
    pub fn card_shadow(&self) -> Shadow {
        if self.is_dark {
            Shadow::NONE
        } else {
            Shadow {
                offset: [0, 4],
                blur: 16,
                spread: 0,
                color: Color32::from_rgba_unmultiplied(17, 29, 36, 26),
            }
        }
    }

    /// Deep soft elevation shadow for centered floating `ModalSheet` surfaces.
    pub fn modal_shadow(&self) -> Shadow {
        if self.is_dark {
            Shadow {
                offset: [0, 16],
                blur: 40,
                spread: 0,
                color: Color32::from_rgba_unmultiplied(0, 0, 0, 140),
            }
        } else {
            Shadow {
                offset: [0, 16],
                blur: 40,
                spread: 0,
                color: Color32::from_rgba_unmultiplied(17, 29, 36, 61),
            }
        }
    }

    /// Floating shadow for transient bottom `Snackbar` notifications.
    pub fn snackbar_shadow(&self) -> Shadow {
        if self.is_dark {
            Shadow {
                offset: [0, 8],
                blur: 24,
                spread: 0,
                color: Color32::from_rgba_unmultiplied(0, 0, 0, 140),
            }
        } else {
            Shadow {
                offset: [0, 8],
                blur: 24,
                spread: 0,
                color: Color32::from_rgba_unmultiplied(17, 29, 36, 82),
            }
        }
    }
}

struct DecodedFonts {
    regular: Vec<u8>,
    medium: Vec<u8>,
    mono: Vec<u8>,
}

fn decode_b64_font(raw: &str) -> Vec<u8> {
    let compact: String = raw.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    base64::engine::general_purpose::STANDARD
        .decode(compact)
        .expect("bundled OFL font base64 must decode")
}

fn bundled_fonts() -> &'static DecodedFonts {
    static FONTS: OnceLock<DecodedFonts> = OnceLock::new();
    FONTS.get_or_init(|| DecodedFonts {
        regular: decode_b64_font(include_str!(
            "../../assets/fonts/IBMPlexSans-Regular.ttf.b64"
        )),
        medium: decode_b64_font(include_str!(
            "../../assets/fonts/IBMPlexSans-Medium.ttf.b64"
        )),
        mono: decode_b64_font(include_str!(
            "../../assets/fonts/IBMPlexMono-Regular.ttf.b64"
        )),
    })
}

/// Register bundled Regular 400, Medium 500, and Monospace 400 TTF fonts with `egui`.
pub fn install_fonts(ctx: &egui::Context) {
    let decoded = bundled_fonts();
    let mut defs = FontDefinitions::default();

    defs.font_data.insert(
        "plex_regular".to_owned(),
        Arc::new(FontData::from_owned(decoded.regular.clone())),
    );
    defs.font_data.insert(
        "plex_medium".to_owned(),
        Arc::new(FontData::from_owned(decoded.medium.clone())),
    );
    defs.font_data.insert(
        "plex_mono".to_owned(),
        Arc::new(FontData::from_owned(decoded.mono.clone())),
    );

    if let Some(prop) = defs.families.get_mut(&FontFamily::Proportional) {
        prop.insert(0, "plex_regular".to_owned());
    }
    defs.families.insert(
        font_family_medium(),
        vec!["plex_medium".to_owned(), "plex_regular".to_owned()],
    );
    if let Some(mono) = defs.families.get_mut(&FontFamily::Monospace) {
        mono.insert(0, "plex_mono".to_owned());
    }

    ctx.set_fonts(defs);
    ctx.data_mut(|data| {
        data.insert_temp(egui::Id::new("pin_vault_kit_fonts_installed"), true);
    });
}

/// Install bundled fonts once per `egui::Context`.
pub fn ensure_fonts_installed(ctx: &egui::Context) {
    let installed = ctx.data(|data| {
        data.get_temp::<bool>(egui::Id::new("pin_vault_kit_fonts_installed"))
            .unwrap_or(false)
    });
    if !installed {
        install_fonts(ctx);
    }
}

/// Apply Tactile Vault tokens, borderless tonal visuals, and bundled fonts to `ctx`.
pub fn apply_kit_theme(ctx: &egui::Context, pref: ThemePreference) -> Palette {
    ensure_fonts_installed(ctx);

    let initial_system_dark_id = egui::Id::new("pin_vault_kit_initial_system_dark");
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
    let p = Palette::resolve(pref, system_dark);

    let mut visuals = if p.is_dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    let control_radius = CornerRadius::same(RADIUS_DEFAULT);
    visuals.dark_mode = p.is_dark;
    visuals.override_text_color = Some(p.on_surface);
    visuals.panel_fill = p.surface;
    visuals.window_fill = p.surface_container_lowest;
    visuals.extreme_bg_color = p.surface_container_high;
    visuals.faint_bg_color = p.surface_container_low;
    visuals.code_bg_color = p.surface_container_high;
    visuals.window_corner_radius = CornerRadius::same(RADIUS_LG);
    visuals.window_stroke = Stroke::NONE;
    visuals.window_shadow = p.modal_shadow();
    visuals.menu_corner_radius = CornerRadius::same(RADIUS_MD);
    visuals.hyperlink_color = p.primary;
    visuals.warn_fg_color = p.warning;
    visuals.error_fg_color = p.error;

    visuals.selection.bg_fill = p.primary;
    visuals.selection.stroke = Stroke::new(1.0_f32, p.on_primary);

    visuals.widgets.noninteractive.bg_fill = p.surface_container_lowest;
    visuals.widgets.noninteractive.weak_bg_fill = p.surface_container_low;
    visuals.widgets.noninteractive.bg_stroke = Stroke::NONE;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.on_surface_variant);
    visuals.widgets.noninteractive.corner_radius = control_radius;

    visuals.widgets.inactive.bg_fill = p.surface_container_high;
    visuals.widgets.inactive.weak_bg_fill = p.surface_container_high;
    visuals.widgets.inactive.bg_stroke = Stroke::NONE;
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.on_surface);
    visuals.widgets.inactive.corner_radius = control_radius;

    visuals.widgets.hovered.bg_fill = p.surface_container_highest;
    visuals.widgets.hovered.weak_bg_fill = p.surface_container_highest;
    visuals.widgets.hovered.bg_stroke = Stroke::NONE;
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.5_f32, p.on_surface);
    visuals.widgets.hovered.corner_radius = control_radius;

    visuals.widgets.active.bg_fill = p.primary;
    visuals.widgets.active.weak_bg_fill = p.primary;
    visuals.widgets.active.bg_stroke = Stroke::new(2.0_f32, p.primary);
    visuals.widgets.active.fg_stroke = Stroke::new(1.5_f32, p.on_primary);
    visuals.widgets.active.corner_radius = control_radius;

    visuals.widgets.open.bg_fill = p.surface_container_high;
    visuals.widgets.open.weak_bg_fill = p.surface_container_high;
    visuals.widgets.open.bg_stroke = Stroke::NONE;
    visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, p.on_surface);
    visuals.widgets.open.corner_radius = control_radius;

    ctx.style_mut(|style| {
        style.visuals = visuals;
        style.spacing.item_spacing = egui::vec2(SPACE_SM, SPACE_SM);
        style.spacing.window_margin = Margin::same(SPACE_LG as i8);
        style.spacing.button_padding = egui::vec2(14.0, 8.0);
        style.spacing.interact_size = egui::vec2(40.0, CONTROL_HEIGHT);

        style
            .text_styles
            .insert(TextStyle::Heading, font_headline_sm());
        style.text_styles.insert(TextStyle::Body, font_body_md());
        style.text_styles.insert(TextStyle::Button, font_label_lg());
        style.text_styles.insert(TextStyle::Small, font_body_sm());
        style
            .text_styles
            .insert(TextStyle::Monospace, font_mono_md());
    });

    p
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

    fn assert_ratio(label: &str, fg: Color32, bg: Color32, min_ratio: f32) {
        let ratio = contrast_ratio(fg, bg);
        assert!(
            ratio >= min_ratio,
            "{label} contrast {ratio:.2}:1 is below {min_ratio:.2}:1 ({fg:?} on {bg:?})"
        );
    }

    fn verify_palette(name: &str, p: Palette) {
        let surfaces = [
            ("surface", p.surface),
            ("surface_container_lowest", p.surface_container_lowest),
            ("surface_container_low", p.surface_container_low),
            ("surface_container", p.surface_container),
            ("surface_container_high", p.surface_container_high),
            ("surface_container_highest", p.surface_container_highest),
        ];

        for (sname, bg) in surfaces {
            assert_ratio(&format!("{name}: on_surface on {sname}"), p.on_surface, bg, 4.5);
            assert_ratio(
                &format!("{name}: on_surface_variant on {sname}"),
                p.on_surface_variant,
                bg,
                4.5,
            );
            assert_ratio(&format!("{name}: primary stroke on {sname}"), p.primary, bg, 3.0);
            assert_ratio(&format!("{name}: error stroke on {sname}"), p.error, bg, 3.0);
        }

        assert_ratio(&format!("{name}: on_primary on primary"), p.on_primary, p.primary, 4.5);
        assert_ratio(
            &format!("{name}: on_primary_container on primary_container"),
            p.on_primary_container,
            p.primary_container,
            4.5,
        );
        assert_ratio(
            &format!("{name}: on_secondary on secondary"),
            p.on_secondary,
            p.secondary,
            4.5,
        );
        assert_ratio(
            &format!("{name}: on_secondary_container on secondary_container"),
            p.on_secondary_container,
            p.secondary_container,
            4.5,
        );
        assert_ratio(
            &format!("{name}: on_tertiary_container on tertiary_container"),
            p.on_tertiary_container,
            p.tertiary_container,
            4.5,
        );
        assert_ratio(&format!("{name}: on_error on error"), p.on_error, p.error, 4.5);
        assert_ratio(
            &format!("{name}: on_error_container on error_container"),
            p.on_error_container,
            p.error_container,
            4.5,
        );
        assert_ratio(&format!("{name}: on_success on success"), p.on_success, p.success, 4.5);
        assert_ratio(
            &format!("{name}: on_success_container on success_container"),
            p.on_success_container,
            p.success_container,
            4.5,
        );
        assert_ratio(&format!("{name}: on_warning on warning"), p.on_warning, p.warning, 4.5);
        assert_ratio(
            &format!("{name}: on_warning_container on warning_container"),
            p.on_warning_container,
            p.warning_container,
            4.5,
        );
        assert_ratio(
            &format!("{name}: inverse_on_surface on inverse_surface"),
            p.inverse_on_surface,
            p.inverse_surface,
            4.5,
        );

        // Filled inputs surface separation >= 1.25:1.
        assert_ratio(
            &format!("{name}: surface_container_highest on surface"),
            p.surface_container_highest,
            p.surface,
            1.25,
        );
        assert_ratio(
            &format!("{name}: surface_container_high on surface_container_lowest"),
            p.surface_container_high,
            p.surface_container_lowest,
            1.25,
        );
    }

    #[test]
    fn tactile_vault_palettes_meet_wcag_aa_and_surface_separation() {
        verify_palette("light", Palette::light());
        verify_palette("dark", Palette::dark());
    }

    #[test]
    fn light_mode_cards_and_overlays_carry_soft_elevation_shadows() {
        let light = Palette::light();
        assert_ne!(light.card_shadow(), Shadow::NONE);
        assert_ne!(light.modal_shadow(), Shadow::NONE);
        assert_ne!(light.snackbar_shadow(), Shadow::NONE);

        let dark = Palette::dark();
        assert_eq!(dark.card_shadow(), Shadow::NONE);
        assert_ne!(dark.modal_shadow(), Shadow::NONE);
    }

    #[test]
    fn bundled_fonts_cover_latin_and_cyrillic_without_tofu() {
        let ctx = egui::Context::default();
        let _ = apply_kit_theme(&ctx, ThemePreference::Light);
        let _ = ctx.run(egui::RawInput::default(), |_ctx| {});

        let sample = "PinVault 0123456789 ABCDEFGHIJKLMNOPQRSTUVWXYZ abcdefghijklmnopqrstuvwxyz \
                      АБВГДЕЁЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЫЬЭЮЯ абвгдеёжзийклмнопрстуфхцчшщъыьэюя \
                      Настройки Хранилище Пароль — · •";

        let families = [
            ("regular-400", "plex_regular", FontId::new(14.0, FontFamily::Proportional)),
            ("medium-500", "plex_medium", FontId::new(14.0, font_family_medium())),
            ("mono-400", "plex_mono", FontId::new(13.0, FontFamily::Monospace)),
        ];

        ctx.fonts(|fonts| {
            let mut locked = fonts.lock();
            for (name, expected_font, font_id) in &families {
                let font = locked.fonts.font(font_id);
                for ch in sample.chars().filter(|c| !c.is_whitespace()) {
                    assert!(
                        font.has_glyph(ch),
                        "font `{name}` produced .notdef (glyph_id == 0) for {ch:?} (U+{:04X})",
                        ch as u32
                    );
                    let providers = font.characters().get(&ch);
                    assert!(
                        providers.is_some_and(|list| list.iter().any(|p| p == expected_font)),
                        "font `{name}` did not resolve {ch:?} from bundled `{expected_font}` (got {providers:?})"
                    );
                }
            }
        });
    }

    #[test]
    fn apply_kit_theme_does_not_latch_system_theme() {
        let ctx = egui::Context::default();
        let mut results = Vec::new();
        for pref in [
            ThemePreference::System,
            ThemePreference::Light,
            ThemePreference::System,
        ] {
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                results.push(apply_kit_theme(ctx, pref).is_dark);
            });
        }
        assert_eq!(results, vec![true, false, true]);
    }
}
