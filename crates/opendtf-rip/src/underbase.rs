//! White underbase generation for DTF.
//!
//! On DTF film the white layer is printed behind the color and must sit
//! slightly *inside* the color edge ("choke") so no white halo shows.

use std::sync::Arc;

use crate::Plane;
use image::{GrayImage, RgbaImage};

/// How the white layer is made from the artwork (the vendor's six "white ink
/// settings", re-implemented from the user manual's descriptions).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WhiteMode {
    /// White under every pixel that has color (alpha above the threshold).
    #[default]
    UnderColor,
    /// Solid white over the whole artwork rectangle, ignoring transparency.
    FillAll,
    /// Gradient (positive): within the colored area, darker pixels get more
    /// white and lighter pixels less (black = full white, white = none).
    GradientPositive,
    /// Gradient (negative): within the colored area, lighter pixels get more
    /// white and darker pixels less (white = full white, black = none).
    GradientNegative,
    /// White comes only from a spot channel named "W1" or "White" in the
    /// input file (TIFF). Artwork without one gets no white.
    SpotChannel,
    /// White only where the artwork is 100 % white (opaque R = G = B = 255);
    /// everything else gets none.
    Inverse,
}

impl WhiteMode {
    pub const ALL: [WhiteMode; 6] = [
        WhiteMode::UnderColor,
        WhiteMode::FillAll,
        WhiteMode::GradientPositive,
        WhiteMode::GradientNegative,
        WhiteMode::SpotChannel,
        WhiteMode::Inverse,
    ];

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|m| *m == self).unwrap_or(0)
    }

    pub fn from_index(i: usize) -> Self {
        Self::ALL.get(i).copied().unwrap_or_default()
    }

    /// Whether "reduce white under darks" (and its black knockout) means
    /// anything in this mode. Gradient (positive) wants the opposite, and the
    /// spot channel and inverse modes take white from elsewhere.
    pub fn uses_dark_reduce(self) -> bool {
        matches!(
            self,
            WhiteMode::UnderColor | WhiteMode::FillAll | WhiteMode::GradientNegative
        )
    }
}

/// A spot white plane at the artwork's resolution (0 = no white, 255 = full
/// white). Compared by identity, so settings holding one stay cheap to compare.
#[derive(Debug, Clone)]
pub struct SpotPlane(pub Arc<GrayImage>);

