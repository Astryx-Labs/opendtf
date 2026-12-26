//! The LPI test sheet: a generated 11 × 4 in strip that shows which screen
//! frequencies a film, powder and press hold.
//!
//! Six columns (15, 25, 35, 45, 55 and 65 lpi) by four rows (5, 25, 50 and
//! 80 % tone) of halftone patches in one dot shape and angle, labeled, plus
//! a solid box with thin inset outlines to check that color sits on its
//! white (with Black on a white underbase the outlines are white ink alone,
//! so a shifted color layer shows as black over them or a gap beside them).
//!
//! Everything is drawn here from geometry (no image files): patches are
//! screened in physical units, so the strip is the same at any resolution,
//! including the printer's own 720 × 1440 dpi (non-square pixels).

use image::RgbaImage;

use crate::art_halftone::Pattern;

/// The strip's size, inches.
pub const WIDTH_IN: f32 = 11.0;
pub const HEIGHT_IN: f32 = 4.0;
/// The columns' screen frequencies.
pub const LPIS: [f32; 6] = [15.0, 25.0, 35.0, 45.0, 55.0, 65.0];
/// The rows' tones (dot area).
pub const TONES: [f32; 4] = [0.05, 0.25, 0.50, 0.80];
/// The angles offered.
pub const ANGLES: [f32; 2] = [22.5, 45.0];

/// What the patches print with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Ink {
    /// Black dots on a white underbase (the usual DTF print).
    #[default]
    BlackOnWhite,
    /// White ink only (the underbase's own dots).
    WhiteOnly,
    /// CMYK ink only, no white.
    CmykGray,
}

impl Ink {
    pub const ALL: [Ink; 3] = [Ink::BlackOnWhite, Ink::WhiteOnly, Ink::CmykGray];

    pub fn name(self) -> &'static str {
        match self {
            Ink::BlackOnWhite => "Black on a white underbase",
            Ink::WhiteOnly => "White only",
            Ink::CmykGray => "CMYK gray",
        }
    }

    /// The color of the dots, labels and box.
    pub fn color(self) -> [u8; 4] {
        match self {
            Ink::WhiteOnly => [255, 255, 255, 255],
            Ink::BlackOnWhite | Ink::CmykGray => [0, 0, 0, 255],
        }
    }

    /// The alignment box's inset outlines: white ink alone on the black
    /// box (Black on white), else a clear line.
    fn mark(self) -> [u8; 4] {
        match self {
            Ink::BlackOnWhite => [255, 255, 255, 255],
            _ => [0, 0, 0, 0],
        }
    }

    fn label(self) -> &'static str {
        match self {
            Ink::BlackOnWhite => "BLACK ON WHITE",
            Ink::WhiteOnly => "WHITE ONLY",
            Ink::CmykGray => "CMYK, NO WHITE",
        }
    }
}

/// The test's settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LpiTest {
    /// The dot shape (an AM screen: FM has no frequency to test).
    pub pattern: Pattern,
    pub angle_deg: f32,
    pub ink: Ink,
}

impl Default for LpiTest {
    fn default() -> Self {
        Self {
            pattern: Pattern::Dots,
            angle_deg: ANGLES[0],
            ink: Ink::BlackOnWhite,
        }
    }
}

/// One halftone patch: where (inches, `[x, y, w, h]`), its frequency and
/// tone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Patch {
    pub rect: [f32; 4],
    pub lpi: f32,
    pub tone: f32,
}

// Layout, inches.
const COL_X0: f32 = 1.0;
const COL_PITCH: f32 = 1.4;
const COL_W: f32 = 1.3;
const ROW_Y0: f32 = 0.75;
const ROW_PITCH: f32 = 0.8;
const ROW_H: f32 = 0.7;
/// Capital height of the labels.
const CAP: f32 = 0.12;

