//! Build a layer-A job (the format the vendor RIP sends to the driver app on
//! TCP :9100) from an RGBA image. See docs/protocol/PROTOCOL.md §1b.

use image::RgbaImage;
use opendtf_protocol::job::{JOB_HEADER_LEN, JobHeader};

use crate::{Plane, color, halftone, par, resample, separation, underbase};

/// Which drop sizes the CMYK channels use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CmykDrops {
    /// Binary halftone on the small drop, like the vendor RIP (captures
    /// 001/003). The tone is small-drop coverage.
    #[default]
    SmallOnly,
    /// Three-level error diffusion over none / small (≈ 5 pl) / large
    /// (≈ 7.5 pl). The tone is ink relative to the large drop, so solids get
    /// large drops and light tints small ones: smoother, denser photos.
    SmallLarge,
    /// Four-level error diffusion over none / tiny (≈ 2.5 pl, wire 1) /
    /// small / large: Colorbox's SML (capture 019), weights 1/3, 2/3, 1. Only
    /// K C M Y; white keeps its levels.
    ThreeDrops,
}

#[derive(Debug, Clone)]
pub struct JobOptions {
    pub dpi_x: u32,
    pub dpi_y: u32,
    pub passes: u32,
    /// Output width in millimetres; height follows the image aspect ratio.
    pub width_mm: f32,
    pub mirror: bool,
    pub gcr: f32,
    /// Total CMYK ink limit in percent (vendor mode file: 180).
    pub ink_limit: u32,
    /// Ink cap per CMYK channel, 0.0..=1.0, applied to the tone before
    /// halftoning. The vendor mode file uses `DotMax 0.6`. Without it, solid
    /// colors flood the film and the white printed on top smears (first real
    /// prints, 2026-12-18). With [`CmykDrops::SmallLarge`] the cap is in
    /// large-drop ink units, so the same value puts down more ink than with
    /// small drops only (1.0 small coverage = 2/3 of 1.0 large).
    pub dot_max: f32,
    pub cmyk_drops: CmykDrops,
    /// Per-channel ink volume multipliers, K C M Y (1.0 = unchanged).
    pub ink_volume: [f32; 4],
    /// How the white layer is made (see [`underbase::WhiteMode`]).
    pub white_mode: underbase::WhiteMode,
    /// The artwork's spot white channel ("W1" / "White" in a TIFF), at the
    /// artwork's resolution. Used only in [`underbase::WhiteMode::SpotChannel`].
    pub spot_white: Option<underbase::SpotPlane>,
    pub underbase: underbase::UnderbaseOptions,
    /// Halftoned white underbase: screen the white plane (after mode,
    /// choke, spread and calibration). `None` = solid white, as before.
    pub white_screen: Option<underbase::WhiteScreen>,
    /// Smooth outlines at print resolution ([`crate::edges`]). Always on in
    /// the app; off reproduces the raster of 1.12.4 and earlier (tests).
    pub smooth_edges: bool,
    /// The filter onto the device grid: the design's method
    /// ([`crate::resample::Method::kernel`]); bilinear by default, as before.
    pub resample: resample::Kernel,
    /// Pure colors: exact primaries (within [`PURE_TOLERANCE`]) print as
    /// solid ink, bypassing the color conversion ([`pure_ink`]).
    pub pure_colors: bool,
    /// ICC color management. `None` = the built-in conversion chosen by
    /// [`Self::builtin_color`]. With a profile, `gcr` and `ink_limit` are
    /// unused: the profile does black generation and the package's
    /// calibration does the ink limit.
    pub color: Option<color::ColorOptions>,
    /// The conversion used without a printer profile.
    pub builtin_color: BuiltinColor,
    /// Per-channel tone curves (K C M Y), as 256-entry tables applied to
    /// each channel's tone after the color conversion and before the ink
    /// cap, volume and screening. `None` (every printer but the Epson
    /// backend's) leaves the tones as they are.
    pub tone: Option<[[u8; 256]; 4]>,
    /// A 3D conversion ([`crate::lut::ColorLut`]) used instead of the
    /// built-in one when there's no ICC profile. `None` for every printer
    /// but the Epson backend's.
    pub lut: Option<std::sync::Arc<crate::lut::ColorLut>>,
}

/// The conversion used when no printer profile is loaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BuiltinColor {
    /// Simple RGB → CMYK with gray replacement (`gcr`) and `ink_limit`,
    /// byte-identical to earlier builds (the CLI's default).
    #[default]
    Naive,
    /// OpenDTF's fitted M1630 Pro model ([`crate::builtin_m1630`]): close to
    /// the printer's own profile package, limits included. Use with a 100 %
    /// `dot_max`.
    M1630,
    /// OpenDTF's fitted original M1630 model
    /// ([`crate::builtin_m1630_original`]): close to its Colorbox equipment
    /// profile, limits included. Use with a 100 % `dot_max`.
    M1630Original,
    /// OpenDTF's fitted M1630 Pro model for 720 × 1080 prints
    /// ([`crate::builtin_m1630_pro1080`]). Use with a 100 % `dot_max`.
    M1630Pro1080,
    /// The same for 720 × 1080 with three drop sizes
    /// ([`crate::builtin_m1630_pro_sml1080`]).
    M1630ProSml1080,
}

impl Default for JobOptions {
    fn default() -> Self {
        Self {
            dpi_x: 720,
            dpi_y: 1440,
            passes: 8,
            width_mm: 100.0,
            mirror: true,
            gcr: 0.6,
            ink_limit: 180,
            // Defaults stay vendor-like (byte-identical to earlier builds) so
            // the CLI's real print jobs don't change; the app picks its own.
            dot_max: 0.6,
            cmyk_drops: CmykDrops::SmallOnly,
            ink_volume: [1.0; 4],
            white_mode: underbase::WhiteMode::UnderColor,
            spot_white: None,
            // No choke: the vendor's white covers exactly the color pixels (capture 003).
            underbase: underbase::UnderbaseOptions {
                choke_px: 0,
                ..Default::default()
            },
            white_screen: None,
            smooth_edges: true,
            resample: resample::Kernel::Triangle,
            pure_colors: false,
            color: None,
            builtin_color: BuiltinColor::Naive,
            tone: None,
            lut: None,
        }
    }
}