impl PartialEq for SpotPlane {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct UnderbaseOptions {
    /// Alpha at or below this value gets no white (removes soft-edge fringe).
    pub alpha_threshold: u8,
    /// Shrink the white layer by this many pixels on every edge.
    pub choke_px: usize,
    /// Grow the white layer by this many pixels on every edge (applied after
    /// the choke; the app uses one or the other: "inflation").
    pub spread_px: usize,
    /// White density in 0..=255 where the artwork is opaque.
    pub density: u8,
    /// Dark-shirt mode, 0.0..=1.0 (0 = off): scale the white down where the
    /// color is dark, so a dark garment shows through as the shadows instead
    /// of white lifting them to gray. White is multiplied by
    /// `1 − dark_reduce · (1 − luma)²`.
    pub dark_reduce: f32,
    /// With dark-shirt mode on (`dark_reduce > 0`), pixels whose luma
    /// (0..=255) is at or below this get no white at all; above it the white
    /// fades in over 25 luma steps.
    pub black_knockout: u8,
}

impl Default for UnderbaseOptions {
    fn default() -> Self {
        Self {
            alpha_threshold: 8,
            choke_px: 2,
            spread_px: 0,
            density: 255,
            dark_reduce: 0.0,
            black_knockout: 0,
        }
    }
}

/// Rec. 709 luma of an sRGB pixel, 0..=255 (on the encoded values).
fn luma(px: &image::Rgba<u8>) -> f32 {
    let [r, g, b, _] = px.0;
    0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32
}

/// Dark-shirt mode: how much of the white to keep under this pixel, 0.0..=1.0.
pub fn dark_factor(px: &image::Rgba<u8>, opt: &UnderbaseOptions) -> f32 {
    let r = opt.dark_reduce.clamp(0.0, 1.0);
    if r <= 0.0 {
        return 1.0;
    }
    let l = luma(px);
    let ko = opt.black_knockout as f32;
    // A knockout of 0 is off: pure black keeps the reduced white like any
    // other dark (before 1.6, `l <= 0` knocked out pure black anyway).
    if ko > 0.0 && l <= ko {
        return 0.0;
    }
    let d = 1.0 - l / 255.0;
    // Ease in over the next ~10 % luma so the knockout edge has no hard
    // contour (visible as banding in dark gradients otherwise).
    let t = ((l - ko) / KNOCKOUT_RAMP).clamp(0.0, 1.0);
    let ramp = if ko > 0.0 {
        t * t * (3.0 - 2.0 * t)
    } else {
        1.0
    };
    (1.0 - r * d * d) * ramp
}

/// Luma span (0..=255) over which white fades in above the black knockout.
const KNOCKOUT_RAMP: f32 = 25.0;

/// Apply dark-shirt mode to an existing white plane (same size as `img`).
/// Only pixels where the artwork is present (alpha above the threshold) are
/// touched, so "fill all area" keeps white in transparent regions.
pub fn reduce_under_darks(white: &mut Plane, img: &RgbaImage, opt: &UnderbaseOptions) {
    if opt.dark_reduce <= 0.0 {
        return;
    }
    for (x, y, px) in img.enumerate_pixels() {
        if px.0[3] > opt.alpha_threshold {
            let (x, y) = (x as usize, y as usize);
            let v = white.get(x, y) as f32 * dark_factor(px, opt);
            white.set(x, y, v.round().clamp(0.0, 255.0) as u8);
        }
    }
}

pub fn white_underbase(img: &RgbaImage, opt: UnderbaseOptions) -> Plane {
    morph_owned(under_color(img, &opt), opt.choke_px, true)
}

/// [`white_underbase`] before the choke: per pixel.
fn under_color(img: &RgbaImage, opt: &UnderbaseOptions) -> Plane {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let mut p = Plane::new(w, h);
    for (x, y, px) in img.enumerate_pixels() {
        let a = px.0[3];
        if a > opt.alpha_threshold {
            p.set(
                x as usize,
                y as usize,
                ((a as u32 * opt.density as u32) / 255) as u8,
            );
        }
    }
    reduce_under_darks(&mut p, img, opt);
    p
}

/// Luma 0..=1 of a pixel, for the gradient modes.
fn luma01(px: &image::Rgba<u8>) -> f32 {
    luma(px) / 255.0
}

/// The white plane for `mode` on a device-grid image `img`.
///
/// `source_mask` is a plane already resampled onto the same grid: the spot
/// channel in [`WhiteMode::SpotChannel`], the 100 %-white mask in
/// [`WhiteMode::Inverse`] (made at the artwork's own resolution, so resampling
/// doesn't eat the edge of white areas). Other modes ignore it.
/// [`WhiteMode::UnderColor`] and [`WhiteMode::FillAll`] are exactly the
/// earlier `white_underbase` and "fill all" paths.
pub fn white_plane(
    img: &RgbaImage,
    mode: WhiteMode,
    source_mask: Option<&Plane>,
    opt: &UnderbaseOptions,
) -> Plane {
    white_finish(white_pixels(img, mode, source_mask, opt), opt)
}

/// [`white_plane`] before choke and spread: each pixel's white depends only
/// on that pixel (and the mask's), so it can be made a band of rows at a
/// time and finished with [`white_finish`].
pub fn white_pixels(
    img: &RgbaImage,
    mode: WhiteMode,
    source_mask: Option<&Plane>,
    opt: &UnderbaseOptions,
) -> Plane {
    let (w, h) = (img.width() as usize, img.height() as usize);
    match mode {
        WhiteMode::UnderColor => under_color(img, opt),
        WhiteMode::FillAll => {
            let mut all = Plane::new(w, h);
            all.data.fill(opt.density);
            reduce_under_darks(&mut all, img, opt);
            all
        }
        WhiteMode::GradientPositive | WhiteMode::GradientNegative => {
            let mut p = Plane::new(w, h);
            for (x, y, px) in img.enumerate_pixels() {
                let a = px.0[3];
                if a > opt.alpha_threshold {
                    let l = luma01(px);
                    let f = if mode == WhiteMode::GradientPositive {
                        1.0 - l
                    } else {
                        l
                    };
                    let v = a as f32 * opt.density as f32 / 255.0 * f;
                    p.set(x as usize, y as usize, v.round().clamp(0.0, 255.0) as u8);
                }
            }
            if mode == WhiteMode::GradientNegative {
                reduce_under_darks(&mut p, img, opt);
            }
            p
        }
        WhiteMode::SpotChannel | WhiteMode::Inverse => {
            let mut p = Plane::new(w, h);
            if let Some(m) = source_mask.filter(|m| (m.width, m.height) == (w, h)) {
                let d = opt.density as u32;
                for (o, &v) in p.data.iter_mut().zip(&m.data) {
                    *o = (v as u32 * d / 255) as u8;
                }
            }
            p
        }
    }
}

/// Choke, then spread, the white of [`white_pixels`] (the rest of
/// [`white_plane`]).
pub fn white_finish(white: Plane, opt: &UnderbaseOptions) -> Plane {
    morph_owned(morph_owned(white, opt.choke_px, true), opt.spread_px, false)
}

/// The [`WhiteMode::Inverse`] mask at the artwork's resolution: alpha where
/// the pixel is 100 % white (R = G = B = 255) and visible, 0 elsewhere.
pub fn inverse_mask(img: &RgbaImage, alpha_threshold: u8) -> GrayImage {
    GrayImage::from_fn(img.width(), img.height(), |x, y| {
        let [r, g, b, a] = img.get_pixel(x, y).0;
        image::Luma(
            [if a > alpha_threshold && r == 255 && g == 255 && b == 255 {
                a
            } else {
                0
            }],
        )
    })
}

/// Grow the white by `r` pixels on every edge (grayscale dilation with a
/// square kernel). Pixels outside the image count as 0.
pub fn spread(p: &Plane, r: usize) -> Plane {
    morph(p, r, false)
}

/// Grayscale erosion with a square (2r+1) kernel, done as two separable
/// 1-D min filters. Pixels outside the image count as 0 (no white).
pub fn erode(p: &Plane, r: usize) -> Plane {
    morph(p, r, true)
}

/// [`morph`] on an owned plane: no copy when there is nothing to do.
fn morph_owned(p: Plane, r: usize, min: bool) -> Plane {
    if r == 0 { p } else { morph(&p, r, min) }
}

/// Separable square min (erode) or max (dilate) filter, (2r+1) wide, with
/// zero padding, in O(1) per pixel (van Herk / Gil–Werman).
fn morph(p: &Plane, r: usize, min: bool) -> Plane {
    if r == 0 {
        return p.clone();
    }
    let (w, h) = (p.width, p.height);
    let mut out = p.clone();
    let mut line = Vec::new();
    let mut buf = Scratch::default();
    for y in 0..h {
        line.clear();
        line.extend_from_slice(&out.data[y * w..(y + 1) * w]);
        filter_1d(&line, r, min, &mut buf, &mut out.data[y * w..(y + 1) * w]);
    }
    let mut col = vec![0u8; h];
    let mut res = vec![0u8; h];
    for x in 0..w {
        for (y, c) in col.iter_mut().enumerate() {
            *c = out.data[y * w + x];
        }
        filter_1d(&col, r, min, &mut buf, &mut res);
        for (y, v) in res.iter().enumerate() {
            out.data[y * w + x] = *v;
        }
    }
    out
}

#[derive(Default)]
struct Scratch {
    pad: Vec<u8>,
    g: Vec<u8>,
    h: Vec<u8>,
}

/// One 1-D running min / max over a (2r+1) window, zero-padded.
fn filter_1d(src: &[u8], r: usize, min: bool, s: &mut Scratch, dst: &mut [u8]) {
    let k = 2 * r + 1;
    let n = src.len();
    let op = |a: u8, b: u8| if min { a.min(b) } else { a.max(b) };
    s.pad.clear();
    s.pad.resize(r, 0);
    s.pad.extend_from_slice(src);
    s.pad.resize(n + 2 * r, 0);
    let m = s.pad.len();
    s.g.clear();
    s.g.extend_from_slice(&s.pad);
    s.h.clear();
    s.h.extend_from_slice(&s.pad);
    // g: running op from each block start; h: from each block end backwards.
    for i in 1..m {
        if i % k != 0 {
            s.g[i] = op(s.g[i - 1], s.pad[i]);
        }
    }
    for i in (0..m.saturating_sub(1)).rev() {
        if (i + 1) % k != 0 {
            s.h[i] = op(s.h[i + 1], s.pad[i]);
        }
    }
    for (i, d) in dst.iter_mut().enumerate().take(n) {
        *d = op(s.h[i], s.g[i + k - 1]);
    }
}

/// The straightforward (2r+1)² erosion, kept to check [`erode`] against.
#[cfg(test)]
fn erode_naive(p: &Plane, r: usize) -> Plane {
    if r == 0 {
        return p.clone();
    }
    let (w, h) = (p.width, p.height);
    let mut tmp = Plane::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let v = if x < r || x + r >= w {
                0
            } else {
                (x - r..=x + r).map(|i| p.get(i, y)).min().unwrap()
            };
            tmp.set(x, y, v);
        }
    }
    let mut out = Plane::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let v = if y < r || y + r >= h {
                0
            } else {
                (y - r..=y + r).map(|j| tmp.get(x, j)).min().unwrap()
            };
            out.set(x, y, v);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn dark_shirt_mode_scales_white_by_luma() {
        // Left to right: black, very dark, mid gray, white — all opaque.
        let grays = [0u8, 30, 128, 255];
        let img = RgbaImage::from_fn(4, 1, |x, _| {
            let g = grays[x as usize];
            Rgba([g, g, g, 255])
        });
        let base = UnderbaseOptions {
            choke_px: 0,
            ..Default::default()
        };
        // Off by default: full white everywhere.
        let off = white_underbase(&img, base);
        assert!(off.data.iter().all(|&v| v == 255), "{:?}", off.data);

        let on = white_underbase(
            &img,
            UnderbaseOptions {
                dark_reduce: 1.0,
                black_knockout: 20,
                ..base
            },
        );
        assert_eq!(on.get(0, 0), 0, "black is knocked out");
        assert!(
            on.get(1, 0) < 60,
            "very dark gets little white: {}",
            on.get(1, 0)
        );
        assert!(
            (150..230).contains(&on.get(2, 0)),
            "mid gray keeps most: {}",
            on.get(2, 0)
        );
        assert_eq!(on.get(3, 0), 255, "white keeps full white");
        // Monotonic in luma.
        assert!(on.data.windows(2).all(|w| w[0] <= w[1]), "{:?}", on.data);

        // Half strength sits between off and full.
        let half = white_underbase(
            &img,
            UnderbaseOptions {
                dark_reduce: 0.5,
                ..base
            },
        );
        assert!(half.get(1, 0) > on.get(1, 0) && half.get(1, 0) < 255);
        // Knockout only applies in dark-shirt mode.
        let ko_only = white_underbase(
            &img,
            UnderbaseOptions {
                black_knockout: 20,
                ..base
            },
        );
        assert_eq!(ko_only.get(0, 0), 255);
    }

    #[test]
    fn choke_shrinks_square() {
        // 10x10 canvas with an opaque 6x6 square at (2,2).
        let img = RgbaImage::from_fn(10, 10, |x, y| {
            let inside = (2..8).contains(&x) && (2..8).contains(&y);
            Rgba([255, 0, 0, if inside { 255 } else { 0 }])
        });
        let wb = white_underbase(
            &img,
            UnderbaseOptions {
                choke_px: 1,
                ..Default::default()
            },
        );
        assert_eq!(wb.get(2, 2), 0, "edge pixel is choked away");
        assert_eq!(wb.get(3, 3), 255, "interior keeps white");
        let count = wb.data.iter().filter(|&&v| v > 0).count();
        assert_eq!(count, 16, "6x6 choked by 1 → 4x4");
    }

    /// 8×1: transparent, black, gray 64, gray 128, gray 192, white, and two
    /// half-transparent pixels (black, white).
    fn strip() -> RgbaImage {
        let px = [
            [0, 0, 0, 0],
            [0, 0, 0, 255],
            [64, 64, 64, 255],
            [128, 128, 128, 255],
            [192, 192, 192, 255],
            [255, 255, 255, 255],
            [0, 0, 0, 128],
            [255, 255, 255, 128],
        ];
        RgbaImage::from_fn(8, 1, |x, _| Rgba(px[x as usize]))
    }

    fn plain() -> UnderbaseOptions {
        UnderbaseOptions {
            choke_px: 0,
            ..Default::default()
        }
    }

    #[test]
    fn under_color_and_fill_all_match_the_old_paths() {
        let img = strip();
        let o = plain();
        assert_eq!(
            white_plane(&img, WhiteMode::UnderColor, None, &o),
            white_underbase(&img, o)
        );
        let fill = white_plane(&img, WhiteMode::FillAll, None, &o);
        assert!(fill.data.iter().all(|&v| v == 255), "{:?}", fill.data);
    }

    #[test]
    fn gradients_follow_luminance() {
        let img = strip();
        let pos = white_plane(&img, WhiteMode::GradientPositive, None, &plain());
        let neg = white_plane(&img, WhiteMode::GradientNegative, None, &plain());
        // Transparent: none in either.
        assert_eq!((pos.get(0, 0), neg.get(0, 0)), (0, 0));
        // Positive: black full, white none, darker = more.
        assert_eq!(pos.get(1, 0), 255);
        assert_eq!(pos.get(5, 0), 0);
        assert!(
            pos.data[1..6].windows(2).all(|w| w[0] > w[1]),
            "{:?}",
            pos.data
        );
        assert_eq!(pos.get(3, 0), 127);
        // Negative: the mirror image.
        assert_eq!(neg.get(1, 0), 0);
        assert_eq!(neg.get(5, 0), 255);
        assert!(
            neg.data[1..6].windows(2).all(|w| w[0] < w[1]),
            "{:?}",
            neg.data
        );
        assert_eq!(neg.get(3, 0), 128);
        // Partial alpha scales the white like the under-color mode.
        assert_eq!(pos.get(6, 0), 128);
        assert_eq!(neg.get(7, 0), 128);
        // Dark-shirt reduction applies to the negative gradient only.
        let dark = UnderbaseOptions {
            dark_reduce: 1.0,
            black_knockout: 70,
            ..plain()
        };
        let neg_dark = white_plane(&img, WhiteMode::GradientNegative, None, &dark);
        assert_eq!(neg_dark.get(2, 0), 0, "knocked out");
        assert!(neg_dark.get(4, 0) < neg.get(4, 0));
        assert_eq!(
            white_plane(&img, WhiteMode::GradientPositive, None, &dark),
            pos
        );
    }

    #[test]
    fn inverse_is_white_only_where_the_art_is_white() {
        let img = strip();
        let m = inverse_mask(&img, 8);
        assert_eq!(m.as_raw(), &vec![0, 0, 0, 0, 0, 255, 0, 128]);
        let plane = Plane {
            width: 8,
            height: 1,
            data: m.into_raw(),
        };
        let inv = white_plane(&img, WhiteMode::Inverse, Some(&plane), &plain());
        assert_eq!(inv.data, vec![0, 0, 0, 0, 0, 255, 0, 128]);
        // Near-white is not 100 % white.
        let near = RgbaImage::from_pixel(1, 1, Rgba([255, 255, 254, 255]));
        assert_eq!(inverse_mask(&near, 8).as_raw(), &vec![0]);
    }

    #[test]
    fn spot_channel_mode_uses_only_the_spot_plane() {
        let img = strip();
        let spot = Plane {
            width: 8,
            height: 1,
            data: vec![255, 0, 10, 20, 30, 40, 50, 60],
        };
        let w = white_plane(&img, WhiteMode::SpotChannel, Some(&spot), &plain());
        assert_eq!(w.data, spot.data, "white even where the art is clear");
        // Density scales it; dark-shirt reduction doesn't touch it.
        let o = UnderbaseOptions {
            density: 128,
            dark_reduce: 1.0,
            black_knockout: 200,
            ..plain()
        };
        let w = white_plane(&img, WhiteMode::SpotChannel, Some(&spot), &o);
        assert_eq!(w.get(0, 0), 128);
        assert_eq!(w.get(1, 0), 0);
        // No spot channel (or a wrong-sized one): no white at all.
        assert!(
            white_plane(&img, WhiteMode::SpotChannel, None, &plain())
                .data
                .iter()
                .all(|&v| v == 0)
        );
        let wrong = Plane::new(3, 1);
        assert!(
            white_plane(&img, WhiteMode::SpotChannel, Some(&wrong), &plain())
                .data
                .iter()
                .all(|&v| v == 0)
        );
    }

    #[test]
    fn fast_erosion_matches_the_naive_one() {
        // Pseudo-random gray plane with flat areas and edges.
        let mut seed = 0x1234_5678u32;
        let mut p = Plane::new(37, 23);
        for v in p.data.iter_mut() {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            *v = if seed >> 30 == 0 {
                0
            } else {
                (seed >> 24) as u8 | 0x80
            };
        }
        for r in 0..8 {
            assert_eq!(erode(&p, r), erode_naive(&p, r), "r = {r}");
        }
    }

    #[test]
    fn spread_grows_and_choke_shrinks_a_square() {
        // 20×20 canvas, opaque 6×6 square at (7,7).
        let img = RgbaImage::from_fn(20, 20, |x, y| {
            let inside = (7..13).contains(&x) && (7..13).contains(&y);
            Rgba([255, 0, 0, if inside { 255 } else { 0 }])
        });
        let count = |p: &Plane| p.data.iter().filter(|&&v| v > 0).count();
        for mode in [WhiteMode::UnderColor, WhiteMode::GradientPositive] {
            let grow = |spread_px, choke_px| {
                white_plane(
                    &img,
                    mode,
                    None,
                    &UnderbaseOptions {
                        choke_px,
                        spread_px,
                        ..Default::default()
                    },
                )
            };
            assert_eq!(count(&grow(0, 0)), 36, "{mode:?}");
            assert_eq!(count(&grow(2, 0)), 100, "{mode:?}: 6×6 spread by 2 → 10×10");
            assert_eq!(count(&grow(0, 2)), 4, "{mode:?}: choked by 2 → 2×2");
            let g = grow(2, 0);
            assert_eq!(g.get(5, 5), g.get(9, 9), "{mode:?}: spread keeps the level");
            assert_eq!(g.get(4, 4), 0);
        }
        // Spreading reaches the canvas edge without wrapping.
        let edge = RgbaImage::from_fn(6, 6, |x, _| Rgba([0, 0, 0, if x == 0 { 255 } else { 0 }]));
        let s = white_plane(
            &edge,
            WhiteMode::UnderColor,
            None,
            &UnderbaseOptions {
                choke_px: 0,
                spread_px: 2,
                ..Default::default()
            },
        );
        assert_eq!(count(&s), 18, "columns 0..=2");
    }
}

