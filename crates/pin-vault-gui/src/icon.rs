use eframe::egui::{self, Color32, Pos2, Stroke};

use crate::theme::ThemePalette;

/// Square pixel dimension of the primary application window icon.
pub const APP_ICON_SIZE: usize = 64;

const ICO_SIZES: &[usize] = &[16, 32, 48, 64];

fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = clamp01((x - edge0) / (edge1 - edge0));
    t * t * (3.0 - 2.0 * t)
}

fn blend_rgba(dst: [f32; 4], src: [f32; 4]) -> [f32; 4] {
    let sa = src[3];
    let da = dst[3];
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 1e-6 {
        return [0.0, 0.0, 0.0, 0.0];
    }
    [
        (src[0] * sa + dst[0] * da * (1.0 - sa)) / out_a,
        (src[1] * sa + dst[1] * da * (1.0 - sa)) / out_a,
        (src[2] * sa + dst[2] * da * (1.0 - sa)) / out_a,
        out_a,
    ]
}

fn sd_rounded_box(px: f32, py: f32, bx: f32, by: f32, r: f32) -> f32 {
    let dx = px.abs() - (bx - r);
    let dy = py.abs() - (by - r);
    let out_d = dx.max(0.0).hypot(dy.max(0.0));
    let in_d = dx.max(dy).min(0.0);
    out_d + in_d - r
}

fn sd_shield(x: f32, y: f32) -> f32 {
    // Normalized coordinates in [-1, 1], with shield centered near (0, 0).
    let base = sd_rounded_box(x, y + 0.08, 0.72, 0.70, 0.18);
    // Taper bottom into a clean shield point below y = 0.05.
    let taper_y = (y - 0.05).max(0.0);
    let half_w = (0.72 - taper_y * 0.85).max(0.04);
    let lower = (x.abs() - half_w).max(y - 0.82);
    if y > 0.05 {
        base.max(lower)
    } else {
        base
    }
}

fn sample_icon_pixel(nx: f32, ny: f32, pixel_step: f32) -> [f32; 4] {
    let aa = pixel_step * 0.9;
    let mut color = [0.0_f32; 4];

    // Shield body (#2563EB top -> #1E40AF bottom) with subtle #60A5FA rim.
    let d_shield = sd_shield(nx, ny);
    let shield_cov = 1.0 - smoothstep(-aa, aa, d_shield);
    if shield_cov > 0.0 {
        let grad = clamp01((ny + 0.80) / 1.60);
        let r = (37.0 + (30.0 - 37.0) * grad) / 255.0;
        let g = (99.0 + (64.0 - 99.0) * grad) / 255.0;
        let b = (235.0 + (175.0 - 235.0) * grad) / 255.0;
        color = blend_rgba(color, [r, g, b, shield_cov]);

        let rim = smoothstep(-0.10 - aa, -0.10 + aa, d_shield) * shield_cov;
        if rim > 0.0 {
            color = blend_rgba(color, [96.0 / 255.0, 165.0 / 255.0, 250.0 / 255.0, rim * 0.75]);
        }
    }

    // White keyhole/pin silhouette (#F8FAFC).
    let d_head = nx.hypot(ny + 0.14) - 0.21;
    let stem_half = 0.085 + clamp01((ny - 0.02) / 0.36) * 0.04;
    let d_stem = sd_rounded_box(nx, ny - 0.20, stem_half, 0.24, 0.04);
    let d_keyhole = d_head.min(d_stem);
    let key_cov = 1.0 - smoothstep(-aa, aa, d_keyhole);
    if key_cov > 0.0 {
        color = blend_rgba(
            color,
            [248.0 / 255.0, 250.0 / 255.0, 252.0 / 255.0, key_cov],
        );
    }

    // Emerald status accent badge (#10B981) at bottom-right with dark ring (#0F172A).
    let d_dot_center = (nx - 0.48).hypot(ny - 0.48);
    let ring_cov = 1.0 - smoothstep(-aa, aa, d_dot_center - 0.24);
    if ring_cov > 0.0 {
        color = blend_rgba(
            color,
            [15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, ring_cov * 0.90],
        );
    }
    let dot_cov = 1.0 - smoothstep(-aa, aa, d_dot_center - 0.17);
    if dot_cov > 0.0 {
        color = blend_rgba(
            color,
            [16.0 / 255.0, 185.0 / 255.0, 129.0 / 255.0, dot_cov],
        );
    }

    color
}

