//! The OpenDTF test chart: one sRGB PNG, 8 × 10 in at 360 ppi, on a
//! transparent page (only the marks print, so no white ink across the
//! whole sheet; the white square is the deliberate white-ink patch), drawn
//! entirely in code (deterministic, no photos, no fonts: a built-in 5 × 7
//! pixel font), to print the same image through OpenDTF and through another
//! RIP and compare.
//!
//!     cargo run --release -p opendtf-rip --example testchart -- out.png [preview.png]
//!
//! Content, top to bottom: the label row; pure primaries and white as solid
//! squares; C, M, Y and K tint ramps (5–100 %); a neutral gray ramp; skin
//! tones light to dark; smooth gray and hue gradients; fine lines and small
//! text from 0.4 to 2 pt, a star target; reversed lines and text on black;
//! an inch ruler to check the print size.

use image::{Rgba, RgbaImage};

/// Pixels per inch.
const PPI: u32 = 360;
const W: u32 = 8 * PPI;
const H: u32 = 10 * PPI;
const VERSION: &str = "v1";

fn inch(v: f32) -> u32 {
    (v * PPI as f32).round() as u32
}

fn rect(img: &mut RgbaImage, x: u32, y: u32, w: u32, h: u32, c: [u8; 3]) {
    for yy in y..(y + h).min(H) {
        for xx in x..(x + w).min(W) {
            img.put_pixel(xx, yy, Rgba([c[0], c[1], c[2], 255]));
        }
    }
}

fn frame(img: &mut RgbaImage, x: u32, y: u32, w: u32, h: u32, t: u32, c: [u8; 3]) {
    rect(img, x, y, w, t, c);
    rect(img, x, y + h - t, w, t, c);
    rect(img, x, y, t, h, c);
    rect(img, x + w - t, y, t, h, c);
}

/// 5 × 7 glyphs, one row per byte (bit 4 = leftmost column).
fn glyph(ch: char) -> [u8; 7] {
    // Lowercase only for the "v" of the version; else uppercase.
    if ch == 'v' {
        return [0, 0, 0x11, 0x11, 0x11, 0x0A, 0x04];
    }
    match ch.to_ascii_uppercase() {
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1E],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x11, 0x19, 0x15, 0x13, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x15, 0x0A],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
        '3' => [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        '.' => [0, 0, 0, 0, 0, 0x0C, 0x0C],
        ',' => [0, 0, 0, 0, 0x0C, 0x04, 0x08],
        ':' => [0, 0x0C, 0x0C, 0, 0x0C, 0x0C, 0],
        '-' => [0, 0, 0, 0x1F, 0, 0, 0],
        '/' => [0x01, 0x01, 0x02, 0x04, 0x08, 0x10, 0x10],
        '%' => [0x18, 0x19, 0x02, 0x04, 0x08, 0x13, 0x03],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        '+' => [0, 0x04, 0x04, 0x1F, 0x04, 0x04, 0],
        '=' => [0, 0, 0x1F, 0, 0x1F, 0, 0],
        '#' => [0x0A, 0x0A, 0x1F, 0x0A, 0x1F, 0x0A, 0x0A],
        '·' => [0, 0, 0, 0x0C, 0x0C, 0, 0],
        '×' => [0, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0],
        _ => [0; 7],
    }
}

/// Text with the 5 × 7 font, each font pixel `s` × `s` image pixels.
/// Returns the width drawn.
fn text(img: &mut RgbaImage, x: u32, y: u32, s: u32, t: &str, c: [u8; 3]) -> u32 {
    let mut cx = x;
    for ch in t.chars() {
        let g = glyph(ch);
        for (r, bits) in g.iter().enumerate() {
            for col in 0..5 {
                if bits >> (4 - col) & 1 == 1 {
                    rect(img, cx + col * s, y + r as u32 * s, s, s, c);
                }
            }
        }
        cx += 6 * s;
    }
    cx - x
}

fn text_w(s: u32, t: &str) -> u32 {
    t.chars().count() as u32 * 6 * s
}

fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    std::array::from_fn(|i| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t).round() as u8)
}

fn hue(h: f32) -> [u8; 3] {
    let f = |n: f32| {
        let k = (n + h * 6.0) % 6.0;
        ((1.0 - (k.min(4.0 - k)).clamp(0.0, 1.0)) * 255.0).round() as u8
    };
    [f(5.0), f(3.0), f(1.0)]
}

const WHITE: [u8; 3] = [255, 255, 255];
const BLACK: [u8; 3] = [0, 0, 0];
const INK: [u8; 3] = [40, 40, 40];

fn section(img: &mut RgbaImage, y: u32, title: &str) {
    text(img, inch(0.3), y, 3, title, INK);
}

pub fn chart() -> RgbaImage {
    // Transparent page: no ink or white where nothing is drawn.
    let mut img = RgbaImage::new(W, H);
    let left = inch(0.3);
    let span = W - 2 * left;

    // Label row.
    text(&mut img, left, inch(0.25), 6, "OPENDTF TEST CHART", BLACK);
    let v = format!("{VERSION} · SRGB · 8 × 10 IN AT 360 PPI · OUR OWN CONTENT, FREE TO PRINT");
    text(&mut img, left, inch(0.25) + 56, 3, &v, INK);
    let note = "PRINT AT 100 %, MIRROR ON";
    let nw = text_w(4, note);
    text(&mut img, W - left - nw, inch(0.25) + 8, 4, note, BLACK);
    rect(&mut img, left, inch(0.62), span, 3, INK);

    // Pure primaries and white, solid squares.
    let y = inch(0.75);
    section(&mut img, y, "PURE COLORS (SRGB)");
    let prim: [(&str, [u8; 3]); 8] = [
        ("C 0,255,255", [0, 255, 255]),
        ("M 255,0,255", [255, 0, 255]),
        ("Y 255,255,0", [255, 255, 0]),
        ("K 0,0,0", [0, 0, 0]),
        ("R 255,0,0", [255, 0, 0]),
        ("G 0,255,0", [0, 255, 0]),
        ("B 0,0,255", [0, 0, 255]),
        ("W 255,255,255", [255, 255, 255]),
    ];
    let cell = span / 8;
    let sq = cell - inch(0.08);
    for (i, (name, c)) in prim.iter().enumerate() {
        let x = left + i as u32 * cell;
        rect(&mut img, x, y + 30, sq, sq, *c);
        if *c == WHITE {
            // The white-ink patch: a thin black outline so it shows.
            frame(&mut img, x, y + 30, sq, sq, 2, BLACK);
        }
        text(&mut img, x, y + 38 + sq, 2, name, INK);
    }

    // Tint ramps, 5–100 %.
    let y = inch(1.9);
    section(&mut img, y, "TINT RAMPS 5-100 %");
    let steps: Vec<f32> = (1..=20).map(|k| k as f32 * 0.05).collect();
    let sw = span / 20;
    let rh = inch(0.22);
    for (r, (name, c)) in prim[..4].iter().enumerate() {
        let yy = y + 30 + r as u32 * (rh + 6);
        for (k, t) in steps.iter().enumerate() {
            rect(
                &mut img,
                left + k as u32 * sw,
                yy,
                sw - 2,
                rh,
                mix(WHITE, *c, *t),
            );
        }
        text(&mut img, inch(0.1), yy + rh / 2 - 10, 3, &name[..1], INK);
    }
    let yy = y + 30 + 4 * (rh + 6);
    for (k, t) in steps.iter().enumerate() {
        let label = format!("{}", (t * 100.0).round() as u32);
        text(&mut img, left + k as u32 * sw + 4, yy, 2, &label, INK);
    }

    // Neutral gray ramp, 0–100 % in 21 steps.
    let y = inch(3.15);
    section(&mut img, y, "NEUTRAL GRAY 0-100 %");
    let gw = span / 21;
    for k in 0..21 {
        let v = 255 - (k as f32 * 255.0 / 20.0).round() as u8;
        rect(
            &mut img,
            left + k * gw,
            y + 30,
            gw - 2,
            inch(0.3),
            [v, v, v],
        );
    }
    frame(
        &mut img,
        left,
        y + 30,
        gw - 2,
        inch(0.3),
        1,
        [200, 200, 200],
    );

    // Skin tones, light to dark.
    let y = inch(3.7);
    section(&mut img, y, "SKIN TONES");
    let skin: [[u8; 3]; 10] = [
        [255, 231, 214],
        [246, 214, 190],
        [236, 192, 160],
        [224, 172, 140],
        [210, 156, 122],
        [198, 134, 100],
        [170, 110, 80],
        [141, 85, 60],
        [110, 66, 46],
        [74, 46, 34],
    ];
    let kw = span / 10;
    for (k, c) in skin.iter().enumerate() {
        let x = left + k as u32 * kw;
        rect(&mut img, x, y + 30, kw - inch(0.05), inch(0.45), *c);
        text(
            &mut img,
            x,
            y + 38 + inch(0.45),
            2,
            &format!("{},{},{}", c[0], c[1], c[2]),
            INK,
        );
    }

    // Smooth gradients.
    let y = inch(4.5);
    section(&mut img, y, "GRADIENTS");
    for x in 0..span {
        let t = x as f32 / (span - 1) as f32;
        let g = (255.0 * (1.0 - t)).round() as u8;
        rect(&mut img, left + x, y + 30, 1, inch(0.3), [g, g, g]);
        rect(
            &mut img,
            left + x,
            y + 30 + inch(0.34),
            1,
            inch(0.3),
            hue(t * 0.999),
        );
        let skin_t = mix([255, 231, 214], [74, 46, 34], t);
        rect(
            &mut img,
            left + x,
            y + 30 + inch(0.68),
            1,
            inch(0.3),
            skin_t,
        );
    }

    // Fine lines, 0.4–2 pt (2 / 4 / 6 / 10 px at 360 ppi), and small text.
    let y = inch(5.65);
    section(&mut img, y, "FINE LINES AND SMALL TEXT 0.4-2 PT");
    let widths = [(2u32, "0.4"), (4, "0.8"), (6, "1.2"), (10, "2")];
    for (g, (wpx, name)) in widths.iter().enumerate() {
        let gx = left + g as u32 * inch(1.2);
        // Vertical lines, gaps equal to the width.
        for k in 0..8 {
            rect(&mut img, gx + k * 2 * wpx, y + 34, *wpx, inch(0.6), BLACK);
        }
        // Horizontal lines.
        for k in 0..8 {
            rect(
                &mut img,
                gx,
                y + 34 + inch(0.68) + k * 2 * wpx,
                inch(0.6),
                *wpx,
                BLACK,
            );
        }
        text(
            &mut img,
            gx,
            y + 40 + inch(1.4),
            2,
            &format!("{name} PT"),
            INK,
        );
    }
    // Small text: font pixel 1 / 2 / 3 px (cap height ≈ 1.4 / 2.8 / 4.2 pt).
    let tx = left + inch(4.55);
    for (k, s) in [1u32, 2, 3].iter().enumerate() {
        text(
            &mut img,
            tx,
            y + 34 + k as u32 * inch(0.32),
            *s,
            "THE QUICK BROWN FOX 0123456789",
            BLACK,
        );
    }
    // Star target: 36 black wedges, radius 0.55 in.
    let (cx, cy, r) = (left + inch(6.85), y + 34 + inch(0.75), inch(0.5) as f32);
    for yy in (cy - r as u32)..(cy + r as u32) {
        for xx in (cx - r as u32)..(cx + r as u32) {
            let (dx, dy) = (xx as f32 + 0.5 - cx as f32, yy as f32 + 0.5 - cy as f32);
            let d = (dx * dx + dy * dy).sqrt();
            if d < r && d > 3.0 {
                let a = dy.atan2(dx) + std::f32::consts::PI;
                if ((a / (2.0 * std::f32::consts::PI) * 72.0) as u32).is_multiple_of(2) {
                    img.put_pixel(xx, yy, Rgba([0, 0, 0, 255]));
                }
            }
        }
    }

    // Reversed on black: the white layer's fine detail.
    let y = inch(7.35);
    section(&mut img, y, "REVERSED ON BLACK");
    rect(&mut img, left, y + 30, span, inch(1.1), BLACK);
    for (g, (wpx, name)) in widths.iter().enumerate() {
        let gx = left + inch(0.15) + g as u32 * inch(1.2);
        for k in 0..8 {
            rect(
                &mut img,
                gx + k * 2 * wpx,
                y + 30 + inch(0.12),
                *wpx,
                inch(0.6),
                WHITE,
            );
        }
        text(
            &mut img,
            gx,
            y + 30 + inch(0.82),
            2,
            &format!("{name} PT"),
            WHITE,
        );
    }
    for (k, s) in [1u32, 2, 3].iter().enumerate() {
        text(
            &mut img,
            left + inch(5.0),
            y + 30 + inch(0.15) + k as u32 * inch(0.28),
            *s,
            "THE QUICK BROWN FOX",
            WHITE,
        );
    }

    // Inch ruler (the printed chart is 8 in wide: check with a ruler).
    let y = inch(8.75);
    section(&mut img, y, "INCHES (8 IN AT 100 %)");
    rect(&mut img, 0, y + 70, W, 3, BLACK);
    for k in 0..=32 {
        let x = (k * W / 32).min(W - 3);
        let tall = if k % 4 == 0 {
            inch(0.25)
        } else if k % 2 == 0 {
            inch(0.16)
        } else {
            inch(0.1)
        };
        rect(&mut img, x, y + 70, 3, tall, BLACK);
        if k % 4 == 0 && k > 0 && k < 32 {
            text(
                &mut img,
                x + 8,
                y + 70 + inch(0.12),
                3,
                &format!("{}", k / 4),
                BLACK,
            );
        }
    }
    // Footer.
    let f = format!("OPENDTF.DEV · TEST CHART {VERSION}");
    text(&mut img, left, H - inch(0.35), 3, &f, INK);
    img
}

