//! Off-thread preview rendering: runs the real job encoder at preview
//! resolution, then decodes the job back into a garment view and per-ink layers.

use image::{RgbaImage, imageops};
use opendtf_protocol::job::{Job, pixel};
use opendtf_rip::color::ColorOptions;
use opendtf_rip::job::{BuiltinColor, CmykDrops, JobOptions, build_job};
use opendtf_rip::underbase::{SpotPlane, WhiteMode};

/// Preview width in output pixels across the print.
const PREVIEW_PX: f32 = 640.0;
/// The job is rendered at this many device pixels per preview pixel across
/// (and twice that down, matching 720 × 1440), then averaged, so halftone
/// dots blend into the tone the eye sees on fabric.
const SUPERSAMPLE: u32 = 2;
/// Visual dot-gain exponent for the garment preview (1.0 = none).
pub(crate) const DOT_GAIN: f32 = 2.5;

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub width_mm: f32,
    pub mirror: bool,
    pub dot_max: f32,
    /// White inflation in device pixels at 720 dpi: negative = choke,
    /// positive = spread. Scaled to the grid the job is rendered at.
    pub inflate_px: i32,
    /// Ink volume per channel in percent, K C M Y (−100…+100; 0 = unchanged).
    pub ink_volume: [i32; 4],
    pub white_mode: WhiteMode,
    /// The item's spot white channel, registered with its working image.
    pub spot_white: Option<SpotPlane>,
    /// Read the spot channel the other way round.
    pub spot_invert: bool,
    /// CMYK uses small and large drops (false = small only, vendor-like).
    pub large_drops: bool,
    /// Dark-shirt mode: reduce white under dark color, 0.0..=1.0.
    pub dark_reduce: f32,
    /// Luma 0.0..=1.0 at or below which dark-shirt mode prints no white.
    pub black_knockout: f32,
    /// ICC color management (`None` = built-in conversion). With a profile,
    /// the garment preview is a soft proof through the printer profile.
    pub color: Option<ColorOptions>,
    /// Halftoned white underbase (`None` = solid white).
    pub white_screen: Option<opendtf_rip::underbase::WhiteScreen>,
    /// The built-in color model used without a printer profile: the
    /// printer model's own for the print mode.
    pub builtin_color: BuiltinColor,
    /// The built-in's inks scaled for the print mode's rows (1.0 when the
    /// model was made for it; 0.75 for a 720 × 1080 model at 1440).
    pub builtin_scale: f32,
    /// Three drop sizes on K C M Y (the M1630 Pro's 720 × 1080 SML).
    pub three_drops: bool,
    /// Smooth outlines at print resolution (always on; off reproduces
    /// 1.12.4's raster for the locked tests).
    pub smooth_edges: bool,
    /// The print step's filter (the design's method).
    pub resample: opendtf_rip::resample::Kernel,
    /// Pure colors: exact primaries as solid ink.
    pub pure_colors: bool,
}

/// The built-in color model for a printer profile's `[color] builtin`.
pub fn builtin_color_for(c: opendtf_protocol::printers::ColorBuiltin) -> BuiltinColor {
    match c {
        opendtf_protocol::printers::ColorBuiltin::M1630Pro => BuiltinColor::M1630,
        opendtf_protocol::printers::ColorBuiltin::M1630Original => BuiltinColor::M1630Original,
        opendtf_protocol::printers::ColorBuiltin::M1630Pro1080 => BuiltinColor::M1630Pro1080,
        opendtf_protocol::printers::ColorBuiltin::M1630ProSml1080 => BuiltinColor::M1630ProSml1080,
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            width_mm: 100.0,
            mirror: true,
            dot_max: 0.8,
            inflate_px: 0,
            ink_volume: [0; 4],
            white_mode: WhiteMode::UnderColor,
            spot_white: None,
            spot_invert: false,
            large_drops: true,
            dark_reduce: 0.0,
            black_knockout: 0.1,
            color: None,
            white_screen: None,
            builtin_color: BuiltinColor::M1630,
            builtin_scale: 1.0,
            three_drops: false,
            smooth_edges: true,
            resample: opendtf_rip::resample::Kernel::Triangle,
            pure_colors: false,
        }
    }
}