/// Render an antialiased RGBA icon buffer of `size x size` pixels.
pub fn render_rgba_icon(size: usize) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(size * size * 4);
    let inv = 2.0 / (size as f32);
    let sub_offsets = [-0.25_f32, 0.25_f32];

    for y in 0..size {
        for x in 0..size {
            let mut acc = [0.0_f32; 4];
            for sy in sub_offsets {
                for sx in sub_offsets {
                    let nx = ((x as f32 + 0.5 + sx) * inv) - 1.0;
                    let ny = ((y as f32 + 0.5 + sy) * inv) - 1.0;
                    let s = sample_icon_pixel(nx, ny, inv);
                    acc[0] += s[0] * s[3];
                    acc[1] += s[1] * s[3];
                    acc[2] += s[2] * s[3];
                    acc[3] += s[3];
                }
            }
            let alpha = acc[3] * 0.25;
            if alpha <= 1e-5 {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
            } else {
                let r = ((acc[0] / acc[3]) * 255.0).round().clamp(0.0, 255.0) as u8;
                let g = ((acc[1] / acc[3]) * 255.0).round().clamp(0.0, 255.0) as u8;
                let b = ((acc[2] / acc[3]) * 255.0).round().clamp(0.0, 255.0) as u8;
                let a = (alpha * 255.0).round().clamp(0.0, 255.0) as u8;
                rgba.extend_from_slice(&[r, g, b, a]);
            }
        }
    }
    rgba
}

/// Build the `64x64` RGBA `egui::IconData` for native window and taskbar icons.
pub fn app_icon_data() -> egui::IconData {
    egui::IconData {
        rgba: render_rgba_icon(APP_ICON_SIZE),
        width: APP_ICON_SIZE as u32,
        height: APP_ICON_SIZE as u32,
    }
}

fn encode_bmp_icon_entry(size: usize, rgba: &[u8]) -> Vec<u8> {
    let and_row_bytes = size.div_ceil(32) * 4;
    let and_bytes = and_row_bytes * size;
    let xor_bytes = size * size * 4;
    let mut out = Vec::with_capacity(40 + xor_bytes + and_bytes);

    // BITMAPINFOHEADER (40 bytes).
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(size as i32).to_le_bytes());
    out.extend_from_slice(&((size * 2) as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(xor_bytes as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());

    // Bottom-up BGRA pixels.
    for y in (0..size).rev() {
        for x in 0..size {
            let idx = (y * size + x) * 4;
            out.push(rgba[idx + 2]);
            out.push(rgba[idx + 1]);
            out.push(rgba[idx]);
            out.push(rgba[idx + 3]);
        }
    }

    // Bottom-up 1-bit AND mask.
    for y in (0..size).rev() {
        let mut row = vec![0u8; and_row_bytes];
        for x in 0..size {
            let alpha = rgba[(y * size + x) * 4 + 3];
            if alpha == 0 {
                row[x / 8] |= 1 << (7 - (x % 8));
            }
        }
        out.extend_from_slice(&row);
    }

    out
}

/// Encode a multi-size (`16`, `32`, `48`, `64`) Windows `.ico` payload in pure Rust.
pub fn encode_ico_bytes() -> Vec<u8> {
    let entries: Vec<(usize, Vec<u8>)> = ICO_SIZES
        .iter()
        .map(|&size| {
            let rgba = render_rgba_icon(size);
            (size, encode_bmp_icon_entry(size, &rgba))
        })
        .collect();

    let count = entries.len() as u16;
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());

    let mut offset = 6 + (entries.len() * 16);
    for (size, data) in &entries {
        let dim = if *size >= 256 { 0u8 } else { *size as u8 };
        out.push(dim);
        out.push(dim);
        out.push(0);
        out.push(0);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += data.len();
    }

    for (_, data) in entries {
        out.extend_from_slice(&data);
    }
    out
}