/// Halftone level index (0 = none, 1 = small, 2 = large) to the on-wire 2-bit
/// value. The vendor RIP uses 0 / 2 / 3 and never 1 in its two-drop modes
/// (captures 001 and 003).
const WIRE: [u8; 4] = [0, 2, 3, 3];
/// Three drop sizes: the level index is the wire value (0 / 1 tiny / 2 small
/// / 3 large; capture 019).
const WIRE3: [u8; 4] = [0, 1, 2, 3];
/// The three-drop levels' ink, relative to the large drop.
pub const THREE_DROPS: [f32; 4] = [0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0];

/// Device rows per band in the streamed stages.
const BAND_ROWS: usize = 256;

/// Separated K C M Y rows `y0..y0 + rows` of the device image.
struct Band {
    y0: usize,
    rows: usize,
    kcmy: [Vec<u8>; 4],
}

/// The artwork stage of the RIP: the artwork resampled onto an output grid,
/// with every pixel at or below the alpha threshold dropped. What it keeps
/// is inked in full (color and white on exactly the same pixels, as the
/// vendor does, capture 003): the separation and the white layer ignore
/// alpha above the threshold. [`build_job`] runs it on the device grid; the
/// artwork export ([`crate::export`]) on the export's grid.
pub struct ArtworkStage<'a> {
    art: resample::Resampler<'a, 4>,
    threshold: u8,
    /// Outline pixels ([`crate::edges`]), on the output grid: cut at
    /// [`crate::edges::EDGE_CUT`] instead of `threshold`.
    zone: Option<resample::Resampler<'static, 1>>,
}

impl<'a> ArtworkStage<'a> {
    /// `img` resampled to `width × height`, optionally mirrored, dropping
    /// alpha at or below `threshold`.
    pub fn new(img: &'a RgbaImage, width: u32, height: u32, mirror: bool, threshold: u8) -> Self {
        let smooth = crate::edges::applies(img.width(), img.height(), width, height);
        Self::with_edges(img, width, height, mirror, threshold, smooth)
    }

    /// [`Self::new`], smoothing outlines when `smooth` ([`crate::edges`]).
    pub fn with_edges(
        img: &'a RgbaImage,
        width: u32,
        height: u32,
        mirror: bool,
        threshold: u8,
        smooth: bool,
    ) -> Self {
        Self::with_filter(
            img,
            width,
            height,
            mirror,
            threshold,
            smooth,
            resample::Kernel::Triangle,
        )
    }

    /// [`Self::with_edges`] onto the grid with `kernel` (Nearest never
    /// smooths outlines: pixel art keeps its steps).
    pub fn with_filter(
        img: &'a RgbaImage,
        width: u32,
        height: u32,
        mirror: bool,
        threshold: u8,
        smooth: bool,
        kernel: resample::Kernel,
    ) -> Self {
        let smooth = smooth && kernel != resample::Kernel::Nearest;
        let (sw, sh) = img.dimensions();
        match smooth.then(|| crate::edges::prepare_cached(img)).flatten() {
            Some(p) => Self {
                art: resample::Resampler::<4>::with_kernel(
                    p.rgba, sw, sh, width, height, mirror, kernel,
                ),
                threshold,
                zone: Some(resample::Resampler::<1>::new(
                    p.zone, sw, sh, width, height, mirror,
                )),
            },
            None => Self {
                art: resample::Resampler::<4>::with_kernel(
                    img.as_raw(),
                    sw,
                    sh,
                    width,
                    height,
                    mirror,
                    kernel,
                ),
                threshold,
                zone: None,
            },
        }
    }

    /// Output rows from `y0` (RGBA, whole rows) into `out`. Resampling
    /// leaves faint, partly transparent edge pixels: anything at or below
    /// the threshold becomes fully transparent.
    pub fn rows(&self, y0: usize, out: &mut [u8]) {
        self.art.rows(y0, out);
        let Some(zone) = &self.zone else {
            for p in out.as_chunks_mut::<4>().0 {
                if p[3] <= self.threshold {
                    p[3] = 0;
                }
            }
            return;
        };
        let mut z = vec![0u8; out.len() / 4];
        zone.rows(y0, &mut z);
        for (p, z) in out.as_chunks_mut::<4>().0.iter_mut().zip(z) {
            let cut = if z > 0 {
                crate::edges::EDGE_CUT
            } else {
                self.threshold
            };
            if p[3] <= cut {
                p[3] = 0;
            }
        }
    }
}

/// Pure colors: how far (per channel, 8-bit) a pixel may be from a primary
/// and still count as it (a test sheet saved as JPEG).
pub const PURE_TOLERANCE: u8 = 3;

/// Pure colors: the solid K C M Y tones for an exact primary, `None` for
/// any other color. Cyan, magenta, yellow → that ink at 100 %; black → K
/// 100 %; red, green, blue → their two inks at 100 % each. Held to the
/// total ink limit `limit` (1.0 = 100 %).
pub fn pure_ink(rgb: [u8; 3], limit: f32) -> Option<[u8; 4]> {
    let near = |v: u8, t: u8| v.abs_diff(t) <= PURE_TOLERANCE;
    let is = |t: [u8; 3]| (0..3).all(|i| near(rgb[i], t[i]));
    // K C M Y.
    let (k, c, m, y) = if is([0, 255, 255]) {
        (0, 1, 0, 0)
    } else if is([255, 0, 255]) {
        (0, 0, 1, 0)
    } else if is([255, 255, 0]) {
        (0, 0, 0, 1)
    } else if is([0, 0, 0]) {
        (1, 0, 0, 0)
    } else if is([255, 0, 0]) {
        (0, 0, 1, 1)
    } else if is([0, 255, 0]) {
        (0, 1, 0, 1)
    } else if is([0, 0, 255]) {
        (0, 1, 1, 0)
    } else {
        return None;
    };
    let n = (k + c + m + y) as f32;
    let each = (limit / n).min(1.0);
    let v = (each * 255.0).round() as u8;
    Some([k, c, m, y].map(|on| if on == 1 { v } else { 0 }))
}

