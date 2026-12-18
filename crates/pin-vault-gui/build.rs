use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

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
    let base = sd_rounded_box(x, y + 0.08, 0.72, 0.70, 0.18);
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

    let d_head = nx.hypot(ny + 0.14) - 0.21;
    let stem_half = 0.085 + clamp01((ny - 0.02) / 0.36) * 0.04;
    let d_stem = sd_rounded_box(nx, ny - 0.20, stem_half, 0.24, 0.04);
    let key_cov = 1.0 - smoothstep(-aa, aa, d_head.min(d_stem));
    if key_cov > 0.0 {
        color = blend_rgba(
            color,
            [248.0 / 255.0, 250.0 / 255.0, 252.0 / 255.0, key_cov],
        );
    }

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

fn render_rgba_icon(size: usize) -> Vec<u8> {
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

fn encode_bmp_icon_entry(size: usize, rgba: &[u8]) -> Vec<u8> {
    let and_row_bytes = size.div_ceil(32) * 4;
    let and_bytes = and_row_bytes * size;
    let xor_bytes = size * size * 4;
    let mut out = Vec::with_capacity(40 + xor_bytes + and_bytes);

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

    for y in (0..size).rev() {
        for x in 0..size {
            let idx = (y * size + x) * 4;
            out.push(rgba[idx + 2]);
            out.push(rgba[idx + 1]);
            out.push(rgba[idx]);
            out.push(rgba[idx + 3]);
        }
    }

    for y in (0..size).rev() {
        let mut row = vec![0u8; and_row_bytes];
        for x in 0..size {
            if rgba[(y * size + x) * 4 + 3] == 0 {
                row[x / 8] |= 1 << (7 - (x % 8));
            }
        }
        out.extend_from_slice(&row);
    }

    out
}

fn encode_ico_bytes() -> Vec<u8> {
    let entries: Vec<(usize, Vec<u8>)> = ICO_SIZES
        .iter()
        .map(|&size| (size, encode_bmp_icon_entry(size, &render_rgba_icon(size))))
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

fn try_compile_windows_resource(out_dir: &Path, rc_path: &Path) -> Option<PathBuf> {
    let is_gnu = env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu");
    if is_gnu {
        let obj_path = out_dir.join("pin-vault-res.o");
        for tool in ["x86_64-w64-mingw32-windres", "windres"] {
            if let Ok(status) = Command::new(tool)
                .current_dir(out_dir)
                .arg(rc_path)
                .arg("-O")
                .arg("coff")
                .arg("-o")
                .arg(&obj_path)
                .status()
            {
                if status.success() && obj_path.exists() {
                    return Some(obj_path);
                }
            }
        }
        return None;
    }

    let res_path = out_dir.join("pin-vault.res");
    if let Ok(status) = Command::new("rc.exe")
        .current_dir(out_dir)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_path)
        .arg(rc_path)
        .status()
    {
        if status.success() && res_path.exists() {
            return Some(res_path);
        }
    }
    None
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=PIN_VAULT_RELEASE_VERSION");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR missing"));
    let ico_path = out_dir.join("pin-vault.ico");
    let rc_path = out_dir.join("pin-vault.rc");

    if fs::write(&ico_path, encode_ico_bytes()).is_err() {
        return;
    }
    if fs::write(&rc_path, "1 ICON \"pin-vault.ico\"\n").is_err() {
        return;
    }

    if let Some(compiled) = try_compile_windows_resource(&out_dir, &rc_path) {
        println!("cargo:rustc-link-arg-bins={}", compiled.display());
    }
}