// ── halftoned white underbase ────────────────────────────────────────

/// Screen shapes of the halftoned white.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "lowercase")
)]
pub enum WhiteShape {
    #[default]
    Dots,
    Lines,
    Grid,
    /// Error diffusion: fine scattered dots instead of a regular screen.
    Fm,
}

impl WhiteShape {
    pub const ALL: [WhiteShape; 4] = [
        WhiteShape::Dots,
        WhiteShape::Lines,
        WhiteShape::Grid,
        WhiteShape::Fm,
    ];
}

/// A halftoned white underbase: under solid color, only `coverage` of the
/// area gets white, as a screen of full-white dots, so large prints are
/// lighter and softer and use less white. Applied to the white plane after
/// its mode, choke and spread (and calibration), at device resolution.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(default)
)]
pub struct WhiteScreen {
    /// Share of the area that gets white where the white plane is full,
    /// 0..=1 (partial white gets proportionally less).
    pub coverage: f32,
    pub shape: WhiteShape,
    /// Screen frequency in cells per inch (physical, on the film).
    pub lpi: f32,
    /// Screen angle in degrees (physical).
    pub angle_deg: f32,
    /// A solid rim this wide (in 720 dpi pixels, as the white inflation) at
    /// the edge of the white, so outlines stay crisp. 0 = none.
    pub solid_edge_px: u32,
}