/// Render `img` into a complete job (header + data), ready to send to :9100.
///
/// Streamed and on all cores, byte-identical to doing each stage over the
/// whole image in turn: the device image is never held whole. Bands of
/// device rows are resampled (in parallel) once for the white layer, and
/// again for color: each color band is separated (in parallel) and fed to
/// the four CMYK error diffusions, which run side by side with the white's
/// (each channel stays sequential). Peak memory is about 3.5 bytes per
/// device pixel (the white plane, the job itself and a few bands).
pub fn build_job(img: &RgbaImage, opt: &JobOptions) -> Vec<u8> {
    // Resample to the device grid. The two axes have different dpi.
    let width_px = ((opt.width_mm / 25.4) * opt.dpi_x as f32).round().max(1.0) as u32;
    let height_in = opt.width_mm / 25.4 * img.height() as f32 / img.width() as f32;
    let rows = (height_in * opt.dpi_y as f32).round().max(1.0) as u32;
    let (w, h) = (width_px as usize, rows as usize);
    let threshold = opt.underbase.alpha_threshold;
    // Smoothed by the art's own resolution, not the output's, so the
    // preview (the same job at a lower dpi) shows what prints.
    let ppi = img.width() as f32 / (opt.width_mm / 25.4).max(1e-3);
    let smooth = opt.smooth_edges && crate::edges::smooths_at(ppi);
    let art = ArtworkStage::with_filter(
        img,
        width_px,
        rows,
        opt.mirror,
        threshold,
        smooth,
        opt.resample,
    );
    let device_rows = |y0: usize, out: &mut [u8]| art.rows(y0, out);

    // White. Spot and inverse white come from a mask at the artwork's
    // resolution, resampled onto the device grid like the artwork itself.
    let inverse;
    let mask_src = match opt.white_mode {
        underbase::WhiteMode::SpotChannel => opt.spot_white.as_ref().map(|s| &*s.0),
        underbase::WhiteMode::Inverse => {
            inverse = underbase::inverse_mask(img, threshold);
            Some(&inverse)
        }
        _ => None,
    };
    let mask = mask_src.map(|m| {
        resample::Resampler::<1>::new(
            m.as_raw(),
            m.width(),
            m.height(),
            width_px,
            rows,
            opt.mirror,
        )
    });
    let mut white = Plane::new(w, h);
    // Per pixel up to the choke and spread, so made in bands.
    par::rows_mut(&mut white.data, w, |y0, out| {
        let mut buf = Vec::new();
        for (b, out) in out.chunks_mut(BAND_ROWS * w).enumerate() {
            let (y, n) = (y0 + b * BAND_ROWS, out.len() / w);
            buf.resize(n * w * 4, 0);
            device_rows(y, &mut buf);
            let band = RgbaImage::from_raw(width_px, n as u32, buf).expect("band size");
            let m = mask.as_ref().map(|m| {
                let mut data = vec![0; n * w];
                m.rows(y, &mut data);
                Plane {
                    width: w,
                    height: n,
                    data,
                }
            });
            let p = underbase::white_pixels(&band, opt.white_mode, m.as_ref(), &opt.underbase);
            out.copy_from_slice(&p.data);
            buf = band.into_raw();
        }
    });
    drop(mask);
    let mut white = underbase::white_finish(white, &opt.underbase);
    if let Some(cm) = &opt.color {
        cm.calibrate_white(&mut white);
    }
    if let Some(ws) = &opt.white_screen {
        underbase::screen_white(&mut white, ws, opt.dpi_x, opt.dpi_y);
    }

    let row_bytes = JobHeader::row_bytes_for(width_px, 2);
    let header = JobHeader {
        dpi_x: opt.dpi_x,
        dpi_y: opt.dpi_y,
        row_bytes,
        rows,
        width_px,
        // Computed in f64 like the vendor: matches captures 001/002 exactly, 003 within 1 ulp.
        width_m: (width_px as f64 / opt.dpi_x as f64 * 0.0254) as f32,
        channels: 5,
        bits: 2,
        passes: opt.passes,
        // VSD 1 = three drop sizes (OpenDTF's own header; never on the wire).
        vsd: if opt.cmyk_drops == CmykDrops::ThreeDrops {
            1
        } else {
            2
        },
    };
    let mut out = vec![0u8; JOB_HEADER_LEN + header.data_len() as usize];
    out[..JOB_HEADER_LEN].copy_from_slice(&header.encode());

    // Color: the profile's separation, or the built-in one without a
    // profile. Profiles are validated when loaded, so this only fails on a
    // broken transform; fall back rather than print nothing.
    let managed = opt.color.as_ref().and_then(|cm| {
        cm.row_separator(w)
            .map_err(|e| eprintln!("color management failed ({e}); using the built-in conversion"))
            .ok()
    });
    let convert = |src: &[u8], kcmy: [&mut [u8]; 4]| match (&managed, opt.builtin_color) {
        (None, _) if opt.lut.is_some() => {
            if let Some(l) = &opt.lut {
                l.separate_rows(src, kcmy)
            }
        }
        (Some(f), _) => f(src, kcmy),
        (None, BuiltinColor::Naive) => separation::naive_rows(src, opt.gcr, opt.ink_limit, kcmy),
        (None, BuiltinColor::M1630) => crate::builtin_m1630::separate_rows(src, kcmy),
        (None, BuiltinColor::M1630Original) => {
            crate::builtin_m1630_original::separate_rows(src, kcmy)
        }
        (None, BuiltinColor::M1630Pro1080) => {
            crate::builtin_m1630_pro1080::separate_rows(src, kcmy)
        }
        (None, BuiltinColor::M1630ProSml1080) => {
            crate::builtin_m1630_pro_sml1080::separate_rows(src, kcmy)
        }
    };
    // The total ink limit solids are held to: the built-in model's, else
    // the job's.
    let limit = match (&managed, opt.builtin_color) {
        (None, BuiltinColor::M1630) => crate::builtin_m1630::TOTAL_LIMIT,
        (None, BuiltinColor::M1630Original) => crate::builtin_m1630_original::TOTAL_LIMIT,
        (None, BuiltinColor::M1630Pro1080) => crate::builtin_m1630_pro1080::TOTAL_LIMIT,
        (None, BuiltinColor::M1630ProSml1080) => crate::builtin_m1630_pro_sml1080::TOTAL_LIMIT,
        _ => opt.ink_limit as f32 / 100.0,
    };
    let separate = |src: &[u8], kcmy: [&mut [u8]; 4]| {
        let [k, c, m, y] = kcmy;
        convert(src, [&mut *k, &mut *c, &mut *m, &mut *y]);
        if opt.pure_colors {
            for (i, p) in src.as_chunks::<4>().0.iter().enumerate() {
                if p[3] == 0 {
                    continue;
                }
                if let Some(v) = pure_ink([p[0], p[1], p[2]], limit) {
                    (k[i], c[i], m[i], y[i]) = (v[0], v[1], v[2], v[3]);
                }
            }
        }
    };

    // The ink cap and volume scale each CMYK tone before halftoning
    // (exactly, as a table over the 256 tones).
    let cap = opt.dot_max.clamp(0.0, 1.0);
    let scale = |vol: f32| -> [u8; 256] {
        let f = cap * vol.max(0.0);
        std::array::from_fn(|v| (v as f32 * f).round().clamp(0.0, 255.0) as u8)
    };
    let [vk, vc, vm, vy] = opt.ink_volume;
    let mut maps = [scale(vk), scale(vc), scale(vm), scale(vy)];
    if let Some(tone) = &opt.tone {
        for (m, t) in maps.iter_mut().zip(tone) {
            let capped = *m;
            *m = std::array::from_fn(|v| capped[t[v] as usize]);
        }
    }
    // Wire channel order: K C M Y W. Level indices map through WIRE.
    // SmallOnly matches the vendor's drop usage (captures 001/003): binary
    // halftone whose "on" level is the small drop (index 1). SmallLarge
    // diffuses over none / small / large by ink weight. White stays 3-level.
    let (cmyk_w, cmyk_wire): (&[f32], &[u8; 4]) = match opt.cmyk_drops {
        CmykDrops::SmallOnly => (&[0.0, 1.0], &WIRE),
        CmykDrops::SmallLarge => (&halftone::SMALL_LARGE, &WIRE),
        CmykDrops::ThreeDrops => (&THREE_DROPS, &WIRE3),
    };

    // Each job row is K C M Y W rows of `row_bytes`: hand every channel its
    // own rows.
    let mut dst: [Vec<&mut [u8]>; 5] = Default::default();
    for (i, r) in out[JOB_HEADER_LEN..]
        .chunks_mut(row_bytes.max(1) as usize)
        .enumerate()
    {
        dst[i % 5].push(r);
    }
    let [dk, dc, dm, dy, mut dw] = dst;
    std::thread::scope(|s| {
        // White: the whole plane is ready.
        s.spawn(move || {
            halftone::diffuse_rows(&white, &[0.0, 0.5, 1.0], &halftone::IDENTITY, |y, l| {
                pack_row(l, dw[y], &WIRE)
            });
        });
        // K C M Y: fed band by band.
        let mut feeds = Vec::new();
        for (ch, (map, mut rows_out)) in maps.into_iter().zip([dk, dc, dm, dy]).enumerate() {
            let (tx, rx) = std::sync::mpsc::sync_channel::<std::sync::Arc<Band>>(2);
            feeds.push(tx);
            s.spawn(move || {
                let mut band: Option<std::sync::Arc<Band>> = None;
                let load = |y: usize, tones: &mut [f32]| {
                    while band.as_ref().is_none_or(|b| y >= b.y0 + b.rows) {
                        band = Some(rx.recv().expect("the color separation stopped"));
                    }
                    let b = band.as_ref().unwrap();
                    let src = &b.kcmy[ch][(y - b.y0) * w..][..w];
                    for (t, &v) in tones.iter_mut().zip(src) {
                        *t = map[v as usize] as f32;
                    }
                };
                halftone::diffuse_with(w, h, cmyk_w, load, |y, l| {
                    pack_row(l, rows_out[y], cmyk_wire)
                });
            });
        }
        // Separate band by band (each in parallel) into the feeds; a full
        // feed holds this back, so only a few bands exist at a time.
        let mut dev = Vec::new();
        for y0 in (0..h).step_by(BAND_ROWS) {
            let n = BAND_ROWS.min(h - y0);
            dev.resize(n * w * 4, 0);
            par::rows_mut(&mut dev, w * 4, |y, out| device_rows(y0 + y, out));
            let mut kcmy: [Vec<u8>; 4] = std::array::from_fn(|_| vec![0; n * w]);
            let [k, c, m, yy] = &mut kcmy;
            par::cmyk_bands(&dev, w, [k, c, m, yy], separate);
            let band = std::sync::Arc::new(Band { y0, rows: n, kcmy });
            if feeds.iter().any(|f| f.send(band.clone()).is_err()) {
                // A channel stopped (it panicked): the scope reports it.
                break;
            }
        }
    });
    out
}