/// An RGBA buffer ready to hand to `rune::Pixels`.
pub struct Rgba {
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

pub struct Rendered {
    /// The film look: the transfer over dark film (not mirrored).
    pub garment: Rgba,
    /// What [`composite`] needs to show the transfer on any shirt color.
    pub cells: std::sync::Arc<ProofCells>,
    /// K C M Y W, ink drawn on a neutral background.
    pub layers: [Rgba; 5],
    /// Ink coverage per channel in percent (K C M Y W).
    pub coverage: [f32; 5],
    /// Ink use over the artwork, see [`Ink`].
    pub ink: Ink,
    #[allow(dead_code)] // kept for job-size estimates in tests and the CLI
    pub height_mm: f32,
    /// Size of the full-resolution job that printing would produce.
    #[allow(dead_code)]
    pub job_bytes: u64,
}

/// How much ink a rendered item uses, measured on the halftoned job and
/// expressed like the separation's percentages (100 % = a solid channel
/// before the dot cap), so it compares with the total ink limit.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Ink {
    /// Mean ink per channel K C M Y over the artwork area, percent.
    pub channels: [f32; 4],
    /// Share of the artwork area under white, percent.
    pub white: f32,
    /// The heaviest spot: C + M + Y + K averaged over small patches, percent.
    pub max: f32,
    /// The artwork area (device pixels that get any ink or white), mm².
    pub area_mm2: f32,
    /// Ink in the job per device pixel of the item's rectangle, picoliters,
    /// K C M Y W (drops × 5 / 7.5 pl): times the item's device pixels is its
    /// ink (before the weave repeats white; see `cost::fired_ml`).
    pub pl_per_px: [f32; 5],
}

impl Ink {
    /// Total ink: C + M + Y + K over the artwork area, percent.
    pub fn total(&self) -> f32 {
        self.channels.iter().sum()
    }
}

/// The garment view's inputs, one entry per preview cell: ink coverage
/// after dot gain (K C M Y W) and, with a printer profile, the soft proof
/// (RGBA, the color over a full white base).
pub struct ProofCells {
    pub w: u32,
    pub h: u32,
    pub cells: Vec<[f32; 5]>,
    pub proof: Option<Vec<u8>>,
}

/// The dark film behind the film look.
const FILM: [f32; 3] = [38.0, 40.0, 48.0];

/// The transfer as it looks on `garment` (`None`: on dark film). Cheap
/// next to a render: one pass over the preview cells.
///
/// The result is transparent where no ink lands. On a garment, the pixels
/// are un-premultiplied against the shirt so that, drawn over a sheet
/// filled with that shirt color, each cell shows exactly the blended color.
pub fn composite(c: &ProofCells, garment: Option<[u8; 3]>) -> Rgba {
    let shirt = garment.map_or(FILM, |g| g.map(f32::from));
    let mut data = Vec::with_capacity(c.cells.len() * 4);
    for (i, e) in c.cells.iter().enumerate() {
        let [k, cy, m, yy, wh] = *e;
        let base: [f32; 3] = std::array::from_fn(|i| shirt[i] + (255.0 - shirt[i]) * wh);
        let px: [f32; 3] = match &c.proof {
            // The proof is the color over a full white base; scale by the
            // actual base so thin white still shows the shirt.
            Some(q) => std::array::from_fn(|ch| base[ch] * q[i * 4 + ch] as f32 / 255.0),
            None => [
                base[0] * (1.0 - cy) * (1.0 - k),
                base[1] * (1.0 - m) * (1.0 - k),
                base[2] * (1.0 - yy) * (1.0 - k),
            ],
        };
        let alpha = e.iter().cloned().fold(0.0f32, f32::max);
        let px = match garment {
            // Drawn over the shirt with `alpha`, this gives `px` exactly.
            Some(_) if alpha > 0.0 => {
                std::array::from_fn(|ch| shirt[ch] + (px[ch] - shirt[ch]) / alpha)
            }
            _ => px,
        };
        data.extend(px.iter().map(|v| v.clamp(0.0, 255.0) as u8));
        data.push((alpha * 255.0) as u8);
    }
    Rgba {
        w: c.w,
        h: c.h,
        data,
    }
}