/// Every patch, column by column.
pub fn patches() -> Vec<Patch> {
    let mut v = Vec::new();
    for (c, &lpi) in LPIS.iter().enumerate() {
        for (r, &tone) in TONES.iter().enumerate() {
            v.push(Patch {
                rect: [
                    COL_X0 + c as f32 * COL_PITCH,
                    ROW_Y0 + r as f32 * ROW_PITCH,
                    COL_W,
                    ROW_H,
                ],
                lpi,
                tone,
            });
        }
    }
    v
}

/// The alignment box, inches.
pub fn align_box() -> [f32; 4] {
    [9.55, ROW_Y0, 1.2, 1.2]
}

/// A filled rectangle in device pixels: x0, y0, x1, y1 (exclusive), color.
type Fill = ([u32; 4], [u8; 4]);

/// Inches → device pixel rectangle on a `w` × `h` image.
fn px_rect(r: [f32; 4], dx: f32, dy: f32, w: u32, h: u32) -> [u32; 4] {
    let x0 = (r[0] * dx).round().clamp(0.0, w as f32) as u32;
    let y0 = (r[1] * dy).round().clamp(0.0, h as f32) as u32;
    let x1 = ((r[0] + r[2]) * dx).round().clamp(0.0, w as f32) as u32;
    let y1 = ((r[1] + r[3]) * dy).round().clamp(0.0, h as f32) as u32;
    [x0, y0, x1.max(x0), y1.max(y0)]
}

/// Draw the test strip at `dpi_x` × `dpi_y`: transparent film with the
/// patches, labels and the alignment box in the ink's color.
pub fn render(t: &LpiTest, dpi_x: f32, dpi_y: f32) -> RgbaImage {
    let (dx, dy) = (dpi_x.max(1.0), dpi_y.max(1.0));
    let w = (WIDTH_IN * dx).round().max(1.0) as u32;
    let h = (HEIGHT_IN * dy).round().max(1.0) as u32;
    let ink = t.ink.color();
    let mut fills: Vec<Fill> = Vec::new();
    let mut text = |s: &str, x: f32, y: f32, cap: f32| {
        for r in text_rects(s, x, y, cap) {
            fills.push((px_rect(r, dx, dy, w, h), ink));
        }
    };
    // Title, column and row labels.
    text(
        &format!(
            "OPENDTF LPI TEST  {}  {}°  {}",
            t.pattern.name().to_uppercase(),
            fmt_angle(t.angle_deg),
            t.ink.label()
        ),
        0.25,
        0.15,
        CAP,
    );
    for (c, lpi) in LPIS.iter().enumerate() {
        let s = format!("{lpi:.0} LPI");
        let x = COL_X0 + c as f32 * COL_PITCH + (COL_W - text_width(&s, CAP)) / 2.0;
        text(&s, x, ROW_Y0 - 0.25, CAP);
    }
    for (r, tone) in TONES.iter().enumerate() {
        let y = ROW_Y0 + r as f32 * ROW_PITCH + (ROW_H - CAP) / 2.0;
        text(&format!("{:.0}%", tone * 100.0), 0.3, y, CAP);
    }
    // The alignment box: solid, with two thin inset outlines.
    let b = align_box();
    let mut box_fills = vec![(px_rect(b, dx, dy, w, h), ink)];
    for (inset, line) in [(0.2f32, 0.02f32), (0.4, 0.01)] {
        let [x, y, bw, bh] = [
            b[0] + inset,
            b[1] + inset,
            b[2] - 2.0 * inset,
            b[3] - 2.0 * inset,
        ];
        for r in [
            [x, y, bw, line],
            [x, y + bh - line, bw, line],
            [x, y, line, bh],
            [x + bw - line, y, line, bh],
        ] {
            box_fills.push((px_rect(r, dx, dy, w, h), t.ink.mark()));
        }
    }
    text(
        "ALIGN",
        b[0] + (b[2] - text_width("ALIGN", CAP)) / 2.0,
        b[1] + b[3] + 0.12,
        CAP,
    );
    let mut fills_all = box_fills;
    fills_all.extend(fills);

    let patches: Vec<(Patch, [u32; 4])> = patches()
        .into_iter()
        .map(|p| (p, px_rect(p.rect, dx, dy, w, h)))
        .collect();
    let (sin, cos) = t.angle_deg.to_radians().sin_cos();
    let pattern = t.pattern;

    let mut out = RgbaImage::new(w, h);
    let row_bytes = w as usize * 4;
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(16);
    let rows_per = (h as usize).div_ceil(threads).max(1);
    let draw_rows = |y0: usize, buf: &mut [u8]| {
        for (k, line) in buf.chunks_exact_mut(row_bytes).enumerate() {
            let y = (y0 + k) as u32;
            let yi = (y as f32 + 0.5) / dy;
            for (p, r) in &patches {
                if y < r[1] || y >= r[3] {
                    continue;
                }
                for x in r[0]..r[2] {
                    let xi = (x as f32 + 0.5) / dx;
                    let u = (xi * cos + yi * sin) * p.lpi;
                    let v = (-xi * sin + yi * cos) * p.lpi;
                    if pattern.threshold(u - u.floor() - 0.5, v - v.floor() - 0.5) < p.tone {
                        let i = x as usize * 4;
                        line[i..i + 4].copy_from_slice(&ink);
                    }
                }
            }
            for (r, color) in &fills_all {
                if y < r[1] || y >= r[3] {
                    continue;
                }
                for x in r[0]..r[2] {
                    let i = x as usize * 4;
                    line[i..i + 4].copy_from_slice(color);
                }
            }
        }
    };
    std::thread::scope(|scope| {
        for (n, chunk) in out.chunks_mut(rows_per * row_bytes).enumerate() {
            let draw_rows = &draw_rows;
            scope.spawn(move || draw_rows(n * rows_per, chunk));
        }
    });
    out
}

