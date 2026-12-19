//! OpenDTF app icon generator (no dependencies: build with plain `rustc`).
//!
//!     rustc -O --edition 2021 packaging/icon/gen_icon.rs -o target/gen_icon
//!     target/gen_icon packaging/icon [target/OpenDTF.iconset]
//!
//! (`packaging/icon/generate.sh` does both and recompresses the PNGs.)
//! Writes into the output folder:
//! * `opendtf.svg`          the vector source (same geometry as the PNGs);
//! * `opendtf-1024.png`     the master bitmap;
//! * `opendtf-<N>.png`      16, 24, 32, 48, 64, 128, 256, 512 (Linux hicolor sizes);
//!
//! and, given a second folder, the macOS iconset there (`iconutil -c icns`
//! turns it into `OpenDTF.icns`; `packaging/macos/build.sh` does that).
//!
//! The design is OpenDTF's own mark: three overlapping process-ink circles
//! (cyan, magenta, yellow) mixed subtractively where they overlap, like ink
//! on film, on a dark rounded square laid out on the macOS (Big Sur) icon
//! grid: an 824 px body on a 1024 px canvas with a soft drop shadow.
//!
//! Every size is rendered from the geometry directly (4×4 supersampling), not
//! scaled down from the master, so small sizes stay crisp.

use std::fs;
use std::io::Write;
use std::path::Path;

/// Inks, sRGB.
const CYAN: [f32; 3] = [0x00 as f32, 0xa8 as f32, 0xe6 as f32];
const MAGENTA: [f32; 3] = [0xe0 as f32, 0x00 as f32, 0x8c as f32];
const YELLOW: [f32; 3] = [0xf9 as f32, 0xd6 as f32, 0x00 as f32];
/// Background gradient, top and bottom.
const BG_TOP: [f32; 3] = [0x2b as f32, 0x2f as f32, 0x38 as f32];
const BG_BOTTOM: [f32; 3] = [0x12 as f32, 0x14 as f32, 0x19 as f32];

/// Geometry in units of the 1024 canvas.
const CANVAS: f32 = 1024.0;
const BODY: f32 = 824.0;
/// Superellipse exponent: close to Apple's continuous-corner squircle.
const SQUIRCLE_N: f32 = 5.0;
/// Circle radius and centers (canvas units).
const R: f32 = 196.0;
const CIRCLES: [(f32, f32, [f32; 3]); 3] = [
    (410.0, 584.0, CYAN),
    (614.0, 584.0, MAGENTA),
    (512.0, 408.0, YELLOW),
];