/// Preview cells averaged together for [`Ink::max`] (each way).
const MAX_PATCH: u32 = 4;

/// Wire value → relative drop volume (0, 5 pl, 7.5 pl).
pub(crate) fn drop_weight(v: u8) -> f32 {
    match v {
        2 => 0.667,
        3 => 1.0,
        _ => 0.0,
    }
}

/// Job options for the app's settings at the given device grid. The preview
/// and the printed sheet both go through this, so what you see is what prints.
/// Never mirrored here: the sheet compositor mirrors each design in its box.
pub fn job_options(s: &Settings, dpi_x: u32, dpi_y: u32) -> JobOptions {
    let mut opt = JobOptions {
        dpi_x,
        dpi_y,
        width_mm: s.width_mm,
        mirror: false,
        dot_max: s.dot_max,
        ink_volume: s.ink_volume.map(|p| 1.0 + p as f32 / 100.0),
        white_mode: s.white_mode,
        spot_white: s.spot_white.as_ref().map(|p| {
            if s.spot_invert {
                let mut inv = (*p.0).clone();
                inv.iter_mut().for_each(|v| *v = 255 - *v);
                SpotPlane(std::sync::Arc::new(inv))
            } else {
                p.clone()
            }
        }),
        cmyk_drops: if s.three_drops {
            CmykDrops::ThreeDrops
        } else if s.large_drops {
            CmykDrops::SmallLarge
        } else {
            CmykDrops::SmallOnly
        },
        ..Default::default()
    };
    // Inflation is set in 720 dpi pixels; previews render coarser, so scale
    // it (the printed job, at 720 dpi across, is unchanged).
    let px = (s.inflate_px.unsigned_abs() as f32 * dpi_x as f32 / 720.0).round() as usize;
    if s.inflate_px < 0 {
        opt.underbase.choke_px = px;
    } else {
        opt.underbase.spread_px = px;
    }
    opt.underbase.dark_reduce = s.dark_reduce;
    opt.underbase.black_knockout = (s.black_knockout.clamp(0.0, 1.0) * 255.0).round() as u8;
    opt.color = s.color.clone();
    // Without a printer profile: OpenDTF's built-in profile for this model.
    opt.builtin_color = s.builtin_color;
    if opt.color.is_none() && s.builtin_scale != 1.0 {
        opt.ink_volume = opt.ink_volume.map(|v| v * s.builtin_scale);
    }
    opt.white_screen = s.white_screen;
    opt.smooth_edges = s.smooth_edges;
    opt.resample = s.resample;
    opt.pure_colors = s.pure_colors;
    opt
}

fn opt_dpi(d: u32) -> f32 {
    d.max(1) as f32
}

