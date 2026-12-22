//! Garment knockout: let the shirt show through instead of printing it.
//!
//! DTF prints every pixel it is given, with a white underbase behind it. On a
//! black shirt, black (and near-black shadow) ink printed over white is wasted
//! ink and a heavier, stiffer transfer; the shirt itself is already black.
//! A knockout removes the parts of the artwork that match the garment color,
//! and fades the transition through halftone dots, because DTF can't print
//! partial transparency (a soft edge prints as thin, speckled white).
//!
//! How it works (`tools/knockout/KNOCKOUT.md`):
//!
//! 1. **Difference to the garment.** Each pixel is composited over the
//!    garment color and compared with it, channel by channel (a "difference"
//!    blend), then reduced to one value, the root mean square of the three
//!    channel differences: `d = alpha × rms(|rgb − garment|)`, 0..1. A pixel
//!    the color of the shirt, or a transparent one, has `d = 0`. On grays
//!    this equals the brightness difference (what a grayscale difference
//!    gives); unlike brightness, it also keeps colors that differ from the
//!    shirt in hue but not in lightness (blue art on a red shirt).
//! 2. **Range.** `d ≤ start` is knocked out completely, `d ≥ end` kept
//!    completely, linear in between: the soft "keep" amount.
//! 3. **Screen.** The keep amount becomes fully opaque or fully clear pixels
//!    through a halftone screen (dots, lines, crosses or squares at a given
//!    frequency and angle, the same shapes as [`crate::art_halftone`], whose
//!    dot area equals the keep amount) or through error diffusion.
//!
//! Where a pixel stays, its color is kept and it becomes fully opaque; where
//! it goes, it becomes fully transparent. The white underbase comes from
//! alpha, so it follows the dots by itself (and the usual choke applies).
//! Black, white and any other garment color are the same calculation.

use image::{Rgba, RgbaImage};

use crate::art_halftone::{FadeCurve, Pattern};

/// How the soft keep amount becomes on/off pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(tag = "kind", rename_all = "lowercase")
)]
pub enum Screen {
    /// An amplitude-modulated screen: `lpi` cells per inch at `angle_deg`.
    Halftone {
        pattern: Pattern,
        lpi: f32,
        angle_deg: f32,
    },
    /// Error diffusion (Floyd–Steinberg): fine, frequency-modulated dots.
    Diffusion,
}

impl Default for Screen {
    fn default() -> Self {
        Screen::Halftone {
            pattern: Pattern::Dots,
            lpi: DEFAULT_LPI,
            angle_deg: DEFAULT_ANGLE,
        }
    }
}

/// Default screen frequency: coarse enough that every dot is several
/// printer pixels wide and holds powder, fine enough to read as a tone at
/// arm's length (common DTF halftone practice is 25–45 lpi).
pub const DEFAULT_LPI: f32 = 35.0;
/// Default angle: off the horizontal and vertical, so the dot rows don't
/// line up with the print passes or the garment's weave.
pub const DEFAULT_ANGLE: f32 = 22.5;
/// Default range start: up to 10 % different from the garment is gone.
pub const DEFAULT_START: f32 = 0.10;
/// Default range end: 40 % or more different is printed solid.
pub const DEFAULT_END: f32 = 0.40;

/// Black, white and the "any color" preset garments.
pub const BLACK: [u8; 3] = [0, 0, 0];
pub const WHITE: [u8; 3] = [255, 255, 255];

#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(default)
)]
pub struct Knockout {
    /// The garment color the artwork is printed on.
    pub garment: [u8; 3],
    /// Difference (0..1) at or below which a pixel is knocked out.
    pub start: f32,
    /// Difference (0..1) at or above which a pixel is kept solid.
    pub end: f32,
    pub screen: Screen,
    /// Resolution of the image the knockout runs on, for the screen's cell
    /// size. Set from the item when the knockout is set; scaled for
    /// display proxies ([`Self::scaled`]).
    pub px_per_inch: f32,
    /// The keep amount → dot size before the fade is screened (the same
    /// curve as the halftone's: the panel sets one screen for both).
    pub curve: FadeCurve,
}