fn lerp(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// Inside the rounded body? (canvas units)
fn body_inside(x: f32, y: f32) -> bool {
    let a = BODY / 2.0;
    let (dx, dy) = (((x - CANVAS / 2.0) / a).abs(), ((y - CANVAS / 2.0) / a).abs());
    dx.powf(SQUIRCLE_N) + dy.powf(SQUIRCLE_N) <= 1.0
}

/// Soft shadow under the body: alpha 0..1 (canvas units).
fn shadow(x: f32, y: f32) -> f32 {
    // Distance outside a slightly lowered body, in squircle "radius" terms.
    let a = BODY / 2.0;
    let (dx, dy) = (((x - CANVAS / 2.0) / a).abs(), ((y - CANVAS / 2.0 - 12.0) / a).abs());
    let r = (dx.powf(SQUIRCLE_N) + dy.powf(SQUIRCLE_N)).powf(1.0 / SQUIRCLE_N);
    let out = ((r - 1.0) * a).max(0.0); // px outside
    0.45 * (-out / 18.0).exp()
}

/// Color of the artwork at (x, y): Some(rgb) inside the body.
fn body_color(x: f32, y: f32) -> [f32; 3] {
    let t = ((y - (CANVAS - BODY) / 2.0) / BODY).clamp(0.0, 1.0);
    let mut bg = lerp(BG_TOP, BG_BOTTOM, t);
    // A faint top highlight, as on Big Sur icons.
    let hl = (1.0 - t * 3.0).max(0.0) * 0.06;
    bg = lerp(bg, [255.0; 3], hl);
    // Subtractive mixing: start from white "film" and multiply each ink in.
    let mut ink = [255.0f32; 3];
    let mut any = false;
    for (cx, cy, col) in CIRCLES {
        if (x - cx).powi(2) + (y - cy).powi(2) <= R * R {
            any = true;
            for k in 0..3 {
                ink[k] *= col[k] / 255.0;
            }
        }
    }
    if !any {
        return bg;
    }
    ink
}

/// Render the icon at `size` px, RGBA8 (straight alpha).
fn render(size: u32) -> Vec<u8> {
    const SS: u32 = 4;
    let scale = CANVAS / size as f32;
    let mut out = vec![0u8; (size * size * 4) as usize];
    for py in 0..size {
        for px in 0..size {
            let mut acc = [0f32; 4]; // premultiplied
            for sy in 0..SS {
                for sx in 0..SS {
                    let x = (px as f32 + (sx as f32 + 0.5) / SS as f32) * scale;
                    let y = (py as f32 + (sy as f32 + 0.5) / SS as f32) * scale;
                    let (rgb, a) = if body_inside(x, y) {
                        (body_color(x, y), 1.0)
                    } else {
                        ([0.0; 3], shadow(x, y))
                    };
                    for k in 0..3 {
                        acc[k] += rgb[k] * a;
                    }
                    acc[3] += a;
                }
            }
            let n = (SS * SS) as f32;
            let a = acc[3] / n;
            let i = ((py * size + px) * 4) as usize;
            for k in 0..3 {
                let v = if a > 0.0 { acc[k] / n / a } else { 0.0 };
                out[i + k] = v.round().clamp(0.0, 255.0) as u8;
            }
            out[i + 3] = (a * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

// ── minimal PNG writer (zlib "stored" blocks; sips/iconutil recompress) ──

fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xffff_ffffu32;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &x in data {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut c = kind.to_vec();
    c.extend_from_slice(data);
    out.extend_from_slice(&c);
    out.extend_from_slice(&crc32(&c).to_be_bytes());
}

fn png(size: u32, rgba: &[u8]) -> Vec<u8> {
    let mut raw = Vec::with_capacity(rgba.len() + size as usize);
    for row in rgba.chunks_exact(size as usize * 4) {
        raw.push(0); // filter: none
        raw.extend_from_slice(row);
    }
    let mut z = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(65_535).collect();
    for (i, blk) in blocks.iter().enumerate() {
        z.push((i + 1 == blocks.len()) as u8);
        let len = blk.len() as u16;
        z.extend_from_slice(&len.to_le_bytes());
        z.extend_from_slice(&(!len).to_le_bytes());
        z.extend_from_slice(blk);
    }
    z.extend_from_slice(&adler32(&raw).to_be_bytes());
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&size.to_be_bytes());
    ihdr.extend_from_slice(&size.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

fn hex(c: [f32; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0] as u8, c[1] as u8, c[2] as u8)
}

/// The vector source. The squircle is approximated with cubic Béziers
/// (Apple-style continuous corners); overlaps use `mix-blend-mode: multiply`.
fn svg() -> String {
    let (o, b) = ((CANVAS - BODY) / 2.0, BODY);
    // Corner handle length for a continuous-curvature-looking corner.
    let r = b * 0.225;
    let k = r * 0.55;
    let (x0, y0, x1, y1) = (o, o, o + b, o + b);
    let path = format!(
        "M{} {y0} H{} C{} {y0} {x1} {} {x1} {} V{} C{x1} {} {} {y1} {} {y1} H{} \
         C{} {y1} {x0} {} {x0} {} V{} C{x0} {} {} {y0} {} {y0} Z",
        x0 + r,
        x1 - r,
        x1 - r + k,
        y0 + r - k,
        y0 + r,
        y1 - r,
        y1 - r + k,
        x1 - r + k,
        x1 - r,
        x0 + r,
        x0 + r - k,
        y1 - r + k,
        y1 - r,
        y0 + r,
        y0 + r - k,
        x0 + r - k,
        x0 + r,
    );
    // White "film" under the inks first, so multiply mixes against white
    // (not the dark background) inside the isolated group.
    let film: String = CIRCLES
        .iter()
        .map(|(cx, cy, _)| format!("    <circle cx=\"{cx}\" cy=\"{cy}\" r=\"{R}\" fill=\"#ffffff\"/>\n"))
        .collect();
    let circles: String = film
        + &CIRCLES
        .iter()
        .map(|(cx, cy, c)| {
            format!(
                "    <circle cx=\"{cx}\" cy=\"{cy}\" r=\"{R}\" fill=\"{}\" style=\"mix-blend-mode:multiply\"/>\n",
                hex(*c)
            )
        })
        .collect::<String>();
    format!(
        r##"<?xml version="1.0" encoding="UTF-8"?>
<!-- OpenDTF app icon. Generated by packaging/icon/gen_icon.rs; edit that, not this. -->
<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024">
  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="{top}"/>
      <stop offset="1" stop-color="{bottom}"/>
    </linearGradient>
    <filter id="shadow" x="-10%" y="-10%" width="120%" height="125%">
      <feGaussianBlur in="SourceAlpha" stdDeviation="14"/>
      <feOffset dy="12"/>
      <feComponentTransfer><feFuncA type="linear" slope="0.45"/></feComponentTransfer>
      <feMerge><feMergeNode/><feMergeNode in="SourceGraphic"/></feMerge>
    </filter>
    <clipPath id="body"><path d="{path}"/></clipPath>
  </defs>
  <path d="{path}" fill="url(#bg)" filter="url(#shadow)"/>
  <g clip-path="url(#body)" style="isolation:isolate">
{circles}  </g>
</svg>
"##,
        top = hex(BG_TOP),
        bottom = hex(BG_BOTTOM),
    )
}

fn write(path: &Path, bytes: &[u8]) {
    let mut f = fs::File::create(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    f.write_all(bytes).unwrap();
}

fn main() {
    let dir = std::env::args().nth(1).unwrap_or_else(|| "packaging/icon".into());
    let dir = Path::new(&dir);
    fs::create_dir_all(dir).unwrap();
    write(&dir.join("opendtf.svg"), svg().as_bytes());
    let mut cache = std::collections::HashMap::new();
    let mut get = |n: u32| -> Vec<u8> { cache.entry(n).or_insert_with(|| png(n, &render(n))).clone() };
    for n in [16, 24, 32, 48, 64, 128, 256, 512, 1024] {
        write(&dir.join(format!("opendtf-{n}.png")), &get(n));
    }
    if let Some(iconset) = std::env::args().nth(2) {
        let iconset = Path::new(&iconset);
        fs::create_dir_all(iconset).unwrap();
        for n in [16, 32, 128, 256, 512] {
            write(&iconset.join(format!("icon_{n}x{n}.png")), &get(n));
            write(&iconset.join(format!("icon_{n}x{n}@2x.png")), &get(n * 2));
        }
    }
    println!("icons written to {}", dir.display());
}
