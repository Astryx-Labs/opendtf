//! Artistic halftone: a design effect, not the printer's dot conversion
//! (that lives in [`crate::halftone`]).
//!
//! Turns artwork into a coarse, visible amplitude-modulated screen of round,
//! elliptical, diamond or square dots, lines, crosses or a line grid (or a
//! frequency-modulated scatter) so the garment shows through between them.
//!
//! How it works:
//! 1. Coordinates are rotated by the screen angle and divided into square
//!    cells of `px_per_inch / lpi` source pixels.
//! 2. Each cell's coverage is the average tone of the source under it, where
//!    tone = (1 − luminance) × alpha (or the luminance, for dark shirts),
//!    times the knockout's keep amount when a knockout shares the screen.
//!    The [`FadeCurve`] then maps that tone to the dot size.
//! 3. Each pattern has a threshold function over the cell whose area below a
//!    value `c` is exactly `c`, so a cell with coverage `c` lights up a shape
//!    whose area is `c` of the cell.
//! 4. Every output pixel is tested at 2 × 2 sub-samples for light
//!    anti-aliasing. Where the screen is on, the source color shows; where it
//!    is off the pixel is clear (knockout) or opaque white.
//!
//! FM has no cells: each output pixel's dot size goes through error
//! diffusion instead (fine scattered dots; frequency and angle don't apply).
//!
//! When the source is low resolution compared with the screen (cells under
//! [`MIN_CELL_PX`] pixels), the output is rendered at an integer multiple of
//! the source size so the dots stay round. The aspect ratio never changes.

use std::sync::OnceLock;

use image::{Rgba, RgbaImage};

use crate::knockout::Knockout;

/// Cells smaller than this many output pixels are upscaled.
pub const MIN_CELL_PX: f32 = 12.0;
/// Largest integer upscale factor.
const MAX_SCALE: u32 = 8;
/// Upscaling never grows the output past this many pixels.
const MAX_OUT_PX: u64 = 48_000_000;

/// The shape of an amplitude-modulated screen's dots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "lowercase")
)]
pub enum Pattern {
    /// Round dots.
    #[default]
    Dots,
    /// A line screen.
    Lines,
    /// Crosses that join into a grid at the dark end.
    Cross,
    /// Square dots. Saved as `"grid"` before the line grid existed (the same
    /// shape), so old files read as Square.
    #[cfg_attr(feature = "serde", serde(alias = "grid"))]
    Square,
    /// Elliptical dots (1 : 0.7): they join into chains along the screen
    /// angle in the midtones first, a smoother midtone than round dots.
    Ellipse,
    /// Diamond (Euclidean) dots: diamonds that meet corner to corner in a
    /// checkerboard at 50 %, then turn into diamond holes.
    Diamond,
    /// A grid of lines: ink grows in from the cell edges, leaving square
    /// holes in the middle.
    #[cfg_attr(feature = "serde", serde(rename = "gridlines"))]
    Grid,
}

/// Minor / major axis of the elliptical dot.
const ELLIPSE_RATIO: f32 = 0.7;

impl Pattern {
    /// Every shape, in the order the panel shows them.
    pub const ALL: [Pattern; 7] = [
        Pattern::Dots,
        Pattern::Ellipse,
        Pattern::Diamond,
        Pattern::Square,
        Pattern::Lines,
        Pattern::Cross,
        Pattern::Grid,
    ];

    /// Index into [`Self::ALL`] (out of range → Dots).
    pub fn from_index(i: usize) -> Self {
        Self::ALL.get(i).copied().unwrap_or_default()
    }