impl Default for Knockout {
    fn default() -> Self {
        Self {
            garment: BLACK,
            start: DEFAULT_START,
            end: DEFAULT_END,
            screen: Screen::default(),
            px_per_inch: 300.0,
            curve: FadeCurve::LINEAR,
        }
    }
}

/// Smallest screen cell, in pixels: below this the dots would be one or two
/// pixels and the screen is no longer a pattern.
const MIN_CELL: f32 = 2.0;

impl Knockout {
    /// A knockout for `garment` with the defaults, on an image of
    /// `px_per_inch`.
    pub fn for_garment(garment: [u8; 3], px_per_inch: f32) -> Self {
        Self {
            garment,
            px_per_inch,
            ..Default::default()
        }
    }

    /// The same knockout on a copy of the image scaled by `k`.
    pub fn scaled(&self, k: f32) -> Self {
        Self {
            px_per_inch: self.px_per_inch * k,
            ..*self
        }
    }

    /// Difference to the garment, 0..1 (step 1).
    pub fn difference(&self, p: &Rgba<u8>) -> f32 {
        let [r, g, b, a] = p.0;
        let d = |c: u8, gc: u8| (c as f32 - gc as f32).abs();
        let [gr, gg, gb] = self.garment;
        let (dr, dg, db) = (d(r, gr), d(g, gg), d(b, gb));
        let rms = ((dr * dr + dg * dg + db * db) / 3.0).sqrt();
        (rms / 255.0) * (a as f32 / 255.0)
    }

    /// How much of a pixel to keep, 0..1 (steps 1 and 2).
    pub fn keep(&self, p: &Rgba<u8>) -> f32 {
        let d = self.difference(p);
        let (lo, hi) = (self.start.min(self.end), self.start.max(self.end));
        if d <= lo {
            0.0
        } else if d >= hi {
            1.0
        } else {
            (d - lo) / (hi - lo)
        }
    }

    /// Cell size of a halftone screen in pixels.
    fn cell(&self, lpi: f32) -> f32 {
        (self.px_per_inch.max(1.0) / lpi.max(1.0)).max(MIN_CELL)
    }
}

/// Apply `k` in place: every pixel ends fully opaque (color kept) or fully
/// transparent.
pub fn apply(img: &mut RgbaImage, k: &Knockout) {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let keep: Vec<f32> = img.pixels().map(|p| k.curve.apply(k.keep(p))).collect();
    let on: Vec<bool> = match k.screen {
        Screen::Halftone {
            pattern,
            lpi,
            angle_deg,
        } => {
            let cell = k.cell(lpi);
            let (sin, cos) = angle_deg.to_radians().sin_cos();
            (0..w * h)
                .map(|i| {
                    let v = keep[i];
                    if v <= 0.0 {
                        return false;
                    }
                    if v >= 1.0 {
                        return true;
                    }
                    let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
                    let (u, t) = ((x * cos + y * sin) / cell, (y * cos - x * sin) / cell);
                    v > pattern.threshold(u - u.round(), t - t.round())
                })
                .collect()
        }
        Screen::Diffusion => diffuse(&keep, w, h),
    };
    for (p, on) in img.pixels_mut().zip(on) {
        p.0[3] = if on { 255 } else { 0 };
    }
}

/// Floyd–Steinberg on 0..1 amounts (for the halftoned white too).
pub(crate) fn diffuse_pub(keep: &[f32], w: usize, h: usize) -> Vec<bool> {
    diffuse(keep, w, h)
}