impl Default for WhiteScreen {
    fn default() -> Self {
        Self {
            coverage: 0.70,
            shape: WhiteShape::Dots,
            lpi: 45.0,
            angle_deg: 22.5,
            solid_edge_px: 6,
        }
    }
}

/// Screen `white` (device grid: `dpi_x` × `dpi_y`, often non-square) with
/// `ws`: every pixel ends 255 (a full white dot) or 0. Pixels with no white
/// stay 0; within the solid rim they stay full white.
pub fn screen_white(white: &mut Plane, ws: &WhiteScreen, dpi_x: u32, dpi_y: u32) {
    let (w, h) = (white.width, white.height);
    if w == 0 || h == 0 {
        return;
    }
    let cov = ws.coverage.clamp(0.0, 1.0);
    // The solid rim: white pixels within the rim of the white's edge, an
    // ellipse in pixels that is round on film.
    let rim: Option<Vec<bool>> = (ws.solid_edge_px > 0).then(|| {
        let rx = (ws.solid_edge_px as f32 * dpi_x as f32 / 720.0).round() as usize;
        let ry = (ws.solid_edge_px as f32 * dpi_y as f32 / 720.0).round() as usize;
        let mask = Plane {
            width: w,
            height: h,
            data: white
                .data
                .iter()
                .map(|&v| if v > 0 { 255 } else { 0 })
                .collect(),
        };
        let inner = erode_rect(&mask, rx, ry);
        mask.data
            .iter()
            .zip(&inner.data)
            .map(|(&m, &i)| m > 0 && i == 0)
            .collect()
    });
    let keep: Vec<f32> = white.data.iter().map(|&v| v as f32 / 255.0 * cov).collect();
    let on: Vec<bool> = match ws.shape {
        WhiteShape::Fm => crate::knockout::diffuse_pub(&keep, w, h),
        shape => {
            let pattern = match shape {
                WhiteShape::Lines => crate::art_halftone::Pattern::Lines,
                // Square dots (the white screen's "Grid").
                WhiteShape::Grid => crate::art_halftone::Pattern::Square,
                _ => crate::art_halftone::Pattern::Dots,
            };
            let (sin, cos) = ws.angle_deg.to_radians().sin_cos();
            let lpi = ws.lpi.max(1.0);
            let (sx, sy) = (lpi / dpi_x.max(1) as f32, lpi / dpi_y.max(1) as f32);
            (0..w * h)
                .map(|i| {
                    let v = keep[i];
                    if v <= 0.0 {
                        return false;
                    }
                    if v >= 1.0 {
                        return true;
                    }
                    // Physical position in cells, then rotated.
                    let (x, y) = (((i % w) as f32 + 0.5) * sx, ((i / w) as f32 + 0.5) * sy);
                    let (u, t) = (x * cos + y * sin, y * cos - x * sin);
                    v > pattern.threshold(u - u.round(), t - t.round())
                })
                .collect()
        }
    };
    for (i, d) in white.data.iter_mut().enumerate() {
        let solid = rim.as_ref().is_some_and(|r| r[i]);
        *d = if *d > 0 && (solid || on[i]) { 255 } else { 0 };
    }
}

