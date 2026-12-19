use std::collections::HashMap;
use std::path::Path;

use eframe::egui::{self, Color32};

struct TextureImage {
    width: usize,
    height: usize,
    pixels: Vec<Color32>,
}

impl TextureImage {
    #[inline]
    fn sample_bilinear(&self, u: f32, v: f32) -> [f32; 4] {
        if self.width == 0 || self.height == 0 {
            return [1.0; 4];
        }
        let fx = (u * self.width as f32 - 0.5).clamp(0.0, (self.width - 1) as f32);
        let fy = (v * self.height as f32 - 0.5).clamp(0.0, (self.height - 1) as f32);
        let x0 = fx.floor() as usize;
        let y0 = fy.floor() as usize;
        let x1 = (x0 + 1).min(self.width - 1);
        let y1 = (y0 + 1).min(self.height - 1);
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;

        let c00 = color_to_f32(self.pixels[y0 * self.width + x0]);
        let c10 = color_to_f32(self.pixels[y0 * self.width + x1]);
        let c01 = color_to_f32(self.pixels[y1 * self.width + x0]);
        let c11 = color_to_f32(self.pixels[y1 * self.width + x1]);

        let mut out = [0.0_f32; 4];
        for i in 0..4 {
            let top = c00[i] + (c10[i] - c00[i]) * tx;
            let bot = c01[i] + (c11[i] - c01[i]) * tx;
            out[i] = top + (bot - top) * ty;
        }
        out
    }
}

#[inline]
fn color_to_f32(c: Color32) -> [f32; 4] {
    [
        f32::from(c.r()) * (1.0 / 255.0),
        f32::from(c.g()) * (1.0 / 255.0),
        f32::from(c.b()) * (1.0 / 255.0),
        f32::from(c.a()) * (1.0 / 255.0),
    ]
}

fn apply_textures_delta(
    textures: &mut HashMap<egui::TextureId, TextureImage>,
    delta: &egui::TexturesDelta,
) {
    for (id, img_delta) in &delta.set {
        let (w, h, pixels) = match &img_delta.image {
            egui::ImageData::Color(img) => (img.size[0], img.size[1], img.pixels.clone()),
            egui::ImageData::Font(font_img) => (
                font_img.size[0],
                font_img.size[1],
                font_img.srgba_pixels(None).collect(),
            ),
        };
        if let Some([px, py]) = img_delta.pos {
            if let Some(existing) = textures.get_mut(id) {
                for y in 0..h {
                    let dy = py + y;
                    if dy >= existing.height {
                        continue;
                    }
                    for x in 0..w {
                        let dx = px + x;
                        if dx < existing.width {
                            existing.pixels[dy * existing.width + dx] = pixels[y * w + x];
                        }
                    }
                }
                continue;
            }
        }
        textures.insert(
            *id,
            TextureImage {
                width: w,
                height: h,
                pixels,
            },
        );
    }
    for id in &delta.free {
        textures.remove(id);
    }
}

/// Rasterized RGBA framebuffer captured from `egui::Context::tessellate`.
pub struct RasterFrame {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

impl RasterFrame {
    /// Encode this RGBA framebuffer as a valid uncompressed RFC 1950 PNG.
    pub fn to_png_bytes(&self) -> Vec<u8> {
        encode_rgba_png(self.width as u32, self.height as u32, &self.rgba)
    }

    /// Write this framebuffer to disk as a PNG file, creating parent directories if needed.
    pub fn write_png(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, self.to_png_bytes())
    }
}

/// Run `egui` for `warmup_frames` passes and software-rasterize the final frame into RGBA pixels.
#[allow(dead_code)]
pub fn render_egui_frame(
    ctx: &egui::Context,
    width_pts: f32,
    height_pts: f32,
    pixels_per_point: f32,
    clear_color: Color32,
    warmup_frames: usize,
    mut ui_fn: impl FnMut(&egui::Context, usize),
) -> RasterFrame {
    render_egui_frame_with_events(
        ctx,
        width_pts,
        height_pts,
        pixels_per_point,
        clear_color,
        warmup_frames,
        |_| Vec::new(),
        move |c, idx| ui_fn(c, idx),
    )
}

