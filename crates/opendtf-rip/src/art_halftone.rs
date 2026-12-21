//! Artistic halftone: a design effect, not the printer's dot conversion
//! (that lives in [`crate::halftone`]).
//!
//! Turns artwork into a coarse, visible amplitude-modulated screen of dots,
//! lines, crosses or squares so the garment shows through between them.
//!
//! How it works:
//! 1. Coordinates are rotated by the screen angle and divided into square
//!    cells of `px_per_inch / lpi` source pixels.
//! 2. Each cell's coverage is the average darkness of the source under it,
//!    where darkness = (1 − luminance) × alpha.
//! 3. Each pattern has a threshold function over the cell whose area below a
//!    value `c` is exactly `c`, so a cell with coverage `c` lights up a shape
//!    whose area is `c` of the cell (circle, band, cross or square).
//! 4. Every output pixel is tested at 2 × 2 sub-samples for light
//!    anti-aliasing. Where the screen is on, the source color shows; where it
//!    is off the pixel is clear (knockout) or opaque white.
//!
//! When the source is low resolution compared with the screen (cells under
//! [`MIN_CELL_PX`] pixels), the output is rendered at an integer multiple of
//! the source size so the dots stay round. The aspect ratio never changes.

use image::{Rgba, RgbaImage};

/// Cells smaller than this many output pixels are upscaled.
pub const MIN_CELL_PX: f32 = 12.0;
/// Largest integer upscale factor.
const MAX_SCALE: u32 = 8;
/// Upscaling never grows the output past this many pixels.
const MAX_OUT_PX: u64 = 48_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "lowercase")
)]
pub enum Pattern {
    #[default]
    Dots,
    Lines,
    Cross,
    Grid,
}

impl Pattern {
    pub const ALL: [Pattern; 4] = [Pattern::Dots, Pattern::Lines, Pattern::Cross, Pattern::Grid];

    /// Index 0..3 = Dots, Lines, Cross, Grid (out of range → Dots).
    pub fn from_index(i: usize) -> Self {
        Self::ALL.get(i).copied().unwrap_or_default()
    }

    /// Threshold at a point in the cell, `x`, `y` in −0.5..0.5 from the centre.
    /// The area of the cell where `threshold < c` is `c`.
    pub(crate) fn threshold(self, x: f32, y: f32) -> f32 {
        match self {
            Pattern::Dots => disc_area(x.hypot(y)),
            Pattern::Lines => 2.0 * y.abs(),
            Pattern::Cross => {
                let w = (2.0 * x.abs()).min(2.0 * y.abs());
                2.0 * w - w * w
            }
            Pattern::Grid => {
                let s = (2.0 * x.abs()).max(2.0 * y.abs());
                s * s
            }
        }
    }
}