fn fmt_angle(a: f32) -> String {
    if (a - a.round()).abs() < 0.01 {
        format!("{a:.0}")
    } else {
        format!("{a:.1}")
    }
}

// ── a small built-in font (5 × 7) ─────────────────────────────────────

/// Columns of each glyph, top row first, 5 bits each (bit 4 = left).
fn glyph(c: char) -> [u8; 7] {
    match c {
        '0' => [0x0e, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0e],
        '1' => [0x04, 0x0c, 0x04, 0x04, 0x04, 0x04, 0x0e],
        '2' => [0x0e, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1f],
        '3' => [0x1f, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0e],
        '4' => [0x02, 0x06, 0x0a, 0x12, 0x1f, 0x02, 0x02],
        '5' => [0x1f, 0x10, 0x1e, 0x01, 0x01, 0x11, 0x0e],
        '6' => [0x06, 0x08, 0x10, 0x1e, 0x11, 0x11, 0x0e],
        '7' => [0x1f, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0e, 0x11, 0x11, 0x0e, 0x11, 0x11, 0x0e],
        '9' => [0x0e, 0x11, 0x11, 0x0f, 0x01, 0x02, 0x0c],
        'A' => [0x0e, 0x11, 0x11, 0x1f, 0x11, 0x11, 0x11],
        'B' => [0x1e, 0x11, 0x11, 0x1e, 0x11, 0x11, 0x1e],
        'C' => [0x0e, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0e],
        'D' => [0x1c, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1c],
        'E' => [0x1f, 0x10, 0x10, 0x1e, 0x10, 0x10, 0x1f],
        'F' => [0x1f, 0x10, 0x10, 0x1e, 0x10, 0x10, 0x10],
        'G' => [0x0e, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0f],
        'H' => [0x11, 0x11, 0x11, 0x1f, 0x11, 0x11, 0x11],
        'I' => [0x0e, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0e],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0c],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1f],
        'M' => [0x11, 0x1b, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x11, 0x19, 0x15, 0x13, 0x11, 0x11],
        'O' => [0x0e, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0e],
        'P' => [0x1e, 0x11, 0x11, 0x1e, 0x10, 0x10, 0x10],
        'Q' => [0x0e, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0d],
        'R' => [0x1e, 0x11, 0x11, 0x1e, 0x14, 0x12, 0x11],
        'S' => [0x0f, 0x10, 0x10, 0x0e, 0x01, 0x01, 0x1e],
        'T' => [0x1f, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0e],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0a, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x15, 0x0a],
        'X' => [0x11, 0x11, 0x0a, 0x04, 0x0a, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x11, 0x0a, 0x04, 0x04, 0x04],
        'Z' => [0x1f, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1f],
        '%' => [0x18, 0x19, 0x02, 0x04, 0x08, 0x13, 0x03],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0c, 0x0c],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x0c, 0x04, 0x08],
        '-' => [0x00, 0x00, 0x00, 0x1f, 0x00, 0x00, 0x00],
        '/' => [0x00, 0x01, 0x02, 0x04, 0x08, 0x10, 0x00],
        ':' => [0x00, 0x0c, 0x0c, 0x00, 0x0c, 0x0c, 0x00],
        '°' => [0x0c, 0x12, 0x12, 0x0c, 0x00, 0x00, 0x00],
        _ => [0; 7],
    }
}