/// Run `egui` with per-frame synthetic input events (e.g., `PointerMoved` for hover) and rasterize.
#[allow(clippy::too_many_arguments)]
pub fn render_egui_frame_with_events(
    ctx: &egui::Context,
    width_pts: f32,
    height_pts: f32,
    pixels_per_point: f32,
    clear_color: Color32,
    warmup_frames: usize,
    mut events_fn: impl FnMut(usize) -> Vec<egui::Event>,
    mut ui_fn: impl FnMut(&egui::Context, usize),
) -> RasterFrame {
    let mut textures: HashMap<egui::TextureId, TextureImage> = HashMap::new();
    let mut final_output = None;
    let total_frames = warmup_frames.max(1);

    for frame_idx in 0..total_frames {
        let mut raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width_pts, height_pts),
            )),
            time: Some(frame_idx as f64 * 0.05),
            events: events_fn(frame_idx),
            ..Default::default()
        };
        raw_input
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .native_pixels_per_point = Some(pixels_per_point);
        ctx.set_pixels_per_point(pixels_per_point);

        let output = ctx.run(raw_input, |c| ui_fn(c, frame_idx));
        apply_textures_delta(&mut textures, &output.textures_delta);
        if frame_idx + 1 == total_frames {
            final_output = Some(output);
        }
    }

    let output = final_output.expect("at least one frame rendered");
    let ppp = output.pixels_per_point;
    let phys_w = (width_pts * ppp).round().max(1.0) as usize;
    let phys_h = (height_pts * ppp).round().max(1.0) as usize;

    let mut rgba = vec![0u8; phys_w * phys_h * 4];
    for px in rgba.chunks_exact_mut(4) {
        px[0] = clear_color.r();
        px[1] = clear_color.g();
        px[2] = clear_color.b();
        px[3] = 255;
    }

    let primitives = ctx.tessellate(output.shapes, ppp);
    for clipped in &primitives {
        let egui::epaint::Primitive::Mesh(mesh) = &clipped.primitive else {
            continue;
        };
        let clip = clipped.clip_rect;
        let clip_min_x = (clip.min.x * ppp).floor().max(0.0) as i32;
        let clip_min_y = (clip.min.y * ppp).floor().max(0.0) as i32;
        let clip_max_x = (clip.max.x * ppp).ceil().min(phys_w as f32) as i32;
        let clip_max_y = (clip.max.y * ppp).ceil().min(phys_h as f32) as i32;
        if clip_min_x >= clip_max_x || clip_min_y >= clip_max_y {
            continue;
        }
        let tex = textures.get(&mesh.texture_id);

        for tri in mesh.indices.chunks_exact(3) {
            let v0 = mesh.vertices[tri[0] as usize];
            let v1 = mesh.vertices[tri[1] as usize];
            let v2 = mesh.vertices[tri[2] as usize];

            let (x0, y0) = (v0.pos.x * ppp, v0.pos.y * ppp);
            let (x1, y1) = (v1.pos.x * ppp, v1.pos.y * ppp);
            let (x2, y2) = (v2.pos.x * ppp, v2.pos.y * ppp);

            let area = (x1 - x0) * (y2 - y0) - (y1 - y0) * (x2 - x0);
            if area.abs() < 1e-6 {
                continue;
            }
            let inv_area = 1.0 / area;

            let min_x = x0.min(x1).min(x2).floor().max(clip_min_x as f32) as i32;
            let max_x = x0.max(x1).max(x2).ceil().min(clip_max_x as f32) as i32;
            let min_y = y0.min(y1).min(y2).floor().max(clip_min_y as f32) as i32;
            let max_y = y0.max(y1).max(y2).ceil().min(clip_max_y as f32) as i32;
            if min_x >= max_x || min_y >= max_y {
                continue;
            }

            let same_color = v0.color == v1.color && v1.color == v2.color;
            let untextured = v0.uv == egui::pos2(0.0, 0.0)
                && v1.uv == egui::pos2(0.0, 0.0)
                && v2.uv == egui::pos2(0.0, 0.0);

            // Incremental barycentric step per pixel (dx = 1, dy = 1).
            let dw0_dx = (y1 - y2) * inv_area;
            let dw0_dy = (x2 - x1) * inv_area;
            let dw1_dx = (y2 - y0) * inv_area;
            let dw1_dy = (x0 - x2) * inv_area;

            let sx0 = min_x as f32 + 0.5;
            let sy0 = min_y as f32 + 0.5;
            let mut w0_row = ((x1 - sx0) * (y2 - sy0) - (y1 - sy0) * (x2 - sx0)) * inv_area;
            let mut w1_row = ((x2 - sx0) * (y0 - sy0) - (y2 - sy0) * (x0 - sx0)) * inv_area;

            if same_color && untextured {
                let (sr, sg, sb, sa) = (v0.color.r(), v0.color.g(), v0.color.b(), v0.color.a());
                if sa == 0 {
                    continue;
                }
                let inv_a_u32 = 255u32 - u32::from(sa);
                for py in min_y..max_y {
                    let mut w0 = w0_row;
                    let mut w1 = w1_row;
                    let row_off = (py as usize) * phys_w;
                    for px in min_x..max_x {
                        if w0 >= -1e-4 && w1 >= -1e-4 && (w0 + w1) <= 1.0001 {
                            let idx = (row_off + px as usize) * 4;
                            if sa == 255 {
                                rgba[idx] = sr;
                                rgba[idx + 1] = sg;
                                rgba[idx + 2] = sb;
                            } else {
                                rgba[idx] = sr.saturating_add(((u32::from(rgba[idx]) * inv_a_u32 + 127) / 255) as u8);
                                rgba[idx + 1] = sg.saturating_add(((u32::from(rgba[idx + 1]) * inv_a_u32 + 127) / 255) as u8);
                                rgba[idx + 2] = sb.saturating_add(((u32::from(rgba[idx + 2]) * inv_a_u32 + 127) / 255) as u8);
                            }
                        }
                        w0 += dw0_dx;
                        w1 += dw1_dx;
                    }
                    w0_row += dw0_dy;
                    w1_row += dw1_dy;
                }
                continue;
            }

            let c0 = color_to_f32(v0.color);
            let c1 = color_to_f32(v1.color);
            let c2 = color_to_f32(v2.color);

            for py in min_y..max_y {
                let mut w0 = w0_row;
                let mut w1 = w1_row;
                let row_off = (py as usize) * phys_w;
                for px in min_x..max_x {
                    let w2 = 1.0 - w0 - w1;
                    if w0 >= -1e-4 && w1 >= -1e-4 && w2 >= -1e-4 {
                        let vc = if same_color {
                            c0
                        } else {
                            [
                                c0[0] * w0 + c1[0] * w1 + c2[0] * w2,
                                c0[1] * w0 + c1[1] * w1 + c2[1] * w2,
                                c0[2] * w0 + c1[2] * w1 + c2[2] * w2,
                                c0[3] * w0 + c1[3] * w1 + c2[3] * w2,
                            ]
                        };
                        let tc = if untextured {
                            [1.0; 4]
                        } else if let Some(t) = tex {
                            let u = v0.uv.x * w0 + v1.uv.x * w1 + v2.uv.x * w2;
                            let v = v0.uv.y * w0 + v1.uv.y * w1 + v2.uv.y * w2;
                            t.sample_bilinear(u, v)
                        } else {
                            [1.0; 4]
                        };

                        let sa = (vc[3] * tc[3]).clamp(0.0, 1.0);
                        if sa > 1e-4 {
                            let idx = (row_off + px as usize) * 4;
                            let inv_a = 1.0 - sa;
                            let dr = f32::from(rgba[idx]) * (1.0 / 255.0);
                            let dg = f32::from(rgba[idx + 1]) * (1.0 / 255.0);
                            let db = f32::from(rgba[idx + 2]) * (1.0 / 255.0);
                            rgba[idx] = ((vc[0] * tc[0] + dr * inv_a).clamp(0.0, 1.0) * 255.0).round() as u8;
                            rgba[idx + 1] = ((vc[1] * tc[1] + dg * inv_a).clamp(0.0, 1.0) * 255.0).round() as u8;
                            rgba[idx + 2] = ((vc[2] * tc[2] + db * inv_a).clamp(0.0, 1.0) * 255.0).round() as u8;
                        }
                    }
                    w0 += dw0_dx;
                    w1 += dw1_dx;
                }
                w0_row += dw0_dy;
                w1_row += dw1_dy;
            }
        }
    }

    RasterFrame {
        width: phys_w,
        height: phys_h,
        rgba,
    }
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn push_png_chunk(out: &mut Vec<u8>, chunk_type: &[u8; 4], payload: &[u8]) {
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(chunk_type);
    out.extend_from_slice(payload);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn encode_rgba_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let row_bytes = (width as usize) * 4;
    let mut raw = Vec::with_capacity((row_bytes + 1) * (height as usize));
    for y in 0..(height as usize) {
        raw.push(0u8);
        let row_start = y * row_bytes;
        raw.extend_from_slice(&rgba[row_start..row_start + row_bytes]);
    }

    let mut zlib = Vec::with_capacity(raw.len() + (raw.len() / 65535 + 1) * 5 + 6);
    zlib.push(0x78);
    zlib.push(0x01);

    let mut pos = 0;
    while pos < raw.len() {
        let chunk_len = (raw.len() - pos).min(65535);
        let is_final = pos + chunk_len == raw.len();
        zlib.push(u8::from(is_final));
        let len_u16 = chunk_len as u16;
        zlib.extend_from_slice(&len_u16.to_le_bytes());
        zlib.extend_from_slice(&(!len_u16).to_le_bytes());
        zlib.extend_from_slice(&raw[pos..pos + chunk_len]);
        pos += chunk_len;
    }

    let (mut s1, mut s2) = (1u32, 0u32);
    for &b in &raw {
        s1 = (s1 + u32::from(b)) % 65521;
        s2 = (s2 + s1) % 65521;
    }
    let adler = (s2 << 16) | s1;
    zlib.extend_from_slice(&adler.to_be_bytes());

    let mut png = Vec::with_capacity(zlib.len() + 64);
    png.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);

    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8;
    ihdr[9] = 6;
    push_png_chunk(&mut png, b"IHDR", &ihdr);
    push_png_chunk(&mut png, b"IDAT", &zlib);
    push_png_chunk(&mut png, b"IEND", &[]);
    png
}