/// Floyd–Steinberg on the keep amounts, serpentine.
fn diffuse(keep: &[f32], w: usize, h: usize) -> Vec<bool> {
    let mut err = keep.to_vec();
    let mut on = vec![false; w * h];
    for y in 0..h {
        let ltr = y % 2 == 0;
        for i in 0..w {
            let x = if ltr { i } else { w - 1 - i };
            let at = y * w + x;
            let v = err[at];
            let o = v >= 0.5;
            on[at] = o;
            let e = v - if o { 1.0 } else { 0.0 };
            let mut push = |dx: isize, dy: usize, f: f32| {
                let nx = x as isize + if ltr { dx } else { -dx };
                if nx >= 0 && (nx as usize) < w && y + dy < h {
                    err[(y + dy) * w + nx as usize] += e * f;
                }
            };
            push(1, 0, 7.0 / 16.0);
            push(-1, 1, 3.0 / 16.0);
            push(0, 1, 5.0 / 16.0);
            push(1, 1, 1.0 / 16.0);
        }
    }
    on
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::semi_transparent;

    /// A horizontal ramp from black to white, opaque, `w` × `h`.
    fn ramp(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_fn(w, h, |x, _| {
            let v = (x * 255 / (w - 1)) as u8;
            Rgba([v, v, v, 255])
        })
    }

    #[test]
    fn keep_follows_the_difference_to_the_garment() {
        let k = Knockout::default();
        assert_eq!(
            k.keep(&Rgba([0, 0, 0, 255])),
            0.0,
            "the garment itself goes"
        );
        assert_eq!(k.keep(&Rgba([20, 20, 20, 255])), 0.0, "near-black goes");
        assert_eq!(
            k.keep(&Rgba([200, 200, 200, 255])),
            1.0,
            "far from black stays"
        );
        assert_eq!(
            k.keep(&Rgba([255, 255, 255, 0])),
            0.0,
            "transparent stays clear"
        );
        let mid = k.keep(&Rgba([64, 64, 64, 255]));
        assert!(mid > 0.0 && mid < 1.0, "{mid}");
        // White garment: the same calculation, mirrored.
        let w = Knockout::for_garment(WHITE, 300.0);
        assert_eq!(w.keep(&Rgba([250, 250, 250, 255])), 0.0);
        assert_eq!(w.keep(&Rgba([0, 0, 0, 255])), 1.0);
        // A red shirt knocks out red, keeps blue.
        let r = Knockout::for_garment([200, 30, 40], 300.0);
        assert_eq!(r.keep(&Rgba([205, 35, 38, 255])), 0.0);
        assert_eq!(r.keep(&Rgba([20, 40, 220, 255])), 1.0);
    }

    #[test]
    fn every_screen_leaves_only_solid_or_clear_pixels_with_the_right_coverage() {
        for screen in [
            Screen::default(),
            Screen::Halftone {
                pattern: Pattern::Lines,
                lpi: 25.0,
                angle_deg: 45.0,
            },
            Screen::Halftone {
                pattern: Pattern::Grid,
                lpi: 45.0,
                angle_deg: 0.0,
            },
            Screen::Diffusion,
        ] {
            let k = Knockout {
                screen,
                ..Default::default()
            };
            let mut img = ramp(600, 200);
            let soft: Vec<f32> = img.pixels().map(|p| k.keep(p)).collect();
            apply(&mut img, &k);
            assert_eq!(semi_transparent(&img), 0, "{screen:?}");
            // Coverage per column band matches the keep amount (±6 %).
            for band in 0..6 {
                let (x0, x1) = (band * 100, band * 100 + 100);
                let (mut want, mut got, mut n) = (0.0, 0.0, 0.0);
                for y in 0..200 {
                    for x in x0..x1 {
                        want += soft[(y * 600 + x) as usize];
                        got += (img.get_pixel(x, y).0[3] == 255) as u32 as f32;
                        n += 1.0;
                    }
                }
                assert!(
                    (want / n - got / n).abs() < 0.06,
                    "{screen:?} band {band}: {} vs {}",
                    got / n,
                    want / n
                );
            }
            // Color is untouched where the pixel stays.
            assert!(img.pixels().all(|p| p.0[3] == 0 || p.0[0] == p.0[1]));
        }
    }

    #[test]
    fn white_underbase_follows_the_dots_through_the_edit_stack() {
        use crate::edit::{Edits, apply as apply_edits};
        use crate::underbase::{UnderbaseOptions, WhiteMode, white_plane};
        // A soft-edged gray disc on transparent, knocked out for a black shirt.
        let src = RgbaImage::from_fn(240, 240, |x, y| {
            let r = ((x as f32 - 120.0).hypot(y as f32 - 120.0) / 110.0).min(1.0);
            let v = (255.0 * (1.0 - r)) as u8;
            Rgba([v, v, v, (255.0 * (1.0 - r * r)) as u8])
        });
        assert!(semi_transparent(&src) > 0);
        let e = Edits {
            knockout: Some(Knockout::default()),
            ..Default::default()
        };
        let out = apply_edits(&src, &e);
        assert_eq!(semi_transparent(&out), 0, "only solid or clear pixels");
        let kept = out.pixels().filter(|p| p.0[3] == 255).count();
        let visible = src.pixels().filter(|p| p.0[3] > 0).count();
        assert!(
            kept > 0 && kept < visible,
            "{kept} of {visible}: the dark rim fades out"
        );
        let opt = UnderbaseOptions {
            choke_px: 0,
            ..Default::default()
        };
        let white = white_plane(&out, WhiteMode::UnderColor, None, &opt);
        for (i, p) in out.pixels().enumerate() {
            assert_eq!(
                white.data[i] > 0,
                p.0[3] == 255,
                "pixel {i}: white only under kept dots"
            );
        }
        // The proxy pipeline uses the same dots per inch.
        assert_eq!(e.scaled(0.25).knockout.unwrap().px_per_inch, 75.0);
    }

    #[test]
    fn the_fade_curve_shapes_the_fade_before_the_screen() {
        // A 50 % keep everywhere (start 0, end 100 %, mid gray on black).
        let base = Knockout {
            start: 0.0,
            end: 1.0,
            ..Default::default()
        };
        let cov = |k: &Knockout| {
            let mut img = RgbaImage::from_pixel(300, 300, Rgba([128, 128, 128, 255]));
            apply(&mut img, k);
            img.pixels().filter(|p| p.0[3] == 255).count() as f32 / 90_000.0
        };
        let linear = cov(&base);
        assert!((linear - 0.5).abs() < 0.05, "{linear}");
        let shrunk = cov(&Knockout {
            curve: FadeCurve {
                gamma: 2.0,
                ..FadeCurve::LINEAR
            },
            ..base
        });
        assert!((shrunk - 0.25).abs() < 0.05, "{shrunk}");
        // The black point drops the whole fade, the white point fills it.
        for (curve, want) in [
            (
                FadeCurve {
                    black: 0.6,
                    ..FadeCurve::LINEAR
                },
                0.0,
            ),
            (
                FadeCurve {
                    white: 0.4,
                    ..FadeCurve::LINEAR
                },
                1.0,
            ),
        ] {
            assert_eq!(cov(&Knockout { curve, ..base }), want);
        }
    }

    #[test]
    fn halftone_dots_are_cells_of_the_requested_size() {
        // 50 % gray on black at 300 ppi, 30 lpi: 10 px cells, so a row
        // through the dot centers switches on and off every ~10 px.
        let k = Knockout {
            start: 0.0,
            end: 1.0,
            screen: Screen::Halftone {
                pattern: Pattern::Dots,
                lpi: 30.0,
                angle_deg: 0.0,
            },
            ..Default::default()
        };
        let mut img = RgbaImage::from_pixel(200, 20, Rgba([128, 128, 128, 255]));
        apply(&mut img, &k);
        let row: Vec<bool> = (0..200).map(|x| img.get_pixel(x, 10).0[3] == 255).collect();
        let runs = row.windows(2).filter(|w| w[0] != w[1]).count();
        assert!((36..=44).contains(&runs), "{runs} edges over 20 cells");
        // A proxy at half size keeps the same dots per inch.
        assert_eq!(k.scaled(0.5).px_per_inch, 150.0);
    }
}

#[cfg(test)]
mod bench {
    use super::*;

    /// `cargo test --release -p opendtf-rip knockout::bench -- --ignored --nocapture`
    #[test]
    #[ignore = "timing only"]
    fn knockout_speed() {
        for (w, h) in [(1600, 1067), (6000, 4000)] {
            let src = RgbaImage::from_fn(w, h, |x, y| {
                Rgba([(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8, 255])
            });
            for screen in [Screen::default(), Screen::Diffusion] {
                let mut img = src.clone();
                let t = std::time::Instant::now();
                apply(
                    &mut img,
                    &Knockout {
                        screen,
                        ..Default::default()
                    },
                );
                println!(
                    "{w}×{h} {screen:?}: {:.1} ms",
                    t.elapsed().as_secs_f64() * 1000.0
                );
            }
        }
    }
}
