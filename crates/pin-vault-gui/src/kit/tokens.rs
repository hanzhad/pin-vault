//! Zone A0: Option C (Calm Local Vault) design tokens, elevation shadows, and bundled fonts.

use std::sync::{Arc, OnceLock};

use base64::Engine as _;
use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Shadow,
    Stroke, TextStyle, Visuals,
};

pub use crate::state::ThemePreference;

/// Medium 500 proportional font family name registered via `install_fonts`.
pub const MEDIUM_FONT_FAMILY: &str = "medium";

// Typography scale from Option C DESIGN.md (logical points).
pub const HEADLINE_LG: f32 = 24.0;
pub const HEADLINE_MD: f32 = 20.0;
pub const HEADLINE_SM: f32 = 17.0;
pub const TITLE_MD: f32 = 15.0;
pub const TITLE_SM: f32 = 14.0;
pub const BODY_LG: f32 = 15.0;
pub const BODY_MD: f32 = 14.0;
pub const BODY_SM: f32 = 13.0;
pub const LABEL_LG: f32 = 14.0;
pub const LABEL_MD: f32 = 12.0;
pub const LABEL_SM: f32 = 12.0;
pub const MONO_MD: f32 = 13.0;
pub const MONO_SM: f32 = 12.0;

// Spacing scale from Option C DESIGN.md (logical points).
pub const SPACE_XS: f32 = 4.0;
pub const SPACE_SM: f32 = 8.0;
pub const SPACE_COMPACT: f32 = 12.0;
pub const SPACE_MD: f32 = 16.0;
pub const SPACE_LG: f32 = 24.0;
pub const SPACE_XL: f32 = 32.0;
pub const SPACE_SECTION: f32 = 40.0;
pub const PAGE_MARGIN: f32 = 32.0;

// Layout dimensions from Option C DESIGN.md and HTML screens.
pub const MASTER_LIST_WIDTH: f32 = 340.0;
pub const DETAIL_CARD_MAX_WIDTH: f32 = 672.0;
pub const EMPTY_CARD_MAX_WIDTH: f32 = 448.0;
pub const SHEET_MAX_WIDTH: f32 = 512.0;
pub const EDITOR_SHEET_MAX_WIDTH: f32 = 760.0;
pub const COMPANION_WINDOW_WIDTH: f32 = 420.0;
pub const COMPANION_WINDOW_MIN_HEIGHT: f32 = 260.0;
pub const LIST_MAX_WIDTH: f32 = 720.0;
pub const SETTINGS_MAX_WIDTH: f32 = 640.0;
pub const MODAL_MIN_WIDTH: f32 = 420.0;
pub const MODAL_DEFAULT_WIDTH: f32 = 512.0;
pub const MODAL_MAX_WIDTH: f32 = 820.0;
pub const CONTROL_HEIGHT: f32 = 36.0;
pub const CHIP_HEIGHT: f32 = 28.0;
pub const ICON_BTN_SIZE: f32 = 32.0;

// Corner radii from Option C DESIGN.md.
pub const RADIUS_SM: u8 = 6;
pub const RADIUS_DEFAULT: u8 = 8;
pub const RADIUS_MD: u8 = 12;
pub const RADIUS_LG: u8 = 16;
pub const RADIUS_XL: u8 = 20;
pub const RADIUS_FULL: u8 = 255;

/// Return the Medium 500 proportional font family.
pub fn font_family_medium() -> FontFamily {
    FontFamily::Name(Arc::from(MEDIUM_FONT_FAMILY))
}