/// Draw the matching PinVault vector shield emblem inside an `egui::Ui`.
pub fn draw_brand_emblem(ui: &mut egui::Ui, size: f32, palette: &ThemePalette) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let w = rect.width();
        let h = rect.height();
        let shield_pts = vec![
            Pos2::new(rect.left() + w * 0.14, rect.top() + h * 0.14),
            Pos2::new(rect.right() - w * 0.14, rect.top() + h * 0.14),
            Pos2::new(rect.right() - w * 0.14, rect.top() + h * 0.56),
            Pos2::new(rect.center().x, rect.bottom() - h * 0.08),
            Pos2::new(rect.left() + w * 0.14, rect.top() + h * 0.56),
        ];
        let shield_fill = Color32::from_rgb(37, 99, 235);
        let shield_rim = Color32::from_rgb(96, 165, 250);
        p.add(egui::Shape::convex_polygon(
            shield_pts,
            shield_fill,
            Stroke::new((size * 0.06).max(1.0), shield_rim),
        ));

        // White keyhole silhouette.
        let key_color = Color32::from_rgb(248, 250, 252);
        let head_center = Pos2::new(rect.center().x, rect.top() + h * 0.42);
        p.circle_filled(head_center, size * 0.12, key_color);
        let stem = egui::Rect::from_center_size(
            Pos2::new(rect.center().x, rect.top() + h * 0.59),
            egui::vec2(size * 0.11, size * 0.22),
        );
        p.rect_filled(stem, size * 0.03, key_color);

        // Emerald status accent dot.
        let dot_center = Pos2::new(rect.right() - w * 0.22, rect.bottom() - h * 0.22);
        p.circle_filled(dot_center, size * 0.14, palette.bg_card);
        p.circle_filled(dot_center, size * 0.10, Color32::from_rgb(16, 185, 129));
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_icon_data_has_expected_dimensions_and_visible_pixels() {
        let icon = app_icon_data();
        assert_eq!(icon.width, 64);
        assert_eq!(icon.height, 64);
        assert_eq!(icon.rgba.len(), 64 * 64 * 4);
        let opaque_pixels = icon.rgba.chunks_exact(4).filter(|px| px[3] > 200).count();
        assert!(opaque_pixels > 500);
        let transparent_corners = icon.rgba[3];
        assert_eq!(transparent_corners, 0);
    }

    #[test]
    fn encode_ico_bytes_produces_valid_multi_size_ico() {
        let bytes = encode_ico_bytes();
        assert_eq!(&bytes[0..6], &[0, 0, 1, 0, 4, 0]);

        let mut total_expected = 6 + 4 * 16;
        for (idx, &expected_size) in ICO_SIZES.iter().enumerate() {
            let entry = &bytes[6 + idx * 16..6 + (idx + 1) * 16];
            assert_eq!(entry[0], expected_size as u8);
            assert_eq!(entry[1], expected_size as u8);
            let byte_len = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize;
            let offset = u32::from_le_bytes(entry[12..16].try_into().unwrap()) as usize;
            assert_eq!(offset, total_expected);
            let header = &bytes[offset..offset + 40];
            assert_eq!(u32::from_le_bytes(header[0..4].try_into().unwrap()), 40);
            assert_eq!(
                i32::from_le_bytes(header[4..8].try_into().unwrap()),
                expected_size as i32
            );
            assert_eq!(
                i32::from_le_bytes(header[8..12].try_into().unwrap()),
                (expected_size * 2) as i32
            );
            assert_eq!(u16::from_le_bytes(header[14..16].try_into().unwrap()), 32);
            total_expected += byte_len;
        }
        assert_eq!(bytes.len(), total_expected);
    }
}
