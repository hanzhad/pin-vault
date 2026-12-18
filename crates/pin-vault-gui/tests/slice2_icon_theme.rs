use std::fs;
use std::path::PathBuf;

use eframe::egui::{self, Color32, CornerRadius, Shadow, Stroke};
use pin_vault_gui::icon::{draw_brand_emblem, encode_ico_bytes, render_rgba_icon, APP_ICON_SIZE};
use pin_vault_gui::theme::{
    apply_theme, contrast_ratio, ThemePalette, ThemePreference, RADIUS_CHIP, RADIUS_LARGE,
    RADIUS_MEDIUM, RADIUS_PILL, RADIUS_SMALL, SPACE_1, SPACE_2, SPACE_3, SPACE_4, SPACE_6, SPACE_8,
};

fn pixel_at(rgba: &[u8], size: usize, x: usize, y: usize) -> [u8; 4] {
    let idx = (y * size + x) * 4;
    [rgba[idx], rgba[idx + 1], rgba[idx + 2], rgba[idx + 3]]
}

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
fn svg_asset_matches_option_b_pin_grid_vault() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let svg_path = manifest_dir.join("../../assets/pin-vault.svg");
    let raw = fs::read(&svg_path).expect("assets/pin-vault.svg should exist");
    assert!(!raw.starts_with(&[0xEF, 0xBB, 0xBF]), "SVG must not have BOM");
    let svg = String::from_utf8(raw).expect("SVG must be valid UTF-8");
    assert!(!svg.contains('\r'), "SVG must use LF line endings");
    assert!(svg.contains(r#"viewBox="0 0 64 64""#));
    assert!(svg.contains(r#"rx="16""#));
    assert!(svg.contains(r##"fill="#0B57D0""##));
    assert!(svg.contains(r##"cx="22.5" cy="22.5" r="6.5" fill="#FFFFFF""##));
    assert!(svg.contains(r##"cx="41.5" cy="22.5" r="6.5" fill="#FFFFFF""##));
    assert!(svg.contains(r##"cx="22.5" cy="41.5" r="6.5" fill="#FFFFFF""##));
    assert!(svg.contains(r##"cx="41.5" cy="41.5" r="6.5" fill="#A8C7FA""##));
}

#[test]
fn option_b_icon_rasterization_and_multisize_ico_match_spec() {
    let rgba = render_rgba_icon(APP_ICON_SIZE);
    assert_eq!(rgba.len(), APP_ICON_SIZE * APP_ICON_SIZE * 4);

    assert_eq!(pixel_at(&rgba, 64, 0, 0)[3], 0);
    assert_eq!(pixel_at(&rgba, 64, 63, 0)[3], 0);
    assert_eq!(pixel_at(&rgba, 64, 0, 63)[3], 0);
    assert_eq!(pixel_at(&rgba, 64, 63, 63)[3], 0);

    assert_eq!(pixel_at(&rgba, 64, 32, 32), [11, 87, 208, 255]);
    assert_eq!(pixel_at(&rgba, 64, 22, 22), [255, 255, 255, 255]);
    assert_eq!(pixel_at(&rgba, 64, 41, 22), [255, 255, 255, 255]);
    assert_eq!(pixel_at(&rgba, 64, 22, 41), [255, 255, 255, 255]);
    assert_eq!(pixel_at(&rgba, 64, 41, 41), [168, 199, 250, 255]);

    let ico = encode_ico_bytes();
    assert_eq!(&ico[0..6], &[0, 0, 1, 0, 5, 0]);
    let expected_sizes: [usize; 5] = [16, 32, 48, 64, 256];
    let mut offset_cursor = 6 + 5 * 16;
    for (i, &sz) in expected_sizes.iter().enumerate() {
        let dir = &ico[6 + i * 16..6 + (i + 1) * 16];
        let expected_dim = if sz >= 256 { 0u8 } else { sz as u8 };
        assert_eq!(dir[0], expected_dim);
        assert_eq!(dir[1], expected_dim);
        let len = u32::from_le_bytes(dir[8..12].try_into().unwrap()) as usize;
        let off = u32::from_le_bytes(dir[12..16].try_into().unwrap()) as usize;
        assert_eq!(off, offset_cursor);
        let bmp_w = i32::from_le_bytes(ico[off + 4..off + 8].try_into().unwrap());
        assert_eq!(bmp_w, sz as i32);
        offset_cursor += len;
    }
    assert_eq!(ico.len(), offset_cursor);

    let ctx = egui::Context::default();
    for pref in [ThemePreference::Light, ThemePreference::Dark] {
        let palette = apply_theme(&ctx, pref);
        run_frame(&ctx, |ui| {
            let resp = draw_brand_emblem(ui, 32.0, &palette);
            assert!(resp.rect.width() >= 32.0);
        });
    }
}

#[test]
fn m3_theme_tokens_wcag_aa_and_egui_visuals() {
    let light = ThemePalette::light();
    let dark = ThemePalette::dark();

    assert_eq!(light.surface, Color32::from_rgb(0xF8, 0xFA, 0xFD));
    assert_eq!(light.surface_container_lowest, Color32::from_rgb(0xFF, 0xFF, 0xFF));
    assert_eq!(light.surface_container_low, Color32::from_rgb(0xF0, 0xF4, 0xF9));
    assert_eq!(light.surface_container, Color32::from_rgb(0xE9, 0xEE, 0xF6));
    assert_eq!(light.surface_container_high, Color32::from_rgb(0xDD, 0xE3, 0xEA));
    assert_eq!(light.surface_container_highest, Color32::from_rgb(0xD3, 0xDC, 0xE6));
    assert_eq!(light.primary, Color32::from_rgb(0x0B, 0x57, 0xD0));
    assert_eq!(light.on_primary, Color32::from_rgb(0xFF, 0xFF, 0xFF));
    assert_eq!(light.primary_container, Color32::from_rgb(0xD3, 0xE3, 0xFD));
    assert_eq!(light.on_primary_container, Color32::from_rgb(0x04, 0x1E, 0x49));

    assert_eq!(dark.surface, Color32::from_rgb(0x13, 0x13, 0x14));
    assert_eq!(dark.surface_container_lowest, Color32::from_rgb(0x0E, 0x0E, 0x0F));
    assert_eq!(dark.surface_container_low, Color32::from_rgb(0x1B, 0x1C, 0x1E));
    assert_eq!(dark.surface_container, Color32::from_rgb(0x20, 0x21, 0x24));
    assert_eq!(dark.surface_container_high, Color32::from_rgb(0x28, 0x2A, 0x2D));
    assert_eq!(dark.surface_container_highest, Color32::from_rgb(0x33, 0x36, 0x3A));
    assert_eq!(dark.primary, Color32::from_rgb(0xA8, 0xC7, 0xFA));
    assert_eq!(dark.on_primary, Color32::from_rgb(0x06, 0x2E, 0x6F));
    assert_eq!(dark.primary_container, Color32::from_rgb(0x00, 0x4A, 0x77));
    assert_eq!(dark.on_primary_container, Color32::from_rgb(0xC2, 0xE7, 0xFF));

    assert_eq!([SPACE_1, SPACE_2, SPACE_3, SPACE_4, SPACE_6, SPACE_8], [4.0, 8.0, 12.0, 16.0, 24.0, 32.0]);
    assert_eq!([RADIUS_CHIP, RADIUS_SMALL, RADIUS_MEDIUM, RADIUS_LARGE, RADIUS_PILL], [8, 12, 16, 24, 20]);

    for (name, p) in [("light", light), ("dark", dark)] {
        for (surf_name, surf) in [
            ("surface", p.surface),
            ("surface_container_lowest", p.surface_container_lowest),
            ("surface_container_low", p.surface_container_low),
            ("surface_container", p.surface_container),
            ("surface_container_high", p.surface_container_high),
        ] {
            assert!(contrast_ratio(p.on_surface, surf) >= 4.5, "{name} on_surface on {surf_name}");
            assert!(contrast_ratio(p.on_surface_variant, surf) >= 4.5, "{name} on_surface_variant on {surf_name}");
            assert!(contrast_ratio(p.on_surface_muted, surf) >= 4.5, "{name} on_surface_muted on {surf_name}");
        }
        assert!(contrast_ratio(p.on_primary, p.primary) >= 4.5, "{name} on_primary on primary");
        assert!(contrast_ratio(p.on_primary_container, p.primary_container) >= 4.5, "{name} primary_container");
        assert!(contrast_ratio(p.on_success_container, p.success_container) >= 4.5, "{name} success_container");
        assert!(contrast_ratio(p.on_warning_container, p.warning_container) >= 4.5, "{name} warning_container");
        assert!(contrast_ratio(p.on_error_container, p.error_container) >= 4.5, "{name} error_container");
    }

    let ctx = egui::Context::default();
    let applied_light = apply_theme(&ctx, ThemePreference::Light);
    assert_eq!(ctx.style().visuals.panel_fill, applied_light.surface);
    assert_eq!(ctx.style().visuals.window_fill, applied_light.surface_container_high);
    assert_eq!(ctx.style().visuals.widgets.inactive.bg_stroke, Stroke::NONE);
    assert_eq!(ctx.style().visuals.widgets.hovered.bg_stroke, Stroke::NONE);
    assert_eq!(ctx.style().visuals.widgets.inactive.corner_radius, CornerRadius::same(RADIUS_PILL));
    assert_ne!(ctx.style().visuals.window_shadow, Shadow::NONE);

    let applied_dark = apply_theme(&ctx, ThemePreference::Dark);
    assert_eq!(ctx.style().visuals.panel_fill, applied_dark.surface);
    assert_eq!(ctx.style().visuals.window_shadow, Shadow::NONE);
}