pub fn font_headline_lg() -> FontId {
    FontId::new(HEADLINE_LG, font_family_medium())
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

pub fn font_body_lg() -> FontId {
    FontId::new(BODY_LG, FontFamily::Proportional)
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

/// Canonical Option C semantic color tokens for Light and Dark modes.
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
    /// Return the canonical Option C Calm Local Vault Light palette from DESIGN.md.
    pub const fn light() -> Self {
        Self {
            is_dark: false,
            primary: rgb(0x233B53),
            on_primary: rgb(0xFFFFFF),
            primary_container: rgb(0xD8E4F2),
            on_primary_container: rgb(0x182D42),
            secondary: rgb(0x575F6A),
            on_secondary: rgb(0xFFFFFF),
            secondary_container: rgb(0xE4E8F0),
            on_secondary_container: rgb(0x2D343E),
            tertiary: rgb(0x4C340F),
            on_tertiary: rgb(0xFFFFFF),
            tertiary_container: rgb(0xF5E8D5),
            on_tertiary_container: rgb(0x3B270A),
            error: rgb(0xBA1A1A),
            on_error: rgb(0xFFFFFF),
            error_container: rgb(0xFFDAD6),
            on_error_container: rgb(0x93000A),
            success: rgb(0x1E6B43),
            on_success: rgb(0xFFFFFF),
            success_container: rgb(0xDCF2E4),
            on_success_container: rgb(0x134B2E),
            warning: rgb(0x9B4500),
            on_warning: rgb(0xFFFFFF),
            warning_container: rgb(0xFFDBCA),
            on_warning_container: rgb(0x331200),
            background: rgb(0xFAF9FB),
            on_background: rgb(0x1B1C1D),
            surface: rgb(0xFAF9FB),
            surface_dim: rgb(0xDBD9DC),
            surface_bright: rgb(0xFFFFFF),
            surface_container_lowest: rgb(0xFFFFFF),
            surface_container_low: rgb(0xF4F3F6),
            surface_container: rgb(0xECEBF0),
            surface_container_high: rgb(0xE4E3E8),
            surface_container_highest: rgb(0xDDDCE1),
            on_surface: rgb(0x1B1C1D),
            surface_variant: rgb(0xE0E2EA),
            on_surface_variant: rgb(0x4F545C),
            outline: rgb(0x74777D),
            outline_variant: rgb(0xD3D5DC),
            inverse_surface: rgb(0x1B1C1D),
            inverse_on_surface: rgb(0xF4F3F6),
            inverse_primary: rgb(0xA6C8E8),
            scrim: rgb(0x1B1C1D),
        }
    }

    /// Return the canonical Option C Calm Local Vault Dark palette using tonal steps.
    pub const fn dark() -> Self {
        Self {
            is_dark: true,
            primary: rgb(0x9CC2E6),
            on_primary: rgb(0x0F2438),
            primary_container: rgb(0x233B53),
            on_primary_container: rgb(0xD8E4F2),
            secondary: rgb(0xB8C0CC),
            on_secondary: rgb(0x232931),
            secondary_container: rgb(0x323842),
            on_secondary_container: rgb(0xE4E8F0),
            tertiary: rgb(0xE2C49A),
            on_tertiary: rgb(0x3B270A),
            tertiary_container: rgb(0x4C340F),
            on_tertiary_container: rgb(0xF5E8D5),
            error: rgb(0xFFB4AB),
            on_error: rgb(0x690005),
            error_container: rgb(0x93000A),
            on_error_container: rgb(0xFFDAD6),
            success: rgb(0x7AD3A3),
            on_success: rgb(0x093620),
            success_container: rgb(0x164F31),
            on_success_container: rgb(0xDCF2E4),
            warning: rgb(0xFFB68E),
            on_warning: rgb(0x532200),
            warning_container: rgb(0x763300),
            on_warning_container: rgb(0xFFDBCA),
            background: rgb(0x121316),
            on_background: rgb(0xEAEBEF),
            surface: rgb(0x121316),
            surface_dim: rgb(0x0D0E10),
            surface_bright: rgb(0x343840),
            surface_container_lowest: rgb(0x0E0F12),
            surface_container_low: rgb(0x181A1E),
            surface_container: rgb(0x202227),
            surface_container_high: rgb(0x2A2D33),
            surface_container_highest: rgb(0x343840),
            on_surface: rgb(0xEAEBEF),
            surface_variant: rgb(0x2A2D33),
            on_surface_variant: rgb(0xADB2BC),
            outline: rgb(0x848994),
            outline_variant: rgb(0x3A3E47),
            inverse_surface: rgb(0xEAEBEF),
            inverse_on_surface: rgb(0x1B1C1D),
            inverse_primary: rgb(0x233B53),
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

    /// Background fill for the left borderless master list column.
    pub const fn master_list_fill(&self) -> Color32 {
        self.surface_container_low
    }

    /// Elevated surface fill for the detail focus card and primary cards.
    pub const fn focus_card_fill(&self) -> Color32 {
        if self.is_dark {
            self.surface_container
        } else {
            self.surface_container_lowest
        }
    }

    /// Elevated surface fill for selected rows, active segment thumbs, and floating sheets.
    pub const fn elevated_surface_fill(&self) -> Color32 {
        if self.is_dark {
            self.surface_container_high
        } else {
            self.surface_container_lowest
        }
    }

    /// Tonal fill for inset fields, secret boxes, and disclosure rows inside elevated cards.
    pub const fn field_fill(&self) -> Color32 {
        if self.is_dark {
            self.surface_container_high
        } else {
            self.surface_container_low
        }
    }

    pub const fn disclosure_card_fill(&self) -> Color32 { self.surface_container_low }
    pub const fn nested_card_fill(&self) -> Color32 { if self.is_dark { self.surface_container_high } else { self.surface_container_lowest } }
    pub const fn input_fill(&self) -> Color32 { self.surface_container_lowest }
    pub fn subtle_border_stroke(&self) -> Stroke { Stroke::new(1.0_f32, self.outline_variant) }
    pub fn input_hover_stroke(&self) -> Stroke { Stroke::new(1.0_f32, self.outline) }
    pub const fn segmented_track_fill(&self) -> Color32 { if self.is_dark { self.surface } else { self.surface_container } }
    pub const fn segmented_thumb_fill(&self) -> Color32 { if self.is_dark { self.surface_container_highest } else { self.surface_container_lowest } }
    pub const fn locked_overlay_fill(&self) -> Color32 { if self.is_dark { self.surface_container } else { self.surface_container_high } }
    pub const fn locked_overlay_hover_fill(&self) -> Color32 { if self.is_dark { self.surface_container_high } else { self.surface_container_highest } }

    /// Surface fill for the sidebar search input.
    pub const fn search_fill(&self) -> Color32 {
        if self.is_dark {
            self.surface_container_high
        } else {
            self.surface_container_lowest
        }
    }

    /// Translucent full-window modal backdrop scrim (`bg-scrim/20` in Light).
    pub fn scrim_backdrop(&self) -> Color32 {
        if self.is_dark {
            Color32::from_rgba_unmultiplied(0, 0, 0, 128)
        } else {
            Color32::from_rgba_unmultiplied(27, 28, 29, 51)
        }
    }

    /// Soft ambient elevation shadow for primary cards in Light mode (`0 8px 32px rgba(27,28,29,0.05)`).
    pub fn card_shadow(&self) -> Shadow {
        if self.is_dark {
            Shadow::NONE
        } else {
            Shadow {
                offset: [0, 8],
                blur: 32,
                spread: 0,
                color: Color32::from_rgba_unmultiplied(27, 28, 29, 15),
            }
        }
    }

    /// Subtle elevation shadow for selected master-list rows in Light mode (`0 2px 10px rgba(27,28,29,0.05)`).
    pub fn selected_row_shadow(&self) -> Shadow {
        if self.is_dark {
            Shadow::NONE
        } else {
            Shadow {
                offset: [0, 2],
                blur: 10,
                spread: 0,
                color: Color32::from_rgba_unmultiplied(27, 28, 29, 13),
            }
        }
    }

    /// Whisper-soft shadow for sidebar search input and quiet elevated buttons in Light mode.
    pub fn control_shadow(&self) -> Shadow {
        if self.is_dark {
            Shadow::NONE
        } else {
            Shadow {
                offset: [0, 1],
                blur: 4,
                spread: 0,
                color: Color32::from_rgba_unmultiplied(27, 28, 29, 10),
            }
        }
    }

    /// Deep diffused elevation shadow for centered floating sheets (`0 20px 56px rgba(27,28,29,0.16)`).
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
                offset: [0, 20],
                blur: 56,
                spread: 0,
                color: Color32::from_rgba_unmultiplied(27, 28, 29, 41),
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
                offset: [0, 12],
                blur: 32,
                spread: 0,
                color: Color32::from_rgba_unmultiplied(27, 28, 29, 36),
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

/// Register bundled IBM Plex Sans 400/500 and IBM Plex Mono 400 TTF fonts with `egui`.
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

/// Apply Option C tokens, borderless tonal visuals, and bundled fonts to `ctx`.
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
    visuals.window_fill = p.focus_card_fill();
    visuals.extreme_bg_color = p.field_fill();
    visuals.faint_bg_color = p.surface_container_low;
    visuals.code_bg_color = p.field_fill();
    visuals.window_corner_radius = CornerRadius::same(RADIUS_XL);
    visuals.window_stroke = Stroke::NONE;
    visuals.window_shadow = p.modal_shadow();
    visuals.menu_corner_radius = CornerRadius::same(RADIUS_MD);
    visuals.hyperlink_color = p.primary;
    visuals.warn_fg_color = p.warning;
    visuals.error_fg_color = p.error;

    visuals.selection.bg_fill = p.primary;
    visuals.selection.stroke = Stroke::new(1.0_f32, p.on_primary);

    visuals.widgets.noninteractive.bg_fill = p.focus_card_fill();
    visuals.widgets.noninteractive.weak_bg_fill = p.surface_container_low;
    visuals.widgets.noninteractive.bg_stroke = Stroke::NONE;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.on_surface_variant);
    visuals.widgets.noninteractive.corner_radius = control_radius;

    visuals.widgets.inactive.bg_fill = p.field_fill();
    visuals.widgets.inactive.weak_bg_fill = p.field_fill();
    visuals.widgets.inactive.bg_stroke = Stroke::NONE;
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.on_surface);
    visuals.widgets.inactive.corner_radius = control_radius;

    let hover_bg = if p.is_dark {
        p.surface_container_high
    } else {
        p.surface_container
    };
    visuals.widgets.hovered.bg_fill = hover_bg;
    visuals.widgets.hovered.weak_bg_fill = hover_bg;
    visuals.widgets.hovered.bg_stroke = Stroke::NONE;
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.5_f32, p.on_surface);
    visuals.widgets.hovered.corner_radius = control_radius;

    visuals.widgets.active.bg_fill = p.primary;
    visuals.widgets.active.weak_bg_fill = p.primary;
    visuals.widgets.active.bg_stroke = Stroke::new(2.0_f32, p.primary);
    visuals.widgets.active.fg_stroke = Stroke::new(1.5_f32, p.on_primary);
    visuals.widgets.active.corner_radius = control_radius;

    visuals.widgets.open.bg_fill = p.surface_container;
    visuals.widgets.open.weak_bg_fill = p.surface_container;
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
        assert_ne!(light.selected_row_shadow(), Shadow::NONE);
        assert_ne!(light.control_shadow(), Shadow::NONE);
        assert_ne!(light.modal_shadow(), Shadow::NONE);
        assert_ne!(light.snackbar_shadow(), Shadow::NONE);

        let dark = Palette::dark();
        assert_eq!(dark.card_shadow(), Shadow::NONE);
        assert_eq!(dark.selected_row_shadow(), Shadow::NONE);
        assert_eq!(dark.control_shadow(), Shadow::NONE);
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