    /// Position in [`Self::ALL`].
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|p| *p == self).unwrap_or(0)
    }

    /// The name the panel shows.
    pub fn name(self) -> &'static str {
        match self {
            Pattern::Dots => "Round",
            Pattern::Ellipse => "Ellipse",
            Pattern::Diamond => "Diamond",
            Pattern::Square => "Square",
            Pattern::Lines => "Line",
            Pattern::Cross => "Cross",
            Pattern::Grid => "Grid",
        }
    }

    /// Threshold at a point in the cell, `x`, `y` in −0.5..0.5 from the centre.
    /// The area of the cell where `threshold < c` is `c`.
    pub fn threshold(self, x: f32, y: f32) -> f32 {
        match self {
            Pattern::Dots => disc_area(x.hypot(y)),
            Pattern::Lines => 2.0 * y.abs(),
            Pattern::Cross => {
                let w = (2.0 * x.abs()).min(2.0 * y.abs());
                2.0 * w - w * w
            }
            Pattern::Square => {
                let s = (2.0 * x.abs()).max(2.0 * y.abs());
                s * s
            }
            Pattern::Ellipse => ellipse_area(x.hypot(y / ELLIPSE_RATIO)),
            Pattern::Diamond => {
                // Area of {|x| + |y| < d} in the cell: a diamond up to the
                // edge midpoints, then the cell minus four corner triangles.
                let d = x.abs() + y.abs();
                if d <= 0.5 {
                    2.0 * d * d
                } else {
                    let e = (1.0 - d).max(0.0);
                    1.0 - 2.0 * e * e
                }
            }
            Pattern::Grid => {
                let s = (2.0 * x.abs()).max(2.0 * y.abs());
                1.0 - s * s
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

/// Steps of the ellipse's area table.
const ELLIPSE_STEPS: usize = 2048;

/// Area of the ellipse `hypot(x, y / 0.7) < r` clipped to the unit cell.
/// No closed form once it is clipped on two sides: a table made once by
/// integrating over a fine grid (the cumulative share of the cell below each
/// radius), read with linear interpolation.
fn ellipse_area(r: f32) -> f32 {
    static TABLE: OnceLock<(f32, Vec<f32>)> = OnceLock::new();
    let (rmax, t) = TABLE.get_or_init(|| {
        let rmax = 0.5f32.hypot(0.5 / ELLIPSE_RATIO);
        let n = 1024;
        let mut hist = vec![0u32; ELLIPSE_STEPS + 1];
        for j in 0..n {
            for i in 0..n {
                let x = (i as f32 + 0.5) / n as f32 - 0.5;
                let y = (j as f32 + 0.5) / n as f32 - 0.5;
                let r = x.hypot(y / ELLIPSE_RATIO) / rmax;
                let b = ((r * ELLIPSE_STEPS as f32).ceil() as usize).min(ELLIPSE_STEPS);
                hist[b] += 1;
            }
        }
        // t[k] = share of the cell with radius ≤ k / STEPS × rmax.
        let total = (n * n) as f32;
        let mut acc = 0u32;
        let t = hist
            .iter()
            .map(|h| {
                acc += h;
                acc as f32 / total
            })
            .collect();
        (rmax, t)
    });
    let f = (r / rmax).clamp(0.0, 1.0) * ELLIPSE_STEPS as f32;
    let k = (f as usize).min(ELLIPSE_STEPS - 1);
    let frac = f - k as f32;
    t[k] + (t[k + 1] - t[k]) * frac
}

/// How the artwork's tone becomes dot size, before screening: a levels-like
/// curve on the 0..1 dot scale (0 = no dot, 1 = solid).
///
/// Tones at or below the black point get no dot (tiny dots don't hold on
/// film), tones at or above the white point print solid, and in between the
/// gamma bends the midtones: above 1 the mid dots shrink, below 1 they grow.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(default)
)]
pub struct FadeCurve {
    /// 0..1: at or below this, no dot.
    pub black: f32,
    /// 0.2..5: the midtone bend (1 = straight).
    pub gamma: f32,
    /// 0..1: at or above this, solid.
    pub white: f32,
}

impl Default for FadeCurve {
    fn default() -> Self {
        Self::LINEAR
    }
}

/// Smallest gap kept between the black and the white point.
const MIN_RANGE: f32 = 0.01;

impl FadeCurve {
    /// Tone in = dot size out.
    pub const LINEAR: FadeCurve = FadeCurve {
        black: 0.0,
        gamma: 1.0,
        white: 1.0,
    };
    /// Smaller mid dots and clean ends: the lightest tones drop instead of
    /// printing dots too small to hold, the near-solid ones close up.
    pub const SOFT: FadeCurve = FadeCurve {
        black: 0.06,
        gamma: 1.25,
        white: 0.96,
    };
    /// Bigger mid dots and an early solid: bolder, higher contrast.
    pub const PUNCHY: FadeCurve = FadeCurve {
        black: 0.10,
        gamma: 0.8,
        white: 0.85,
    };
    /// A worn, open look: light tones drop out and the mid dots stay small.
    pub const VINTAGE: FadeCurve = FadeCurve {
        black: 0.15,
        gamma: 1.6,
        white: 1.0,
    };

    /// The panel's presets: name and curve.
    pub const PRESETS: [(&'static str, FadeCurve); 4] = [
        ("Soft fade", FadeCurve::SOFT),
        ("Linear", FadeCurve::LINEAR),
        ("Punchy", FadeCurve::PUNCHY),
        ("Vintage", FadeCurve::VINTAGE),
    ];

    pub fn is_linear(&self) -> bool {
        *self == Self::LINEAR
    }

    /// The preset this curve matches, if any.
    pub fn preset(&self) -> Option<usize> {
        Self::PRESETS.iter().position(|(_, c)| {
            (c.black - self.black).abs() < 5e-4
                && (c.white - self.white).abs() < 5e-4
                && (c.gamma - self.gamma).abs() < 5e-3
        })
    }

    /// The dot size for tone `v` (both 0..1).
    #[inline]
    pub fn apply(&self, v: f32) -> f32 {
        if self.is_linear() {
            return v.clamp(0.0, 1.0);
        }
        let b = self.black.clamp(0.0, 1.0 - MIN_RANGE);
        let w = self.white.clamp(b + MIN_RANGE, 1.0);
        if v <= b {
            return 0.0;
        }
        if v >= w {
            return 1.0;
        }
        let t = (v - b) / (w - b);
        t.powf(self.gamma.clamp(0.2, 5.0))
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
    /// FM: error diffusion instead of the AM `pattern` (no frequency or
    /// angle).
    pub fm: bool,
    /// Tone → dot size, before screening.
    pub curve: FadeCurve,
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
            fm: false,
            curve: FadeCurve::LINEAR,
        }
    }
}

/// Integer factor the output is rendered at relative to the source.
pub fn output_scale(width: u32, height: u32, opts: &ArtHalftone) -> u32 {
    if opts.fm {
        return 1;
    }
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

/// A pixel's screen tone: its darkness (or, `from_light`, its lightness)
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
    apply_with(img, opts, None)
}

/// [`apply`] with a garment knockout sharing the one screen (halftone and
/// knockout together): each pixel's tone is multiplied by how much of it the
/// knockout keeps, so the shirt color drops out, the fade goes into the same
/// dots as the rest, and nothing prints where the knockout drops a pixel
/// completely. Kept dots are fully opaque (as the knockout's own are).
pub fn apply_with(img: &RgbaImage, opts: &ArtHalftone, ko: Option<&Knockout>) -> RgbaImage {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return img.clone();
    }
    // Per source pixel: the tone the screen sees, and whether the knockout
    // keeps any of it.
    let (tones, kept): (Vec<f32>, Vec<bool>) = img
        .pixels()
        .map(|p| {
            let t = tone(p, opts.from_light);
            match ko {
                Some(k) => {
                    let keep = k.keep(p);
                    (t * keep, keep > 0.0)
                }
                None => (t, true),
            }
        })
        .unzip();
    if opts.fm {
        return apply_fm(img, opts, &tones, &kept, ko.is_some());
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

    // Coverage per cell: the fade curve of the mean tone over an n × n grid
    // of samples (samples off the image count as nothing).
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
                    sum += tones[y as usize * w as usize + x as usize];
                }
            }
        }
        *c = opts.curve.apply(sum / (n * n) as f32);
    }

    let mut out = RgbaImage::new(ow, oh);
    let row_bytes = ow as usize * 4;
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(16);
    let rows_per = (oh as usize).div_ceil(threads).max(1);
    let inv = 1.0 / scale as f32;
    let shared = ko.is_some();
    let render_rows = |y0: usize, buf: &mut [u8]| {
        for (dy, line) in buf.chunks_exact_mut(row_bytes).enumerate() {
            let oy = (y0 + dy) as u32;
            for ox in 0..ow {
                let (px, py) = (ox / scale, oy / scale);
                let src = *img.get_pixel(px, py);
                if src.0[3] == 0 {
                    continue; // stays fully transparent
                }
                if !kept[(py * w + px) as usize] {
                    continue; // the knockout drops it: the shirt shows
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
                let px = pixel(opts, shared, src.0, on, ox + oy);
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

/// One output pixel from how many of its 4 sub-samples are on.
#[inline]
fn pixel(opts: &ArtHalftone, shared: bool, [r, g, b, a]: [u8; 4], on: u32, parity: u32) -> [u8; 4] {
    if opts.knockout {
        // Hard alpha for print: in DTF any non-zero alpha gets a full
        // white underbase, so soft (anti-aliased) dot edges would print a
        // white halo. A pixel is on when ≥ half its sub-samples hit a dot;
        // exact ties alternate on a checkerboard so average coverage stays
        // unbiased. With a knockout on the same screen the dots are solid.
        let hit = on > 2 || (on == 2 && parity.is_multiple_of(2));
        let solid = if shared { 255 } else { a };
        [r, g, b, if hit { solid } else { 0 }]
    } else {
        let f = on as f32 / 4.0;
        let mix = |s: u8| (255.0 + (s as f32 - 255.0) * f).round() as u8;
        [mix(r), mix(g), mix(b), a]
    }
}

/// FM: error diffusion of each pixel's dot size (no upscale, no cells).
fn apply_fm(
    img: &RgbaImage,
    opts: &ArtHalftone,
    tones: &[f32],
    kept: &[bool],
    shared: bool,
) -> RgbaImage {
    let (w, h) = img.dimensions();
    let dots: Vec<f32> = tones.iter().map(|&t| opts.curve.apply(t)).collect();
    let on = crate::knockout::diffuse_pub(&dots, w as usize, h as usize);
    let mut out = RgbaImage::new(w, h);
    for (i, (p, o)) in img.pixels().zip(out.pixels_mut()).enumerate() {
        if p.0[3] == 0 || !kept[i] {
            continue;
        }
        let n = if on[i] { 4 } else { 0 };
        o.0 = pixel(opts, shared, p.0, n, 0);
    }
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
            ..Default::default()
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

    /// A flat gray whose darkness is `t`.
    fn gray(t: f32) -> RgbaImage {
        let v = (255.0 * (1.0 - t)).round() as u8;
        flat(300, 300, [v, v, v, 255])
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
        // FM too (no cells).
        let fm = ArtHalftone {
            fm: true,
            ..opts(Pattern::Dots, 0.0)
        };
        let c = coverage(&apply(&img, &fm), 30);
        assert!((c - 0.5).abs() < 0.02, "FM: {c}");
    }

    #[test]
    fn coverage_grows_with_the_tone_for_every_shape() {
        for p in Pattern::ALL {
            for angle in [0.0, 22.5] {
                let mut last = -1.0;
                for k in 1..10 {
                    let t = k as f32 / 10.0;
                    let c = coverage(&apply(&gray(t), &opts(p, angle)), 30);
                    // Never down (a step can land on the same pixel count
                    // when the dot edges line up with the pixel grid).
                    assert!(c >= last, "{p:?} @ {angle}°: {t} → {c} after {last}");
                    assert!((c - t).abs() < 0.06, "{p:?} @ {angle}°: {t} → {c}");
                    last = c;
                }
                let lo = coverage(&apply(&gray(0.2), &opts(p, angle)), 30);
                let hi = coverage(&apply(&gray(0.5), &opts(p, angle)), 30);
                assert!(hi > lo, "{p:?} @ {angle}°: {lo} {hi}");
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
        for p in [
            Pattern::Lines,
            Pattern::Ellipse,
            Pattern::Diamond,
            Pattern::Square,
        ] {
            let a = apply(&img, &opts(p, 0.0));
            let b = apply(&img, &opts(p, 30.0));
            assert_ne!(a, b, "{p:?}");
        }
    }

    /// How much the ink varies from row to row and from column to column
    /// (variance of the row means, of the column means). Lines along x
    /// make the rows differ and leave the columns alike.
    fn profile(img: &RgbaImage) -> (f32, f32) {
        let (w, h) = img.dimensions();
        let ink = |x: u32, y: u32| 255.0 - img.get_pixel(x, y).0[0] as f32;
        let var = |v: Vec<f32>| {
            let m = v.iter().sum::<f32>() / v.len() as f32;
            v.iter().map(|x| (x - m) * (x - m)).sum::<f32>() / v.len() as f32
        };
        let rows = (0..h)
            .map(|y| (0..w).map(|x| ink(x, y)).sum::<f32>() / w as f32)
            .collect();
        let cols = (0..w)
            .map(|x| (0..h).map(|y| ink(x, y)).sum::<f32>() / h as f32)
            .collect();
        (var(rows), var(cols))
    }

    #[test]
    fn the_screen_angle_rotates_the_ellipse_and_the_lines() {
        // 40 %, white between the dots (soft edges, no tie-breaking): the
        // ellipses are long along the screen angle, so at 0° the rows
        // through them are much darker than the rows between.
        let img = gray(0.4);
        let soft = |p, a| ArtHalftone {
            knockout: false,
            ..opts(p, a)
        };
        let (r0, c0) = profile(&apply(&img, &soft(Pattern::Ellipse, 0.0)));
        assert!(r0 > c0 * 1.5, "0°: rows {r0} vs columns {c0}");
        let (r90, c90) = profile(&apply(&img, &soft(Pattern::Ellipse, 90.0)));
        assert!(c90 > r90 * 1.5, "90°: rows {r90} vs columns {c90}");
        // Lines at 0° run along x, at 90° along y.
        let (r, c) = profile(&apply(&img, &soft(Pattern::Lines, 0.0)));
        assert!(r > 20.0 * c.max(1e-3), "{r} vs {c}");
        let (r, c) = profile(&apply(&img, &soft(Pattern::Lines, 90.0)));
        assert!(c > 20.0 * r.max(1e-3), "{r} vs {c}");
    }

    #[test]
    fn diamonds_meet_in_a_checkerboard_and_square_differs_from_grid() {
        // At 50 % each diamond reaches the edge midpoints.
        let p = Pattern::Diamond;
        assert!((p.threshold(0.5, 0.0) - 0.5).abs() < 1e-6);
        assert!((p.threshold(0.0, 0.5) - 0.5).abs() < 1e-6);
        assert!(p.threshold(0.0, 0.0) < 1e-6 && p.threshold(0.5, 0.5) > 0.999);
        // Square dots grow from the middle, the grid from the edges.
        assert!(Pattern::Square.threshold(0.0, 0.0) < Pattern::Square.threshold(0.45, 0.0));
        assert!(Pattern::Grid.threshold(0.0, 0.0) > Pattern::Grid.threshold(0.45, 0.0));
        let a = apply(&gray(0.3), &opts(Pattern::Square, 0.0));
        let b = apply(&gray(0.3), &opts(Pattern::Grid, 0.0));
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
            for c in [0.1f32, 0.3, 0.5, 0.7, 0.9] {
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

    #[test]
    fn the_linear_fade_curve_is_the_identity() {
        let c = FadeCurve::LINEAR;
        for k in 0..=100 {
            let v = k as f32 / 100.0;
            assert_eq!(c.apply(v), v);
        }
        assert_eq!(c.preset(), Some(1));
        assert!(FadeCurve::default().is_linear());
        // The default halftone carries it: old settings screen as before.
        assert!(ArtHalftone::default().curve.is_linear());
    }

    #[test]
    fn gamma_above_one_shrinks_the_mid_dots() {
        let c = FadeCurve {
            gamma: 2.0,
            ..FadeCurve::LINEAR
        };
        assert!((c.apply(0.5) - 0.25).abs() < 1e-6);
        let soft = FadeCurve {
            gamma: 0.5,
            ..FadeCurve::LINEAR
        };
        assert!(soft.apply(0.5) > 0.7);
        // In the screen: 50 % gray at gamma 2 prints about 25 % dots.
        let o = ArtHalftone {
            curve: c,
            ..opts(Pattern::Dots, 0.0)
        };
        let cov = coverage(&apply(&gray(0.5), &o), 30);
        assert!((cov - 0.25).abs() < 0.04, "{cov}");
        // Monotonic for every preset, and the ends stay put.
        for (name, p) in FadeCurve::PRESETS {
            let mut last = -1.0;
            for k in 0..=50 {
                let v = p.apply(k as f32 / 50.0);
                assert!(v >= last, "{name}");
                last = v;
            }
            assert_eq!(p.apply(0.0), 0.0, "{name}");
            assert_eq!(p.apply(1.0), 1.0, "{name}");
            assert_eq!(p.preset(), FadeCurve::PRESETS.iter().position(|q| q.1 == p));
        }
    }

    #[test]
    fn black_and_white_points_clamp() {
        let c = FadeCurve {
            black: 0.06,
            gamma: 1.0,
            white: 0.96,
        };
        assert_eq!(c.apply(0.03), 0.0);
        assert_eq!(c.apply(0.06), 0.0);
        assert_eq!(c.apply(0.96), 1.0);
        assert_eq!(c.apply(0.99), 1.0);
        assert!((c.apply(0.51) - 0.5).abs() < 1e-5);
        // In the screen: 4 % tone prints nothing, 97 % prints solid.
        let o = ArtHalftone {
            curve: c,
            ..opts(Pattern::Dots, 0.0)
        };
        assert_eq!(coverage(&apply(&gray(0.04), &o), 30), 0.0);
        assert!(coverage(&apply(&gray(0.97), &o), 30) > 0.99);
        // Crossed points don't divide by zero.
        let x = FadeCurve {
            black: 0.8,
            gamma: 1.0,
            white: 0.2,
        };
        assert!(x.apply(0.5).is_finite());
    }

    #[test]
    fn a_knockout_on_the_same_screen_drops_the_shirt_and_screens_the_rest_once() {
        // Black on the left (the shirt), mid gray in the middle, light gray
        // on the right; a black shirt, dots from the light areas.
        let img = RgbaImage::from_fn(300, 120, |x, _| {
            let v = match x {
                0..100 => 0,
                100..200 => 128,
                _ => 230,
            };
            Rgba([v, v, v, 255])
        });
        let k = Knockout::default();
        let o = ArtHalftone {
            from_light: true,
            ..opts(Pattern::Dots, 0.0)
        };
        let out = apply_with(&img, &o, Some(&k));
        assert_eq!(out.dimensions(), img.dimensions());
        let band = |out: &RgbaImage, x0: u32, x1: u32| {
            let (mut on, mut n) = (0, 0);
            for y in 10..110 {
                for x in x0..x1 {
                    on += (out.get_pixel(x, y).0[3] == 255) as u32;
                    n += 1;
                }
            }
            on as f32 / n as f32
        };
        assert_eq!(band(&out, 0, 95), 0.0, "the shirt color drops out");
        let (mid, light) = (band(&out, 105, 195), band(&out, 205, 295));
        assert!(mid > 0.3 && mid < 0.7, "{mid}");
        assert!(light > mid, "{light} vs {mid}");
        // Only solid or clear pixels.
        assert!(out.pixels().all(|p| p.0[3] == 0 || p.0[3] == 255));
        // FM shares it the same way.
        let fm = ArtHalftone { fm: true, ..o };
        let out = apply_with(&img, &fm, Some(&k));
        assert!(out.pixels().all(|p| p.0[3] == 0 || p.0[3] == 255));
        assert_eq!(band(&out, 0, 95), 0.0);
        assert!(band(&out, 205, 295) > 0.6);
    }
}