/// Write `img` as an 8-bit sRGB PNG tagged 360 ppi.
pub fn save(img: &RgbaImage, path: &std::path::Path) -> std::io::Result<()> {
    let f = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut e = png::Encoder::new(f, img.width(), img.height());
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    e.set_pixel_dims(Some(png::PixelDimensions {
        xppu: (PPI as f64 / 0.0254).round() as u32,
        yppu: (PPI as f64 / 0.0254).round() as u32,
        unit: png::Unit::Meter,
    }));
    let mut w = e.write_header().map_err(std::io::Error::other)?;
    w.write_image_data(img.as_raw())
        .map_err(std::io::Error::other)?;
    Ok(())
}

/// The chart over a mid-gray checkerboard, so the transparent page shows
/// (a preview, not for printing).
pub fn preview(img: &RgbaImage) -> RgbaImage {
    RgbaImage::from_fn(W, H, |x, y| {
        let p = img.get_pixel(x, y).0;
        let bg = if ((x / 36) + (y / 36)) % 2 == 0 {
            128.0
        } else {
            150.0
        };
        let a = p[3] as f32 / 255.0;
        let m = |i: usize| (p[i] as f32 * a + bg * (1.0 - a)).round() as u8;
        Rgba([m(0), m(1), m(2), 255])
    })
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out = args
        .get(1)
        .cloned()
        .unwrap_or_else(|| format!("opendtf-test-chart-{VERSION}.png"));
    let img = chart();
    save(&img, std::path::Path::new(&out)).expect("write the chart");
    if let Some(p) = args.get(2) {
        preview(&img).save(p).expect("write the preview");
    }
    eprintln!(
        "{out}: {} × {} px, {} × {} in at {PPI} ppi",
        W,
        H,
        W / PPI,
        H / PPI
    );
}