/// Pack level indices into a 2-bit wire row (4 pixels per byte, MSB first).
fn pack_row(levels: &[u8], row: &mut [u8], wire: &[u8; 4]) {
    let (quads, rest) = levels.as_chunks::<4>();
    for (b, q) in row.iter_mut().zip(quads) {
        *b = wire[q[0] as usize] << 6
            | wire[q[1] as usize] << 4
            | wire[q[2] as usize] << 2
            | wire[q[3] as usize];
    }
    if !rest.is_empty() {
        let mut b = 0u8;
        for (k, &v) in rest.iter().enumerate() {
            b |= wire[v as usize] << (6 - 2 * k);
        }
        row[quads.len()] = b;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, imageops};
    use opendtf_protocol::job::{Job, pixel};

    #[test]
    fn builds_a_parseable_job_with_vendor_geometry() {
        // 10 × 10 mm opaque black on a transparent 20 mm canvas.
        let img = RgbaImage::from_fn(236, 236, |x, y| {
            let inside = (59..177).contains(&x) && (59..177).contains(&y);
            Rgba([0, 0, 0, if inside { 255 } else { 0 }])
        });
        let bytes = build_job(
            &img,
            &JobOptions {
                width_mm: 20.0,
                ..Default::default()
            },
        );
        let job = Job::parse(&bytes).expect("parses with our own decoder");
        let h = job.header;
        assert_eq!((h.width_px, h.rows), (567, 1134));
        assert_eq!(h.row_bytes, JobHeader::row_bytes_for(567, 2));

        // Centre pixel: K and W inked with on-wire values only from {0, 2, 3}.
        let (cx, cy) = (283, 567);
        let w = pixel(job.row(4, cy), cx, 2);
        assert_eq!(w, 3, "solid white underbase uses large drops");
        // Inside the square, K is present and uses small drops only, like the vendor.
        let ks: Vec<u8> = (cy - 100..cy + 100)
            .flat_map(|y| (cx - 100..cx + 100).map(move |x| (x, y)))
            .map(|(x, y)| pixel(job.row(0, y), x, 2))
            .collect();
        assert!(ks.contains(&2), "K is inked");
        assert!(
            ks.iter().all(|&v| v == 0 || v == 2),
            "K uses only none/small"
        );
        // Corner is transparent: no ink in any channel.
        assert!((0..5).all(|c| pixel(job.row(c, 0), 0, 2) == 0));
        // Value 1 never appears.
        assert!(
            bytes[JOB_HEADER_LEN..]
                .iter()
                .all(|b| (0..4).all(|s| (b >> (2 * s)) & 3 != 1))
        );
    }

    /// Three drop sizes: K C M Y use the tiny drop (wire 1) for light tones
    /// and every level up to large; white never uses it; the header says
    /// VSD 1. Two drops stay as they were (no value 1, VSD 2).
    #[test]
    fn three_drops_add_the_tiny_drop_to_color_only() {
        // A ramp from light to full cyan, opaque.
        let img = RgbaImage::from_fn(400, 60, |x, _| {
            let v = 255 - (x * 255 / 399) as u8;
            Rgba([v, 255, 255, 255])
        });
        let opt = |three: bool| JobOptions {
            width_mm: 14.0,
            dot_max: 1.0,
            cmyk_drops: if three {
                CmykDrops::ThreeDrops
            } else {
                CmykDrops::SmallLarge
            },
            ..Default::default()
        };
        let three = build_job(&img, &opt(true));
        let job = Job::parse(&three).unwrap();
        assert_eq!(job.header.vsd, 1);
        let vals = |c: u32| -> std::collections::BTreeSet<u8> {
            (0..job.header.rows)
                .flat_map(|y| (0..job.header.width_px).map(move |x| (x, y)))
                .map(|(x, y)| pixel(job.row(c, y), x, 2))
                .collect()
        };
        assert_eq!(vals(1), [0, 1, 2, 3].into(), "cyan uses every drop");
        assert!(!vals(4).contains(&1), "white never uses the tiny drop");
        let two = build_job(&img, &opt(false));
        assert_eq!(Job::parse(&two).unwrap().header.vsd, 2);
        assert!(
            two[JOB_HEADER_LEN..]
                .iter()
                .all(|b| (0..4).all(|s| (b >> (2 * s)) & 3 != 1)),
            "two drops never use value 1"
        );
    }

    /// On-wire values of channel `c` over the job's centre 200×200 pixels.
    fn centre_values(bytes: &[u8], c: u32) -> Vec<u8> {
        let job = Job::parse(bytes).unwrap();
        let (cx, cy) = (job.header.width_px / 2, job.header.rows / 2);
        (cy - 100..cy + 100)
            .flat_map(|y| (cx - 100..cx + 100).map(move |x| (x, y)))
            .map(|(x, y)| pixel(job.row(c, y), x, 2))
            .collect()
    }

    fn flat_gray_job(gray: u8, opt: &JobOptions) -> Vec<u8> {
        let img = RgbaImage::from_pixel(100, 100, Rgba([gray, gray, gray, 255]));
        build_job(
            &img,
            &JobOptions {
                width_mm: 20.0,
                gcr: 1.0,
                ..opt.clone()
            },
        )
    }

    #[test]
    fn small_and_large_drops_for_cmyk() {
        let opt = JobOptions {
            cmyk_drops: CmykDrops::SmallLarge,
            dot_max: 1.0,
            ..Default::default()
        };
        // Solid black, uncapped: K is all large drops.
        let solid = flat_gray_job(0, &opt);
        assert!(centre_values(&solid, 0).iter().all(|&v| v == 3));
        // Only none / small / large on the wire, never 1.
        assert!(
            solid[JOB_HEADER_LEN..]
                .iter()
                .all(|b| (0..4).all(|s| (b >> (2 * s)) & 3 != 1))
        );

        // With the app's 0.8 cap, a solid still uses mostly large drops.
        let capped = flat_gray_job(
            0,
            &JobOptions {
                dot_max: 0.8,
                ..opt.clone()
            },
        );
        let k = centre_values(&capped, 0);
        let large = k.iter().filter(|&&v| v == 3).count() as f32 / k.len() as f32;
        let small = k.iter().filter(|&&v| v == 2).count() as f32 / k.len() as f32;
        assert!(
            large > 0.3 && large + small > 0.99,
            "large {large} small {small}"
        );

        // A light gray tint (≈ 15 % K): small drops only.
        let tint = flat_gray_job(217, &opt);
        let k = centre_values(&tint, 0);
        let small = k.iter().filter(|&&v| v == 2).count();
        let large = k.iter().filter(|&&v| v == 3).count();
        assert!(small > 1000, "tint is inked with small drops: {small}");
        assert!(
            large * 20 < small,
            "tint mostly small: {small} small, {large} large"
        );

        // Small-only mode keeps the vendor's binary behaviour.
        let legacy = flat_gray_job(
            0,
            &JobOptions {
                cmyk_drops: CmykDrops::SmallOnly,
                ..opt.clone()
            },
        );
        assert!(centre_values(&legacy, 0).iter().all(|&v| v == 2));
    }

    #[test]
    fn dark_shirt_mode_reaches_the_job() {
        let mut opt = JobOptions::default();
        let full = flat_gray_job(10, &opt);
        assert!(centre_values(&full, 4).iter().all(|&v| v == 3));
        opt.underbase.dark_reduce = 1.0;
        opt.underbase.black_knockout = 20;
        let dark = flat_gray_job(10, &opt);
        assert!(
            centre_values(&dark, 4).iter().all(|&v| v == 0),
            "near-black gets no white"
        );
        let lighter = flat_gray_job(100, &opt);
        let w = centre_values(&lighter, 4);
        let inked = w.iter().filter(|&&v| v != 0).count();
        let large = w.iter().filter(|&&v| v == 3).count();
        assert!(inked > 0 && large < w.len(), "dark gray gets partial white");
    }

    #[test]
    fn halftoned_white_changes_only_the_white_and_keeps_the_coverage() {
        // A solid red block on transparent, 40 mm wide.
        let img = RgbaImage::from_fn(200, 200, |x, y| {
            if (20..180).contains(&x) && (20..180).contains(&y) {
                Rgba([200, 30, 40, 255])
            } else {
                Rgba([0, 0, 0, 0])
            }
        });
        let base = JobOptions {
            width_mm: 40.0,
            ..Default::default()
        };
        let solid_bytes = build_job(&img, &base);
        let solid = Job::parse(&solid_bytes).unwrap();
        let ws = underbase::WhiteScreen {
            solid_edge_px: 0,
            ..Default::default()
        };
        let screened = build_job(
            &img,
            &JobOptions {
                white_screen: Some(ws),
                ..base.clone()
            },
        );
        let screened = Job::parse(&screened).unwrap();
        let bbox = |j: &Job| {
            let (mut x0, mut x1, mut y0, mut y1) = (u32::MAX, 0, u32::MAX, 0);
            for y in 0..j.header.rows {
                for x in 0..j.header.width_px {
                    if pixel(j.row(4, y), x, 2) != 0 {
                        (x0, x1, y0, y1) = (x0.min(x), x1.max(x), y0.min(y), y1.max(y));
                    }
                }
            }
            (x0, x1, y0, y1)
        };
        // The solid white's extent, plus the resampled edge pixel either way.
        let (x0, x1, y0, y1) = bbox(&solid);
        let inside = |x: u32, y: u32| x + 1 >= x0 && x <= x1 + 1 && y + 2 >= y0 && y <= y1 + 2;
        let (mut before, mut after, mut outside) = (0usize, 0usize, 0usize);
        for y in 0..solid.header.rows {
            for c in 0..4 {
                assert_eq!(
                    solid.row(c, y),
                    screened.row(c, y),
                    "CMYK row {y} unchanged"
                );
            }
            let (a, b) = (solid.row(4, y), screened.row(4, y));
            for x in 0..solid.header.width_px {
                let (wa, wb) = (pixel(a, x, 2), pixel(b, x, 2));
                before += (wa != 0) as usize;
                after += (wb != 0) as usize;
                outside += (wb != 0 && !inside(x, y)) as usize;
                if wb != 0 {
                    assert_eq!(wb, 3, "white dots are large drops");
                }
            }
        }
        assert_eq!(outside, 0, "no white outside the artwork");
        let share = after as f64 / before as f64;
        assert!(
            (share - ws.coverage as f64).abs() < 0.04,
            "coverage {share}"
        );
    }

    /// Job hashes of [`builtin_conversion_is_locked`], computed on the commit
    /// before color management (d83063e).
    const LOCKED: [u64; 3] = [
        0x47fd_e5f8_8f8a_8ee2,
        0xa90b_3cfe_55cf_fc70,
        0xa2ed_a3ec_ab54_683d,
    ];

    /// FNV-1a, for locking job bytes.
    fn fnv(bytes: &[u8]) -> u64 {
        bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| {
            (h ^ b as u64).wrapping_mul(0x0100_0000_01b3)
        })
    }

    /// A colorful test card: hue sweep × lightness, a gray ramp, a
    /// transparent corner and a soft alpha edge.
    fn test_card() -> RgbaImage {
        RgbaImage::from_fn(96, 64, |x, y| {
            let (u, v) = (x as f32 / 95.0, y as f32 / 63.0);
            let h = u * 6.0;
            let f = |n: f32| {
                let k = (n + h) % 6.0;
                (1.0 - (k.min(4.0 - k).clamp(0.0, 1.0))) * 255.0
            };
            let (r, g, b) = if y < 16 {
                let g = (u * 255.0) as u8;
                (g, g, g)
            } else {
                let l = 1.0 - v;
                ((f(5.0) * l) as u8, (f(3.0) * l) as u8, (f(1.0) * l) as u8)
            };
            let a = if x < 8 && y < 8 {
                0
            } else if x > 88 {
                ((95 - x) * 36) as u8
            } else {
                255
            };
            Rgba([r, g, b, a])
        })
    }

    /// Color management off (`color: None`) must stay byte-identical to the
    /// built-in conversion of earlier builds: locked with the hashes of the
    /// jobs before color management existed.
    #[test]
    fn builtin_conversion_is_locked() {
        let img = test_card();
        let run = |smooth_edges: bool| {
            let vendor = build_job(
                &img,
                &JobOptions {
                    width_mm: 30.0,
                    smooth_edges,
                    ..Default::default()
                },
            );
            let mut app = JobOptions {
                width_mm: 30.0,
                mirror: false,
                dot_max: 0.8,
                cmyk_drops: CmykDrops::SmallLarge,
                ink_volume: [1.1, 0.9, 1.0, 1.2],
                smooth_edges,
                ..Default::default()
            };
            app.underbase.dark_reduce = 0.5;
            app.underbase.black_knockout = 25;
            let app = build_job(&img, &app);
            let fill = build_job(
                &img,
                &JobOptions {
                    width_mm: 30.0,
                    white_mode: underbase::WhiteMode::FillAll,
                    smooth_edges,
                    ..Default::default()
                },
            );
            [fnv(&vendor), fnv(&app), fnv(&fill)]
        };
        assert_eq!(run(false), LOCKED, "the built-in conversion changed");
        let got = run(true);
        assert_eq!(got, LOCKED_SMOOTH, "smooth outlines changed: {got:#018x?}");
    }

    /// [`builtin_conversion_is_locked`] with smooth outlines (1.12.5): the
    /// card's cleared corner is an outline, so its edge is new; with
    /// `smooth_edges` off every byte is still [`LOCKED`].
    const LOCKED_SMOOTH: [u64; 3] = [
        0x24d8_5645_0cab_d12e,
        0xdaed_b508_8725_8a31,
        0xb10e_fea0_ccae_2545,
    ];

    /// Hashes of [`app_pipeline_is_locked`], locked before the RIP was
    /// parallelized (print output must stay byte-identical).
    const PIPELINE_LOCKED: [u64; 5] = [
        0xd99c_062a_ba9a_0923,
        0xfc75_04ff_72fa_3da5,
        0xc3de_57f2_c7b6_48f7,
        0xa78e_2934_9e91_3f5a,
        0xeb7c_4287_19f8_1d55,
    ];

    /// [`app_pipeline_is_locked`] with smooth outlines (1.12.5): the card's
    /// cleared corner is an outline; with `smooth_edges` off every byte is
    /// still [`PIPELINE_LOCKED`].
    const PIPELINE_SMOOTH: [u64; 5] = [
        0xd062_fa50_a947_80b7,
        0xba3e_4e7d_4ea7_4453,
        0x316f_c867_95d3_ee21,
        0x083e_8eb4_e5ea_e39c,
        0xd48e_0fbc_20cf_0717,
    ];

    /// The app's pipeline (fitted M1630 conversion, small + large drops,
    /// halftoned white, knockout, ICC) on a card large enough to span many
    /// row bands: every job byte is locked.
    #[test]
    fn app_pipeline_is_locked() {
        let img = imageops::resize(&test_card(), 400, 270, imageops::FilterType::Nearest);
        let base = JobOptions {
            width_mm: 60.0,
            dot_max: 0.8,
            cmyk_drops: CmykDrops::SmallLarge,
            builtin_color: BuiltinColor::M1630,
            ..Default::default()
        };
        let mut dark = base.clone();
        dark.underbase.dark_reduce = 0.6;
        dark.underbase.black_knockout = 40;
        dark.underbase.spread_px = 2;
        dark.white_screen = Some(underbase::WhiteScreen::default());
        let small = JobOptions {
            cmyk_drops: CmykDrops::SmallOnly,
            white_mode: underbase::WhiteMode::GradientNegative,
            mirror: false,
            ..base.clone()
        };
        let icc = JobOptions {
            color: Some(color::ColorOptions::new(std::sync::Arc::new(
                color::synthetic::generic_printer(),
            ))),
            white_mode: underbase::WhiteMode::Inverse,
            ..base.clone()
        };
        let run = |smooth_edges: bool| {
            [&base, &dark, &small, &icc, &JobOptions::default()].map(|o| {
                fnv(&build_job(
                    &img,
                    &JobOptions {
                        smooth_edges,
                        ..o.clone()
                    },
                ))
            })
        };
        let got = run(false);
        assert_eq!(got, PIPELINE_LOCKED, "print output changed: {got:#018x?}");
        let got = run(true);
        assert_eq!(
            got, PIPELINE_SMOOTH,
            "smooth outlines changed: {got:#018x?}"
        );
    }

    /// With a profile loaded, the job uses it: a generic CMYK profile (made in
    /// code) separates pure red into M + Y, the white underbase is unchanged.
    #[test]
    fn color_managed_job_uses_the_profile() {
        let printer = std::sync::Arc::new(color::synthetic::generic_printer());
        let img = RgbaImage::from_pixel(100, 100, Rgba([255, 0, 0, 255]));
        let base = JobOptions {
            width_mm: 20.0,
            dot_max: 1.0,
            ..Default::default()
        };
        let cm = JobOptions {
            color: Some(color::ColorOptions::new(printer)),
            ..base.clone()
        };
        let plain = build_job(&img, &base);
        let managed = build_job(&img, &cm);
        assert_ne!(plain, managed);
        let inked = |b: &[u8], c| centre_values(b, c).iter().filter(|&&v| v != 0).count();
        assert!(
            inked(&managed, 2) > 30000 && inked(&managed, 3) > 30000,
            "M + Y"
        );
        assert!(
            inked(&managed, 0) < 2000 && inked(&managed, 1) < 2000,
            "little K / C"
        );
        assert_eq!(
            centre_values(&plain, 4),
            centre_values(&managed, 4),
            "white unchanged"
        );
    }

    #[test]
    fn pure_colors_are_solid_single_inks_within_three_levels() {
        assert_eq!(pure_ink([0, 255, 255], 2.0), Some([0, 255, 0, 0]));
        assert_eq!(
            pure_ink([2, 252, 253], 2.0),
            Some([0, 255, 0, 0]),
            "a JPEG's cyan"
        );
        assert_eq!(
            pure_ink([4, 255, 255], 2.0),
            None,
            "4 off: through the profile"
        );
        assert_eq!(pure_ink([255, 0, 255], 2.0), Some([0, 0, 255, 0]));
        assert_eq!(pure_ink([255, 255, 0], 2.0), Some([0, 0, 0, 255]));
        assert_eq!(pure_ink([0, 0, 0], 2.0), Some([255, 0, 0, 0]), "K only");
        assert_eq!(pure_ink([255, 0, 0], 2.0), Some([0, 0, 255, 255]));
        assert_eq!(pure_ink([0, 255, 0], 2.0), Some([0, 255, 0, 255]));
        assert_eq!(pure_ink([0, 0, 255], 2.0), Some([0, 255, 255, 0]));
        // Two-ink solids are held to the total ink limit (1.8: 90 % each).
        assert_eq!(pure_ink([255, 0, 0], 1.8), Some([0, 0, 230, 230]));
        assert_eq!(pure_ink([255, 255, 255], 2.0), None, "white: no ink");
        assert_eq!(pure_ink([128, 128, 128], 2.0), None);
    }

    /// With Pure colors on, a black square prints K only and a cyan one C
    /// only; the white underbase is the same either way.
    #[test]
    fn pure_colors_print_solid_ink_and_leave_the_white_alone() {
        let inked = |b: &[u8], c| centre_values(b, c).iter().filter(|&&v| v != 0).count();
        for (rgb, ch) in [([0u8, 0, 0], 0u32), ([0, 255, 255], 1)] {
            let img = RgbaImage::from_pixel(100, 100, Rgba([rgb[0], rgb[1], rgb[2], 255]));
            let base = JobOptions {
                width_mm: 20.0,
                builtin_color: BuiltinColor::M1630,
                ..Default::default()
            };
            let pure = JobOptions {
                pure_colors: true,
                ..base.clone()
            };
            let (a, b) = (build_job(&img, &base), build_job(&img, &pure));
            for other in 0..4u32 {
                if other != ch {
                    assert_eq!(inked(&b, other), 0, "{rgb:?}: channel {other} empty");
                }
            }
            assert!(inked(&b, ch) > inked(&a, ch), "{rgb:?}: solid");
            assert_eq!(
                centre_values(&a, 4),
                centre_values(&b, 4),
                "white unchanged"
            );
        }
    }

    /// Inked fraction of channel `c` in the left and right halves of the job.
    fn halves(bytes: &[u8], c: u32) -> (f32, f32) {
        let job = Job::parse(bytes).unwrap();
        let (w, rows) = (job.header.width_px, job.header.rows);
        let mut n = [0u32; 2];
        for y in 0..rows {
            for x in 0..w {
                if pixel(job.row(c, y), x, 2) != 0 {
                    n[(x >= w / 2) as usize] += 1;
                }
            }
        }
        let half = (w / 2 * rows) as f32;
        (n[0] as f32 / half, n[1] as f32 / half)
    }

    #[test]
    fn spot_channel_mode_prints_the_tiff_white_plane() {
        // A TIFF: opaque red everywhere, spot W1 full on the left half only.
        let (w, h) = (40u32, 20u32);
        let mut px = Vec::new();
        for _y in 0..h {
            for x in 0..w {
                px.extend([255, 0, 0, 255, if x < w / 2 { 255 } else { 0 }]);
            }
        }
        let tif = crate::spot::write_tiff(w, h, 5, &[2, 0], &px, Some(b"R\0G\0B\0A\0W1\0"), None);
        let art = crate::spot::read_tiff(&tif).unwrap().unwrap();
        let spot = underbase::SpotPlane(std::sync::Arc::new(art.white.plane));
        let opt = JobOptions {
            width_mm: 20.0,
            mirror: false,
            white_mode: underbase::WhiteMode::SpotChannel,
            spot_white: Some(spot.clone()),
            ..Default::default()
        };
        let (l, r) = halves(&build_job(&art.rgba, &opt), 4);
        assert!(l > 0.97 && r < 0.03, "white on the left only: {l} {r}");
        // Mirrored, the white follows the art to the right.
        let (l, r) = halves(
            &build_job(
                &art.rgba,
                &JobOptions {
                    mirror: true,
                    ..opt.clone()
                },
            ),
            4,
        );
        assert!(r > 0.97 && l < 0.03, "mirrored: {l} {r}");
        // Spot mode without a spot plane: no white. Other modes ignore it.
        let none = build_job(
            &art.rgba,
            &JobOptions {
                spot_white: None,
                ..opt.clone()
            },
        );
        assert_eq!(halves(&none, 4), (0.0, 0.0));
        let under = |spot_white| {
            build_job(
                &art.rgba,
                &JobOptions {
                    white_mode: underbase::WhiteMode::UnderColor,
                    spot_white,
                    ..opt.clone()
                },
            )
        };
        assert_eq!(under(Some(spot)), under(None));
    }

    #[test]
    fn inverse_and_gradient_modes_reach_the_job() {
        // Left half pure white, right half black; all opaque.
        let img = RgbaImage::from_fn(40, 20, |x, _| {
            let v = if x < 20 { 255 } else { 0 };
            Rgba([v, v, v, 255])
        });
        let job = |mode| {
            build_job(
                &img,
                &JobOptions {
                    width_mm: 20.0,
                    mirror: false,
                    white_mode: mode,
                    ..Default::default()
                },
            )
        };
        let (l, r) = halves(&job(underbase::WhiteMode::Inverse), 4);
        assert!(l > 0.97 && r < 0.03, "inverse: {l} {r}");
        let (l, r) = halves(&job(underbase::WhiteMode::GradientPositive), 4);
        assert!(l < 0.03 && r > 0.97, "positive: {l} {r}");
        let (l, r) = halves(&job(underbase::WhiteMode::GradientNegative), 4);
        assert!(l > 0.97 && r < 0.03, "negative: {l} {r}");
    }
}