/// Width of `s` at capital height `cap`, inches.
pub(crate) fn text_width(s: &str, cap: f32) -> f32 {
    let n = s.chars().count() as f32;
    (n * 6.0 - 1.0).max(0.0) * cap / 7.0
}

/// The lit cells of `s` set at (`x`, `y`) (top-left, inches) as rectangles.
pub(crate) fn text_rects(s: &str, x: f32, y: f32, cap: f32) -> Vec<[f32; 4]> {
    let u = cap / 7.0;
    let mut v = Vec::new();
    for (i, c) in s.chars().enumerate() {
        let gx = x + i as f32 * 6.0 * u;
        for (row, bits) in glyph(c).iter().enumerate() {
            for col in 0..5 {
                if bits & (0x10 >> col) != 0 {
                    v.push([gx + col as f32 * u, y + row as f32 * u, u, u]);
                }
            }
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Share of opaque pixels in an inch rectangle, shrunk by `m` inches.
    fn share(img: &RgbaImage, r: [f32; 4], dx: f32, dy: f32, m: f32) -> f32 {
        let [x0, y0, x1, y1] = px_rect(
            [r[0] + m, r[1] + m, r[2] - 2.0 * m, r[3] - 2.0 * m],
            dx,
            dy,
            img.width(),
            img.height(),
        );
        let mut on = 0u64;
        for y in y0..y1 {
            for x in x0..x1 {
                on += (img.get_pixel(x, y).0[3] == 255) as u64;
            }
        }
        on as f32 / ((x1 - x0) as u64 * (y1 - y0) as u64) as f32
    }

    #[test]
    fn the_strip_is_11_by_4_inches_at_the_printers_resolution() {
        let img = render(&LpiTest::default(), 720.0, 1440.0);
        assert_eq!(img.dimensions(), (7920, 5760));
        // Six columns of four tones, inside the strip, not overlapping.
        let p = patches();
        assert_eq!(p.len(), 24);
        let mut cols: Vec<i32> = p.iter().map(|p| (p.lpi * 10.0) as i32).collect();
        cols.dedup();
        assert_eq!(cols.len(), 6, "six frequencies");
        assert_eq!(LPIS, [15.0, 25.0, 35.0, 45.0, 55.0, 65.0]);
        for a in &p {
            let [x, y, w, h] = a.rect;
            assert!(x >= 0.0 && y >= 0.0 && x + w <= WIDTH_IN && y + h <= HEIGHT_IN);
            for b in &p {
                if a != b {
                    let apart = a.rect[0] + a.rect[2] <= b.rect[0]
                        || b.rect[0] + b.rect[2] <= a.rect[0]
                        || a.rect[1] + a.rect[3] <= b.rect[1]
                        || b.rect[1] + b.rect[3] <= a.rect[1];
                    assert!(apart, "{a:?} {b:?}");
                }
            }
        }
        let b = align_box();
        assert!(b[0] > p.iter().map(|p| p.rect[0] + p.rect[2]).fold(0.0, f32::max));
        assert!(b[0] + b[2] <= WIDTH_IN);
        // Every patch prints about its tone, at every frequency (non-square
        // pixels included).
        for a in &p {
            let s = share(&img, a.rect, 720.0, 1440.0, 0.05);
            assert!((s - a.tone).abs() < 0.03, "{a:?}: {s}");
        }
        // The box is solid around its white inset lines.
        let s = share(&img, b, 720.0, 1440.0, 0.05);
        assert!(s > 0.99, "{s}");
    }

    #[test]
    fn every_shape_and_angle_draws_its_columns() {
        for pattern in Pattern::ALL {
            for angle_deg in ANGLES {
                let t = LpiTest {
                    pattern,
                    angle_deg,
                    ink: Ink::BlackOnWhite,
                };
                let img = render(&t, 150.0, 150.0);
                assert_eq!(img.dimensions(), (1650, 600));
                for a in patches().iter().filter(|a| a.lpi <= 35.0) {
                    let s = share(&img, a.rect, 150.0, 150.0, 0.05);
                    assert!((s - a.tone).abs() < 0.06, "{t:?} {a:?}: {s}");
                }
            }
        }
        // The angle changes the patches.
        let a = render(&LpiTest::default(), 100.0, 100.0);
        let b = render(
            &LpiTest {
                angle_deg: 45.0,
                ..Default::default()
            },
            100.0,
            100.0,
        );
        assert_ne!(a, b);
    }

    #[test]
    fn black_on_white_has_a_white_underbase_and_white_only_is_white_ink() {
        use crate::underbase::{UnderbaseOptions, WhiteMode, white_plane};
        let opt = UnderbaseOptions::default();
        let t = LpiTest::default();
        let img = render(&t, 144.0, 144.0);
        let white = white_plane(&img, WhiteMode::UnderColor, None, &opt);
        let lit = white.data.iter().filter(|v| **v > 0).count();
        assert!(lit > 10_000, "white under the dots: {lit}");
        // The color is black; the alignment marks are white color on the box.
        assert!(img.pixels().any(|p| p.0 == [0, 0, 0, 255]));
        let b = align_box();
        let mark = px_rect(
            [b[0] + 0.2, b[1] + 0.5, 0.02, 0.1],
            144.0,
            144.0,
            img.width(),
            img.height(),
        );
        assert_eq!(img.get_pixel(mark[0], mark[1]).0, [255, 255, 255, 255]);
        // White only: every printed pixel is white.
        let w = render(
            &LpiTest {
                ink: Ink::WhiteOnly,
                ..t
            },
            72.0,
            72.0,
        );
        assert!(
            w.pixels()
                .all(|p| p.0[3] == 0 || p.0 == [255, 255, 255, 255])
        );
        assert!(w.pixels().any(|p| p.0[3] == 255));
        // Only solid or clear pixels in every ink.
        for ink in Ink::ALL {
            let img = render(&LpiTest { ink, ..t }, 72.0, 72.0);
            assert!(
                img.pixels().all(|p| p.0[3] == 0 || p.0[3] == 255),
                "{ink:?}"
            );
        }
    }

    #[test]
    fn labels_use_the_built_in_font() {
        for c in "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ%.-/:°".chars() {
            assert!(glyph(c).iter().any(|r| *r != 0), "{c}");
            assert!(glyph(c).iter().all(|r| *r < 0x20), "{c}");
        }
        assert!(text_rects("15 LPI", 0.0, 0.0, 0.12).len() > 20);
        assert!((text_width("AB", 0.7) - 1.1).abs() < 1e-6);
        assert_eq!(fmt_angle(22.5), "22.5");
        assert_eq!(fmt_angle(45.0), "45");
    }
}