/// Area of a disc of radius `r` clipped to the unit cell centred on it.
fn disc_area(r: f32) -> f32 {
    if r <= 0.5 {
        std::f32::consts::PI * r * r
    } else if r >= std::f32::consts::FRAC_1_SQRT_2 {
        1.0
    } else {
        // Disc minus the four circular segments that stick out of the cell.
        let seg = r * r * (0.5 / r).acos() - 0.5 * (r * r - 0.25).sqrt();
        (std::f32::consts::PI * r * r - 4.0 * seg).min(1.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(default)
)]
pub struct ArtHalftone {
    pub pattern: Pattern,
    /// Screen frequency in lines (cells) per inch.
    pub lpi: f32,
    /// Screen angle in degrees.
    pub angle_deg: f32,
    /// Off areas become transparent (garment shows, no underbase) instead of white.
    pub knockout: bool,
    /// Resolution of the source image as placed.
    pub px_per_inch: f32,
    /// Dot size follows the art's lightness instead of its darkness: for dark
    /// shirts (with knock-out, the shirt fills the dark parts, so the bright
    /// parts get the big dots).
    pub from_light: bool,
}

impl Default for ArtHalftone {
    fn default() -> Self {
        Self {
            pattern: Pattern::Dots,
            lpi: 35.0,
            angle_deg: 22.0,
            knockout: true,
            px_per_inch: 300.0,
            from_light: false,
        }
    }
}

/// Integer factor the output is rendered at relative to the source.
pub fn output_scale(width: u32, height: u32, opts: &ArtHalftone) -> u32 {
    let cell = cell_px(opts);
    let mut s = ((MIN_CELL_PX / cell).ceil() as u32).clamp(1, MAX_SCALE);
    while s > 1 && width as u64 * height as u64 * (s as u64).pow(2) > MAX_OUT_PX {
        s -= 1;
    }
    s
}

/// Cell size in source pixels.
fn cell_px(opts: &ArtHalftone) -> f32 {
    (opts.px_per_inch.max(1.0) / opts.lpi.max(0.1)).max(1.0)
}

/// A pixel's screen coverage: its darkness (or, `from_light`, its lightness)
/// times its alpha.
#[inline]
fn tone(p: &Rgba<u8>, from_light: bool) -> f32 {
    let [r, g, b, a] = p.0;
    let lum = ((0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32) / 255.0).clamp(0.0, 1.0);
    let v = if from_light { lum } else { 1.0 - lum };
    v * a as f32 / 255.0
}

/// Apply the artistic halftone. The result is the source size times
/// [`output_scale`]; it keeps the source color where the screen is on.
pub fn apply(img: &RgbaImage, opts: &ArtHalftone) -> RgbaImage {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return img.clone();
    }
    let scale = output_scale(w, h, opts);
    let (ow, oh) = (w * scale, h * scale);
    let cell = cell_px(opts);
    let (sin, cos) = opts.angle_deg.to_radians().sin_cos();
    // Source pixel coords → cell coords (u, v).
    let to_cell = |x: f32, y: f32| ((x * cos + y * sin) / cell, (-x * sin + y * cos) / cell);

    // Bounds of the cell grid over the rotated image.
    let corners = [
        (0.0, 0.0),
        (w as f32, 0.0),
        (0.0, h as f32),
        (w as f32, h as f32),
    ];
    let (mut u0, mut v0, mut u1, mut v1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for (x, y) in corners {
        let (u, v) = to_cell(x, y);
        u0 = u0.min(u);
        v0 = v0.min(v);
        u1 = u1.max(u);
        v1 = v1.max(v);
    }
    let (cu0, cv0) = (u0.floor() as i64 - 1, v0.floor() as i64 - 1);
    let gw = (u1.ceil() as i64 + 1 - cu0 + 1) as usize;
    let gh = (v1.ceil() as i64 + 1 - cv0 + 1) as usize;

    // Coverage per cell: mean darkness over an n × n grid of samples
    // (samples off the image count as nothing).
    let n = ((cell / 2.0).ceil() as usize).clamp(3, 8);
    let mut cov = vec![0f32; gw * gh];
    for (gi, c) in cov.iter_mut().enumerate() {
        let (cu, cv) = ((gi % gw) as i64 + cu0, (gi / gw) as i64 + cv0);
        let mut sum = 0.0;
        for k in 0..n {
            for l in 0..n {
                let u = (cu as f32 + (k as f32 + 0.5) / n as f32) * cell;
                let v = (cv as f32 + (l as f32 + 0.5) / n as f32) * cell;
                let (x, y) = (u * cos - v * sin, u * sin + v * cos);
                if x >= 0.0 && y >= 0.0 && x < w as f32 && y < h as f32 {
                    sum += tone(img.get_pixel(x as u32, y as u32), opts.from_light);
                }
            }
        }
        *c = sum / (n * n) as f32;
    }

    let mut out = RgbaImage::new(ow, oh);
    let row_bytes = ow as usize * 4;
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(16);
    let rows_per = (oh as usize).div_ceil(threads).max(1);
    let inv = 1.0 / scale as f32;
    let render_rows = |y0: usize, buf: &mut [u8]| {
        for (dy, line) in buf.chunks_exact_mut(row_bytes).enumerate() {
            let oy = (y0 + dy) as u32;
            for ox in 0..ow {
                let src = *img.get_pixel(ox / scale, oy / scale);
                let [r, g, b, a] = src.0;
                if a == 0 {
                    continue; // stays fully transparent
                }
                let mut on = 0u32;
                for (sx, sy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                    let (u, v) = to_cell((ox as f32 + sx) * inv, (oy as f32 + sy) * inv);
                    let (fu, fv) = (u.floor(), v.floor());
                    let (gx, gy) = (fu as i64 - cu0, fv as i64 - cv0);
                    let c = if (0..gw as i64).contains(&gx) && (0..gh as i64).contains(&gy) {
                        cov[gy as usize * gw + gx as usize]
                    } else {
                        0.0
                    };
                    if opts.pattern.threshold(u - fu - 0.5, v - fv - 0.5) < c {
                        on += 1;
                    }
                }
                let f = on as f32 / 4.0;
                let px = if opts.knockout {
                    // Hard alpha for print: in DTF any non-zero alpha gets a full
                    // white underbase, so soft (anti-aliased) dot edges would
                    // print a white halo. A pixel is on when ≥ half its
                    // sub-samples hit a dot; exact ties alternate on a
                    // checkerboard so average coverage stays unbiased.
                    let hit = on > 2 || (on == 2 && (ox + oy).is_multiple_of(2));
                    [r, g, b, if hit { a } else { 0 }]
                } else {
                    let mix = |s: u8| (255.0 + (s as f32 - 255.0) * f).round() as u8;
                    [mix(r), mix(g), mix(b), a]
                };
                let i = ox as usize * 4;
                line[i..i + 4].copy_from_slice(&px);
            }
        }
    };
    std::thread::scope(|scope| {
        for (t, chunk) in out.chunks_mut(rows_per * row_bytes).enumerate() {
            let render_rows = &render_rows;
            scope.spawn(move || render_rows(t * rows_per, chunk));
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(w: u32, h: u32, px: [u8; 4]) -> RgbaImage {
        RgbaImage::from_pixel(w, h, Rgba(px))
    }

    fn opts(pattern: Pattern, angle: f32) -> ArtHalftone {
        ArtHalftone {
            pattern,
            lpi: 20.0,
            angle_deg: angle,
            knockout: true,
            px_per_inch: 300.0, // 15 px cells, no upscale
            from_light: false,
        }
    }

    /// Mean alpha over the central region, 0..1.
    fn coverage(img: &RgbaImage, margin: u32) -> f32 {
        let (w, h) = img.dimensions();
        let (mut sum, mut n) = (0.0, 0.0);
        for y in margin..h - margin {
            for x in margin..w - margin {
                sum += img.get_pixel(x, y).0[3] as f32 / 255.0;
                n += 1.0;
            }
        }
        sum / n
    }

    #[test]
    fn half_gray_gives_half_coverage() {
        let img = flat(300, 300, [128, 128, 128, 255]);
        for p in Pattern::ALL {
            for angle in [0.0, 45.0] {
                let out = apply(&img, &opts(p, angle));
                assert_eq!(out.dimensions(), (300, 300));
                let c = coverage(&out, 30);
                assert!((c - 0.5).abs() < 0.04, "{p:?} @ {angle}°: {c}");
            }
        }
    }

    #[test]
    fn white_gives_no_dots() {
        let img = flat(200, 200, [255, 255, 255, 255]);
        for p in Pattern::ALL {
            let out = apply(&img, &opts(p, 22.0));
            assert!(out.pixels().all(|p| p.0[3] == 0), "{p:?}");
            let o = ArtHalftone {
                knockout: false,
                ..opts(p, 22.0)
            };
            let out = apply(&img, &o);
            assert!(out.pixels().all(|p| p.0 == [255, 255, 255, 255]), "{p:?}");
        }
    }

    #[test]
    fn transparency_is_preserved() {
        let img = RgbaImage::from_fn(120, 120, |x, _| {
            if x < 60 {
                Rgba([0, 0, 0, 0])
            } else {
                Rgba([20, 40, 200, 255])
            }
        });
        for knockout in [true, false] {
            let out = apply(
                &img,
                &ArtHalftone {
                    knockout,
                    ..opts(Pattern::Dots, 30.0)
                },
            );
            for (x, _, p) in out.enumerate_pixels() {
                if x < 60 {
                    assert_eq!(p.0[3], 0);
                }
            }
            // The opaque half has some ink in the source color.
            assert!(out.pixels().any(|p| p.0 == [20, 40, 200, 255]));
        }
    }

    #[test]
    fn angle_changes_output() {
        let img = flat(150, 150, [100, 100, 100, 255]);
        let a = apply(&img, &opts(Pattern::Lines, 0.0));
        let b = apply(&img, &opts(Pattern::Lines, 30.0));
        assert_ne!(a, b);
    }

    #[test]
    fn low_resolution_sources_are_upscaled() {
        let img = flat(50, 40, [0, 0, 0, 255]);
        let o = ArtHalftone {
            px_per_inch: 40.0, // 2 px cells
            ..opts(Pattern::Dots, 0.0)
        };
        let out = apply(&img, &o);
        assert_eq!(out.dimensions(), (300, 240));
    }

    #[test]
    fn thresholds_have_matching_area() {
        // Integrate each threshold over a fine grid: the share of the cell
        // below c must be c.
        for p in Pattern::ALL {
            for c in [0.1f32, 0.5, 0.9] {
                let n = 400;
                let mut on = 0;
                for j in 0..n {
                    for i in 0..n {
                        let x = (i as f32 + 0.5) / n as f32 - 0.5;
                        let y = (j as f32 + 0.5) / n as f32 - 0.5;
                        if p.threshold(x, y) < c {
                            on += 1;
                        }
                    }
                }
                let a = on as f32 / (n * n) as f32;
                assert!((a - c).abs() < 0.01, "{p:?} c={c}: {a}");
            }
        }
    }

    #[test]
    fn dots_from_light_areas_invert_the_coverage() {
        // A light (near-white) patch: from the dark areas it barely prints;
        // from the light areas it's nearly solid (dark shirts).
        let img = RgbaImage::from_pixel(120, 120, Rgba([235, 235, 235, 255]));
        let opaque = |o: &ArtHalftone| {
            let out = apply(&img, o);
            let n = out.pixels().filter(|p| p.0[3] > 127).count();
            n as f32 / (out.width() * out.height()) as f32
        };
        let dark = ArtHalftone {
            lpi: 20.0,
            ..ArtHalftone::default()
        };
        let light = ArtHalftone {
            from_light: true,
            ..dark
        };
        assert!(opaque(&dark) < 0.15, "{}", opaque(&dark));
        assert!(opaque(&light) > 0.8, "{}", opaque(&light));
    }
}