/// Erosion with a (2rx+1) × (2ry+1) rectangle, zero padded.
fn erode_rect(p: &Plane, rx: usize, ry: usize) -> Plane {
    let (w, h) = (p.width, p.height);
    let mut out = p.clone();
    let mut buf = Scratch::default();
    if rx > 0 {
        let mut line = Vec::new();
        for y in 0..h {
            line.clear();
            line.extend_from_slice(&out.data[y * w..(y + 1) * w]);
            filter_1d(&line, rx, true, &mut buf, &mut out.data[y * w..(y + 1) * w]);
        }
    }
    if ry > 0 {
        let mut col = vec![0u8; h];
        let mut res = vec![0u8; h];
        for x in 0..w {
            for (y, c) in col.iter_mut().enumerate() {
                *c = out.data[y * w + x];
            }
            filter_1d(&col, ry, true, &mut buf, &mut res);
            for (y, v) in res.iter().enumerate() {
                out.data[y * w + x] = *v;
            }
        }
    }
    out
}

#[cfg(test)]
mod white_screen_tests {
    use super::*;

    fn full(w: usize, h: usize) -> Plane {
        Plane {
            width: w,
            height: h,
            data: vec![255; w * h],
        }
    }

    /// Longest run of on pixels along rows (x) and along columns (y).
    fn longest_runs(p: &Plane) -> (usize, usize) {
        let (w, h) = (p.width, p.height);
        let on = |x: usize, y: usize| p.data[y * w + x] > 0;
        let run = |cells: &mut dyn Iterator<Item = bool>| {
            let (mut best, mut cur) = (0, 0);
            for c in cells {
                cur = if c { cur + 1 } else { 0 };
                best = best.max(cur);
            }
            best
        };
        let rx = (0..h)
            .map(|y| run(&mut (0..w).map(|x| on(x, y))))
            .max()
            .unwrap();
        let ry = (0..w)
            .map(|x| run(&mut (0..h).map(|y| on(x, y))))
            .max()
            .unwrap();
        (rx, ry)
    }