pub fn render(img: &RgbaImage, s: Settings) -> Result<Rendered, String> {
    if img.width() == 0 || img.height() == 0 {
        return Err("image is empty".into());
    }
    let width_in = s.width_mm / 25.4;
    // Keep the device's 1:2 aspect (720 × 1440) so halftone and edges look right.
    let dpi_x = (PREVIEW_PX * SUPERSAMPLE as f32 / width_in)
        .max(1.0)
        .round() as u32;
    let opt = job_options(&s, dpi_x, dpi_x * 2);
    let bytes = build_job(img, &opt);
    let job = Job::parse(&bytes).map_err(|e| e.to_string())?;
    let h = job.header;

    let (bx, by) = (SUPERSAMPLE, SUPERSAMPLE * 2);
    let (jw, rows) = (h.width_px, h.rows);
    let (w, ph) = (jw.div_ceil(bx), rows.div_ceil(by));
    let cell = 1.0 / (bx * by) as f32;
    let mut cov = [[0f32; 5]; 1].repeat((w * ph) as usize);
    let mut totals = [0f64; 5];
    let mut pl = [0f64; 5];
    // Ink per channel in separation terms: a large drop (or, with small
    // drops only, any drop) is one full dot of the capped tone.
    let tone = |v: u8| match (s.large_drops, v) {
        (_, 0) => 0.0,
        (true, v) => drop_weight(v),
        (false, _) => 1.0,
    };
    let mut tones = [[0f32; 4]; 1].repeat((w * ph) as usize);
    let mut tone_sum = [0f64; 4];
    let mut inked = vec![false; jw as usize];
    let mut art_px = 0u64;
    for y in 0..rows {
        inked.fill(false);
        for c in 0..5 {
            let row = job.row(c, y);
            if row.iter().all(|&b| b == 0) {
                continue;
            }
            for x in 0..jw {
                let v = pixel(row, x, 2);
                let d = drop_weight(v);
                if d > 0.0 {
                    let i = ((y / by) * w + x / bx) as usize;
                    cov[i][c as usize] += d * cell;
                    totals[c as usize] += 1.0;
                    pl[c as usize] += if v == 2 {
                        crate::cost::SMALL_PL
                    } else {
                        crate::cost::LARGE_PL
                    };
                    inked[x as usize] = true;
                    if c < 4 {
                        let t = tone(v);
                        tones[i][c as usize] += t * cell;
                        tone_sum[c as usize] += t as f64;
                    }
                }
            }
        }
        art_px += inked.iter().filter(|&&b| b).count() as u64;
    }
    let cap = s.dot_max.clamp(0.01, 1.0);
    let ink = {
        let area = art_px.max(1) as f64;
        let pct = |t: f64| (t / area * 100.0 / cap as f64) as f32;
        // The heaviest patch of MAX_PATCH × MAX_PATCH preview cells.
        let mut max = 0f32;
        for py in (0..ph).step_by(MAX_PATCH as usize) {
            for px in (0..w).step_by(MAX_PATCH as usize) {
                let (mut sum, mut n) = (0f32, 0u32);
                for y in py..(py + MAX_PATCH).min(ph) {
                    for x in px..(px + MAX_PATCH).min(w) {
                        sum += tones[(y * w + x) as usize].iter().sum::<f32>();
                        n += 1;
                    }
                }
                max = max.max(sum / n.max(1) as f32);
            }
        }
        let px_mm2 = (25.4 / opt_dpi(dpi_x)) * (25.4 / opt_dpi(dpi_x * 2));
        Ink {
            channels: tone_sum.map(pct),
            white: (totals[4] / area * 100.0) as f32,
            max: max * 100.0 / cap,
            area_mm2: art_px as f32 * px_mm2,
            pl_per_px: pl.map(|p| (p / (jw as f64 * rows as f64).max(1.0)) as f32),
        }
    };

    // Soft proof: the artwork through the printer profile (and calibration)
    // to sRGB, one pixel per preview cell.
    let proof = match &s.color {
        Some(cm) => {
            let small = imageops::resize(img, w, ph, imageops::FilterType::Triangle);
            Some(cm.proof(&small).map_err(|e| e.to_string())?)
        }
        None => None,
    };

    // Per-cell ink after dot gain, kept so the garment view can be
    // composited again on another shirt color without re-rendering.
    let mut cells = Vec::with_capacity(cov.len());
    let mut layers: [Vec<u8>; 5] = Default::default();
    let tint: [[f32; 3]; 5] = [
        [20.0, 20.0, 24.0],
        [0.0, 160.0, 220.0],
        [220.0, 0.0, 140.0],
        [240.0, 210.0, 0.0],
        [250.0, 250.0, 250.0],
    ];
    for p in &cov {
        // Ink spreads on film (dot gain): 60 % dot area reads close to solid.
        let e = p.map(|v| 1.0 - (1.0 - v.min(1.0)).powf(DOT_GAIN));
        cells.push(e);
        for (i, layer) in layers.iter_mut().enumerate() {
            layer.extend(tint[i].iter().map(|v| *v as u8));
            layer.push((e[i] * 255.0) as u8);
        }
    }
    let cells = ProofCells {
        w,
        h: ph,
        cells,
        proof: proof.map(|p| p.into_raw()),
    };
    let n = (jw as f64) * (rows as f64);
    let full_w = (s.width_mm / 25.4 * 720.0).round() as u64;
    let full_rows =
        (s.width_mm / 25.4 * img.height() as f32 / img.width() as f32 * 1440.0).round() as u64;
    let row_bytes = (full_w * 2).div_ceil(8).div_ceil(4) * 4;
    Ok(Rendered {
        garment: composite(&cells, None),
        cells: std::sync::Arc::new(cells),
        layers: layers.map(|data| Rgba { w, h: ph, data }),
        coverage: totals.map(|t| (t * 100.0 / n) as f32),
        ink,
        height_mm: s.width_mm * img.height() as f32 / img.width() as f32,
        job_bytes: 48 + 5 * full_rows * row_bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba as Px;

    #[test]
    fn renders_a_red_square_with_white_underneath() {
        let img = RgbaImage::from_fn(40, 40, |x, y| {
            if (10..30).contains(&x) && (10..30).contains(&y) {
                Px([255, 0, 0, 255])
            } else {
                Px([0, 0, 0, 0])
            }
        });
        let r = render(
            &img,
            Settings {
                width_mm: 20.0,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            r.coverage[4] > 10.0,
            "white under the square: {:?}",
            r.coverage
        );
        assert!(
            r.coverage[2] > 5.0 && r.coverage[3] > 5.0,
            "red = M + Y: {:?}",
            r.coverage
        );
        // Only a sliver of cyan from the resampled (darkened) edge pixels.
        assert!(
            r.coverage[1] < r.coverage[2] / 10.0,
            "no cyan in red: {:?}",
            r.coverage
        );
        assert_eq!(r.garment.data.len() as u32, r.garment.w * r.garment.h * 4);
        assert!((r.height_mm - 20.0).abs() < 0.01);
    }

    #[test]
    fn halftoned_white_lowers_the_white_ink_and_keeps_the_color() {
        let red = RgbaImage::from_pixel(120, 120, Px([220, 40, 40, 255]));
        let st = |ws| Settings {
            width_mm: 80.0,
            white_screen: ws,
            ..Default::default()
        };
        let solid = render(&red, st(None)).unwrap();
        let ws = opendtf_rip::underbase::WhiteScreen {
            coverage: 0.5,
            ..Default::default()
        };
        let half = render(&red, st(Some(ws))).unwrap();
        for c in 0..4 {
            assert_eq!(solid.coverage[c], half.coverage[c], "CMYK {c} unchanged");
        }
        // About half the white (the solid edge adds a little).
        let ratio = half.coverage[4] / solid.coverage[4];
        assert!((0.45..0.62).contains(&ratio), "white {ratio}");
        assert!(half.ink.white < solid.ink.white, "the estimate sees it");
    }

    #[test]
    fn ink_use_reads_like_the_separation() {
        // Solid red through the built-in M1630 profile: mostly M and Y, as
        // much ink as the model gives (the estimate reads before the cap).
        let want: f32 = opendtf_rip::builtin_m1630::ink([255, 0, 0])
            .iter()
            .sum::<f32>()
            * 100.0;
        let red = RgbaImage::from_pixel(60, 60, Px([255, 0, 0, 255]));
        for large_drops in [true, false] {
            let r = render(
                &red,
                Settings {
                    width_mm: 30.0,
                    large_drops,
                    dot_max: 0.6,
                    ..Default::default()
                },
            )
            .unwrap();
            let ink = r.ink;
            assert!(
                (ink.total() - want).abs() < 8.0,
                "drops {large_drops}: {ink:?} (model {want})"
            );
            assert!(ink.channels[0] < 3.0 && ink.channels[1] < 3.0, "{ink:?}");
            assert!(
                ink.channels[2] > ink.channels[3] && ink.channels[3] > 10.0,
                "{ink:?}"
            );
            assert!(ink.max >= ink.total() - 1.0 && ink.max < 200.0, "{ink:?}");
            assert!((ink.white - 100.0).abs() < 1.0, "{ink:?}");
            assert!((ink.area_mm2 - 900.0).abs() < 30.0, "{ink:?}");
        }
        // Transparent margins don't dilute it: the area is the artwork's.
        let logo = RgbaImage::from_fn(60, 60, |x, y| {
            if x < 30 && y < 30 {
                Px([255, 0, 0, 255])
            } else {
                Px([0, 0, 0, 0])
            }
        });
        let r = render(
            &logo,
            Settings {
                width_mm: 30.0,
                ..Default::default()
            },
        )
        .unwrap();
        assert!((r.ink.total() - want).abs() < 10.0, "{:?}", r.ink);
        assert!((r.ink.area_mm2 - 225.0).abs() < 20.0, "{:?}", r.ink);
    }
}
