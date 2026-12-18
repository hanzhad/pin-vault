use eframe::egui::{self, Color32, Pos2};

use crate::theme::ThemePalette;

/// Square pixel dimension of the primary application window icon.
pub const APP_ICON_SIZE: usize = 64;

const ICO_SIZES: &[usize] = &[16, 32, 48, 64, 256];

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

fn sample_icon_pixel(nx: f32, ny: f32, pixel_step: f32) -> [f32; 4] {
    let sx = (nx + 1.0) * 32.0;
    let sy = (ny + 1.0) * 32.0;
    let aa = pixel_step * 32.0 * 0.75;
    let mut color = [0.0_f32; 4];

    // Option B M3 squircle tile: rect(4, 4, 56, 56, rx=16) in #0B57D0.
    let d_tile = sd_rounded_box(sx - 32.0, sy - 32.0, 28.0, 28.0, 16.0);
    let tile_cov = 1.0 - smoothstep(-aa, aa, d_tile);
    if tile_cov > 0.0 {
        color = blend_rgba(
            color,
            [11.0 / 255.0, 87.0 / 255.0, 208.0 / 255.0, tile_cov],
        );
    }

    // 2x2 PIN grid dots (r=6.5): 3x #FFFFFF + bottom-right accent #A8C7FA.
    const DOTS: [(f32, f32, [f32; 3]); 4] = [
        (22.5, 22.5, [1.0, 1.0, 1.0]),
        (41.5, 22.5, [1.0, 1.0, 1.0]),
        (22.5, 41.5, [1.0, 1.0, 1.0]),
        (41.5, 41.5, [168.0 / 255.0, 199.0 / 255.0, 250.0 / 255.0]),
    ];
    for (cx, cy, rgb) in DOTS {
        let d_dot = (sx - cx).hypot(sy - cy) - 6.5;
        let cov = 1.0 - smoothstep(-aa, aa, d_dot);
        if cov > 0.0 {
            color = blend_rgba(color, [rgb[0], rgb[1], rgb[2], cov]);
        }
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

/// Encode a multi-size (`16`, `32`, `48`, `64`, `256`) Windows `.ico` payload in pure Rust.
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

/// Draw the Option B PIN Grid Vault brand emblem inside an `egui::Ui`.
pub fn draw_brand_emblem(ui: &mut egui::Ui, size: f32, _palette: &ThemePalette) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let s = size / 64.0;
        let tile = egui::Rect::from_min_size(
            Pos2::new(rect.left() + 4.0 * s, rect.top() + 4.0 * s),
            egui::vec2(56.0 * s, 56.0 * s),
        );
        p.rect_filled(tile, 16.0 * s, Color32::from_rgb(11, 87, 208));

        let r = 6.5 * s;
        let accent = Color32::from_rgb(168, 199, 250);
        for (cx, cy, color) in [
            (22.5, 22.5, Color32::WHITE),
            (41.5, 22.5, Color32::WHITE),
            (22.5, 41.5, Color32::WHITE),
            (41.5, 41.5, accent),
        ] {
            p.circle_filled(
                Pos2::new(rect.left() + cx * s, rect.top() + cy * s),
                r,
                color,
            );
        }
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
        assert_eq!(&bytes[0..6], &[0, 0, 1, 0, 5, 0]);

        let mut total_expected = 6 + 5 * 16;
        for (idx, &expected_size) in ICO_SIZES.iter().enumerate() {
            let entry = &bytes[6 + idx * 16..6 + (idx + 1) * 16];
            let expected_dim = if expected_size >= 256 {
                0u8
            } else {
                expected_size as u8
            };
            assert_eq!(entry[0], expected_dim);
            assert_eq!(entry[1], expected_dim);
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