    #[test]
    fn dots_are_round_on_film_on_the_non_square_grid() {
        // 720 × 1440 dpi, 30 % coverage, 30 lpi at 0°: isolated round dots.
        let mut p = full(720, 1440);
        let ws = WhiteScreen {
            coverage: 0.3,
            lpi: 30.0,
            angle_deg: 0.0,
            solid_edge_px: 0,
            ..Default::default()
        };
        screen_white(&mut p, &ws, 720, 1440);
        let (rx, ry) = longest_runs(&p);
        // Same diameter in inches: twice the pixels vertically.
        let (dx, dy) = (rx as f32 / 720.0, ry as f32 / 1440.0);
        assert!(
            (dx / dy - 1.0).abs() < 0.12,
            "{rx} px across vs {ry} px down"
        );
        // A dot of 30 % of a 1/30 in cell: diameter ≈ 0.62 cell.
        assert!((dx * 30.0 - 0.62).abs() < 0.08, "{dx} in");
        let share = p.data.iter().filter(|&&v| v > 0).count() as f32 / p.data.len() as f32;
        assert!((share - 0.3).abs() < 0.02, "{share}");
    }

    #[test]
    fn solid_edge_keeps_the_rim_of_the_white_solid() {
        let (w, h) = (300, 600);
        let mut p = Plane {
            width: w,
            height: h,
            data: vec![0; w * h],
        };
        for y in 100..500 {
            for x in 50..250 {
                p.data[y * w + x] = 255;
            }
        }
        let before = p.clone();
        let ws = WhiteScreen {
            coverage: 0.2,
            solid_edge_px: 6,
            ..Default::default()
        };
        screen_white(&mut p, &ws, 720, 1440);
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                if before.data[i] == 0 {
                    assert_eq!(p.data[i], 0, "no new white");
                    continue;
                }
                // 6 px across, 12 rows down, from the block's edge.
                let rim = !(56..244).contains(&x) || !(112..488).contains(&y);
                if rim {
                    assert_eq!(p.data[i], 255, "rim at ({x}, {y}) is solid");
                }
            }
        }
        let inner: Vec<u8> = (200..400)
            .flat_map(|y| (100..200).map(move |x| (x, y)))
            .map(|(x, y)| p.data[y * w + x])
            .collect();
        let share = inner.iter().filter(|&&v| v > 0).count() as f32 / inner.len() as f32;
        assert!((share - 0.2).abs() < 0.04, "inside: {share}");
    }

    #[test]
    fn fm_and_lines_keep_the_coverage_and_partial_white_gets_less() {
        for shape in [WhiteShape::Fm, WhiteShape::Lines, WhiteShape::Grid] {
            let mut p = Plane {
                width: 400,
                height: 800,
                data: vec![128; 400 * 800],
            };
            let ws = WhiteScreen {
                coverage: 0.8,
                shape,
                solid_edge_px: 0,
                ..Default::default()
            };
            screen_white(&mut p, &ws, 720, 1440);
            assert!(p.data.iter().all(|&v| v == 0 || v == 255));
            let share = p.data.iter().filter(|&&v| v > 0).count() as f32 / p.data.len() as f32;
            // Half white × 80 % coverage.
            assert!((share - 0.4).abs() < 0.03, "{shape:?}: {share}");
        }
    }

    #[test]
    fn a_knockout_of_zero_keeps_the_reduced_white_under_pure_black() {
        let black = image::Rgba([0, 0, 0, 255]);
        let opt = |ko| UnderbaseOptions {
            dark_reduce: 0.5,
            black_knockout: ko,
            ..Default::default()
        };
        assert!((dark_factor(&black, &opt(0)) - 0.5).abs() < 1e-6);
        // With a knockout, pure black still gets none.
        assert_eq!(dark_factor(&black, &opt(26)), 0.0);
        // No reduction: all the white, knockout or not.
        let off = UnderbaseOptions {
            black_knockout: 26,
            ..Default::default()
        };
        assert_eq!(dark_factor(&black, &off), 1.0);
    }
}
