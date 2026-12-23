//! Artwork export for other printers, RIPs and DTF transfer vendors.
//!
//! The receiving RIP does the printer-specific work (white underbase, ICC),
//! so an export is what vendors ask for: composite RGB (sRGB) on a
//! transparent background, at a stated resolution, with every pixel fully
//! opaque or fully clear. The pixels come from the RIP's own artwork stage
//! ([`ArtworkStage`]): each design's working image (edits, halftone and
//! knockout already applied by the app) resampled onto the export grid with
//! the RIP's alpha threshold. What the M1630 would ink in full is exported
//! opaque; what it would leave bare is exported clear. Nothing after that
//! stage (separation, white, ICC, halftoning of the inks) runs. Designs with
//! halftone or knockout dots are cut at half coverage instead
//! ([`DOT_THRESHOLD`]), so resampled dot edges don't make the dots heavier
//! than the tone.
//!
//! The canvas is made a band of rows at a time and streamed into the file
//! ([`write`]), so a 22 × 40 in sheet at 300 dpi (6 600 × 12 000 px) never
//! exists whole in memory. PNG carries the resolution (pHYs) and an sRGB
//! chunk; TIFF (LZW) carries the resolution tags and an unassociated alpha
//! channel.
//!
//! Also here: the image checks behind the export's vendor check that need
//! pixels ([`white_box`], [`thin_parts`]).

use std::io::{self, Seek, Write};
use std::sync::Arc;

use image::RgbaImage;

use crate::job::ArtworkStage;
use crate::par;

/// Rows made and written at a time (also the TIFF strip height).
pub const BAND_ROWS: u32 = 128;

/// The RIP's alpha threshold (see [`crate::underbase::UnderbaseOptions`]):
/// alpha at or below it prints nothing.
pub fn print_threshold() -> u8 {
    crate::underbase::UnderbaseOptions::default().alpha_threshold
}

/// `mm` at `dpi`, rounded to whole pixels (at least 1), as the RIP sizes jobs.
pub fn px(mm: f32, dpi: u32) -> u32 {
    ((mm as f64 / 25.4) * dpi as f64).round().max(1.0) as u32
}

/// A position on the canvas, `mm` at `dpi`, rounded to whole pixels.
pub fn px_at(mm: f32, dpi: u32) -> i64 {
    ((mm as f64 / 25.4) * dpi as f64).round() as i64
}

/// The file format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "lowercase")
)]
pub enum Format {
    #[default]
    Png,
    Tiff,
}

impl Format {
    pub fn ext(self) -> &'static str {
        match self {
            Format::Png => "png",
            Format::Tiff => "tif",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Format::Png => "PNG",
            Format::Tiff => "TIFF",
        }
    }
}

/// One design on the canvas: its working image (already turned as it sits)
/// and its box in canvas pixels.
#[derive(Clone)]
pub struct Placement {
    pub image: Arc<RgbaImage>,
    pub x: i64,
    pub y: i64,
    pub w: u32,
    pub h: u32,
    /// Halftone or knockout dots, already hard-edged at the working
    /// resolution: resampled onto the export grid their edges go soft, so
    /// they are cut at half coverage ([`DOT_THRESHOLD`]) and keep the dot
    /// area the screen made, instead of growing at the print threshold.
    pub dots: bool,
}

/// The alpha cut for screened designs: half coverage.
pub const DOT_THRESHOLD: u8 = 127;

/// What one export file holds.
#[derive(Clone)]
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    /// Square pixels: the same resolution across and down.
    pub dpi: u32,
    /// Later designs cover earlier ones where both have ink.
    pub items: Vec<Placement>,
    /// Alpha at or below this is clear (the RIP's, [`print_threshold`]).
    pub threshold: u8,
}

impl Canvas {
    pub fn new(width: u32, height: u32, dpi: u32) -> Self {
        Self {
            width: width.max(1),
            height: height.max(1),
            dpi,
            items: Vec::new(),
            threshold: print_threshold(),
        }
    }

    /// Bytes of the uncompressed RGBA image.
    pub fn raw_bytes(&self) -> u64 {
        self.width as u64 * self.height as u64 * 4
    }

    fn stages(&self) -> Vec<ArtworkStage<'_>> {
        self.items
            .iter()
            .map(|p| {
                let t = if p.dots {
                    DOT_THRESHOLD.max(self.threshold)
                } else {
                    self.threshold
                };
                ArtworkStage::new(&p.image, p.w, p.h, false, t)
            })
            .collect()
    }

    /// Canvas rows `y0..y0 + out.len() / (width · 4)` into `out` (RGBA):
    /// clear where no design inks, the design's color at full alpha where
    /// one does.
    fn band(&self, stages: &[ArtworkStage<'_>], y0: u32, out: &mut [u8]) {
        out.fill(0);
        let cw = self.width as i64;
        let rows = (out.len() / (self.width as usize * 4)) as i64;
        let (b0, b1) = (y0 as i64, y0 as i64 + rows);
        let mut tmp = Vec::new();
        for (p, st) in self.items.iter().zip(stages) {
            let (r0, r1) = (b0.max(p.y), b1.min(p.y + p.h as i64));
            let (c0, c1) = (p.x.max(0), (p.x + p.w as i64).min(cw));
            if r0 >= r1 || c0 >= c1 || p.image.width() == 0 || p.image.height() == 0 {
                continue;
            }
            let row = p.w as usize * 4;
            tmp.resize((r1 - r0) as usize * row, 0);
            let first = (r0 - p.y) as usize;
            par::rows_mut(&mut tmp, row, |r, o| st.rows(first + r, o));
            for y in r0..r1 {
                let src = &tmp[(y - r0) as usize * row..][..row];
                let dst = &mut out[((y - b0) * cw * 4) as usize..][..cw as usize * 4];
                for x in c0..c1 {
                    let s = &src[((x - p.x) * 4) as usize..][..4];
                    if s[3] != 0 {
                        dst[(x * 4) as usize..][..4].copy_from_slice(&[s[0], s[1], s[2], 255]);
                    }
                }
            }
        }
    }

    /// The whole canvas in memory (previews and tests; files stream).
    pub fn render(&self) -> RgbaImage {
        let stages = self.stages();
        let mut out = vec![0u8; self.raw_bytes() as usize];
        let row = self.width as usize * 4;
        for (i, chunk) in out.chunks_mut(BAND_ROWS as usize * row).enumerate() {
            self.band(&stages, i as u32 * BAND_ROWS, chunk);
        }
        RgbaImage::from_raw(self.width, self.height, out).expect("canvas size")
    }

    /// Every band in order, `f(first_row, rgba_rows)`; `progress(0..1)`
    /// returning false cancels.
    fn bands(
        &self,
        progress: &dyn Fn(f32) -> bool,
        mut f: impl FnMut(u32, &[u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        let stages = self.stages();
        let row = self.width as usize * 4;
        let mut buf = Vec::new();
        let mut y = 0;
        while y < self.height {
            if !progress(y as f32 / self.height as f32) {
                return Err(canceled());
            }
            let n = BAND_ROWS.min(self.height - y);
            buf.resize(n as usize * row, 0);
            self.band(&stages, y, &mut buf);
            f(y, &buf)?;
            y += n;
        }
        progress(1.0);
        Ok(())
    }
}

/// The error a canceled export ends with.
pub fn canceled() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "export canceled")
}

fn other(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(e.to_string())
}

/// Pixels per meter for a dpi (PNG pHYs).
pub fn dots_per_meter(dpi: u32) -> u32 {
    (dpi as f64 / 0.0254).round() as u32
}

/// Write the canvas as `format`, a band at a time.
pub fn write<W: Write + Seek>(
    c: &Canvas,
    format: Format,
    w: W,
    progress: &dyn Fn(f32) -> bool,
) -> io::Result<()> {
    match format {
        Format::Png => write_png(c, w, progress),
        Format::Tiff => write_tiff(c, w, progress),
    }
}

/// PNG: RGBA 8-bit, pHYs at the canvas resolution, sRGB (perceptual).
pub fn write_png<W: Write>(c: &Canvas, w: W, progress: &dyn Fn(f32) -> bool) -> io::Result<()> {
    let mut enc = png::Encoder::new(w, c.width, c.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Balanced);
    let ppm = dots_per_meter(c.dpi);
    enc.set_pixel_dims(Some(png::PixelDimensions {
        xppu: ppm,
        yppu: ppm,
        unit: png::Unit::Meter,
    }));
    enc.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    enc.add_text_chunk("Software".into(), "OpenDTF".into())
        .map_err(other)?;
    let mut writer = enc.write_header().map_err(other)?;
    {
        let mut stream = writer.stream_writer().map_err(other)?;
        c.bands(progress, |_, rows| stream.write_all(rows))?;
        stream.finish().map_err(other)?;
    }
    Ok(())
}

/// TIFF: baseline RGB + unassociated alpha, 8-bit, LZW with the horizontal
/// predictor, one strip per band, resolution in pixels per inch.
///
/// Written here rather than through `tiff`'s encoder, whose strip-by-strip
/// interface (0.11) tags the strips as compressed without compressing them.
pub fn write_tiff<W: Write + Seek>(
    c: &Canvas,
    mut w: W,
    progress: &dyn Fn(f32) -> bool,
) -> io::Result<()> {
    let start = w.stream_position()?;
    // Little-endian header; the directory's offset is filled in at the end.
    w.write_all(&[b'I', b'I', 42, 0, 0, 0, 0, 0])?;
    let mut at = 8u64;
    let (mut offsets, mut counts) = (Vec::new(), Vec::new());
    let row = c.width as usize * 4;
    let mut pred = Vec::new();
    let mut packed = Vec::new();
    c.bands(progress, |_, rows| {
        // Horizontal differencing, sample by sample (TIFF predictor 2).
        pred.clear();
        pred.extend_from_slice(rows);
        for r in pred.chunks_mut(row) {
            for i in (4..r.len()).rev() {
                r[i] = r[i].wrapping_sub(r[i - 4]);
            }
        }
        packed.clear();
        let mut enc = weezl::encode::Encoder::with_tiff_size_switch(weezl::BitOrder::Msb, 8);
        enc.into_vec(&mut packed)
            .encode_all(&pred)
            .status
            .map_err(other)?;
        w.write_all(&packed)?;
        offsets.push(at);
        counts.push(packed.len() as u64);
        at += packed.len() as u64;
        if at % 2 == 1 {
            w.write_all(&[0])?;
            at += 1;
        }
        Ok(())
    })?;
    let long = |v: u64| -> io::Result<u32> {
        u32::try_from(v)
            .map_err(|_| other("the TIFF would be over 4 GB: export at a lower resolution"))
    };
    // Values too long for a directory entry, written before the directory.
    let mut extra: Vec<u8> = Vec::new();
    let mut put = |bytes: &[u8]| -> io::Result<u32> {
        let off = long(at + extra.len() as u64)?;
        extra.extend_from_slice(bytes);
        if extra.len() % 2 == 1 {
            extra.push(0);
        }
        Ok(off)
    };
    const SHORT: u16 = 3;
    const LONG: u16 = 4;
    const RATIONAL: u16 = 5;
    const ASCII: u16 = 2;
    let mut e: Vec<(u16, u16, u32, [u8; 4])> = Vec::new();
    let inline_short = |v: u16| {
        let mut b = [0u8; 4];
        b[..2].copy_from_slice(&v.to_le_bytes());
        b
    };
    let longs = |vals: &[u64]| -> io::Result<Vec<u8>> {
        let mut b = Vec::with_capacity(vals.len() * 4);
        for &v in vals {
            b.extend_from_slice(&long(v)?.to_le_bytes());
        }
        Ok(b)
    };
    let mut rational = Vec::new();
    rational.extend_from_slice(&c.dpi.to_le_bytes());
    rational.extend_from_slice(&1u32.to_le_bytes());
    let bits: Vec<u8> = [8u16; 4].iter().flat_map(|v| v.to_le_bytes()).collect();
    let soft = b"OpenDTF\0";
    let strip_offsets = longs(&offsets)?;
    let strip_counts = longs(&counts)?;
    let n = offsets.len() as u32;
    let by_ref = |put: &mut dyn FnMut(&[u8]) -> io::Result<u32>, b: &[u8]| -> io::Result<[u8; 4]> {
        if b.len() <= 4 {
            let mut v = [0u8; 4];
            v[..b.len()].copy_from_slice(b);
            Ok(v)
        } else {
            Ok(put(b)?.to_le_bytes())
        }
    };
    e.push((256, LONG, 1, c.width.to_le_bytes()));
    e.push((257, LONG, 1, c.height.to_le_bytes()));
    e.push((258, SHORT, 4, by_ref(&mut put, &bits)?));
    e.push((259, SHORT, 1, inline_short(5)));
    e.push((262, SHORT, 1, inline_short(2)));
    e.push((273, LONG, n, by_ref(&mut put, &strip_offsets)?));
    e.push((277, SHORT, 1, inline_short(4)));
    e.push((278, LONG, 1, BAND_ROWS.to_le_bytes()));
    e.push((279, LONG, n, by_ref(&mut put, &strip_counts)?));
    e.push((282, RATIONAL, 1, by_ref(&mut put, &rational)?));
    e.push((283, RATIONAL, 1, by_ref(&mut put, &rational)?));
    e.push((284, SHORT, 1, inline_short(1)));
    e.push((296, SHORT, 1, inline_short(2)));
    e.push((305, ASCII, soft.len() as u32, by_ref(&mut put, soft)?));
    e.push((317, SHORT, 1, inline_short(2)));
    e.push((338, SHORT, 1, inline_short(2)));
    w.write_all(&extra)?;
    let ifd = long(at + extra.len() as u64)?;
    let mut dir = Vec::with_capacity(2 + e.len() * 12 + 4);
    dir.extend_from_slice(&(e.len() as u16).to_le_bytes());
    for (tag, ty, count, v) in &e {
        dir.extend_from_slice(&tag.to_le_bytes());
        dir.extend_from_slice(&ty.to_le_bytes());
        dir.extend_from_slice(&count.to_le_bytes());
        dir.extend_from_slice(v);
    }
    dir.extend_from_slice(&0u32.to_le_bytes());
    w.write_all(&dir)?;
    w.seek(io::SeekFrom::Start(start + 4))?;
    w.write_all(&ifd.to_le_bytes())?;
    w.seek(io::SeekFrom::End(0))?;
    w.flush()
}

/// A rough file size: designs' pixels compress far less than clear ones.
/// `ink` is the share of the canvas with ink (0..1).
pub fn estimate_bytes(width: u32, height: u32, ink: f32, format: Format) -> u64 {
    let px = width as f64 * height as f64;
    let ink = ink.clamp(0.0, 1.0) as f64;
    let per_ink = match format {
        Format::Png => 1.6,
        Format::Tiff => 2.4,
    };
    (px * (ink * per_ink + (1.0 - ink) * 0.01)) as u64 + 4096
}

// ── vendor-check image tests ──────────────────────────────────────────

/// The mask of `img` resampled to `w × h` through the artwork stage, with
/// alpha above `threshold` as ink.
fn ink_mask_at(img: &RgbaImage, w: u32, h: u32, threshold: u8) -> Vec<bool> {
    let st = ArtworkStage::new(img, w, h, false, threshold);
    let mut rgba = vec![0u8; w as usize * h as usize * 4];
    par::rows_mut(&mut rgba, w as usize * 4, |y, o| st.rows(y, o));
    rgba.as_chunks::<4>().0.iter().map(|p| p[3] != 0).collect()
}

/// A design sits on a white box: the ring along its edges is nearly all
/// opaque and nearly white (a photo or a logo saved without its background
/// removed). Prints as a white rectangle on the shirt.
pub fn white_box(img: &RgbaImage) -> bool {
    let (sw, sh) = img.dimensions();
    if sw < 4 || sh < 4 {
        return false;
    }
    let k = (400.0 / sw.max(sh) as f32).min(1.0);
    let (w, h) = (
        ((sw as f32 * k).round() as u32).max(4),
        ((sh as f32 * k).round() as u32).max(4),
    );
    let st = ArtworkStage::new(img, w, h, false, print_threshold());
    let mut rgba = vec![0u8; w as usize * h as usize * 4];
    par::rows_mut(&mut rgba, w as usize * 4, |y, o| st.rows(y, o));
    let ring = ((w.min(h) as f32 * 0.02).round() as u32).max(1);
    let (mut n, mut white) = (0u32, 0u32);
    for y in 0..h {
        for x in 0..w {
            if x >= ring && x < w - ring && y >= ring && y < h - ring {
                continue;
            }
            n += 1;
            let p = &rgba[(y as usize * w as usize + x as usize) * 4..][..4];
            if p[3] != 0 && p[0].min(p[1]).min(p[2]) >= 235 {
                white += 1;
            }
        }
    }
    n > 0 && white as f32 >= n as f32 * 0.85
}

/// Thin lines in a design printed `w_mm × h_mm`: connected runs of ink
/// narrower than the minimum line width that are long enough to matter.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Thin {
    /// Area of all ink narrower than the minimum, mm² (short wisps too).
    pub area_mm2: f32,
    /// Area of the thin runs at least [`MIN_RUN_MM`] long, mm².
    pub long_mm2: f32,
    /// The longest thin run, mm.
    pub longest_mm: f32,
    /// Area of all ink, mm².
    pub ink_mm2: f32,
}

/// A thin run shorter than this is a wisp (fur, a spine tip, a serif),
/// not a line that may break off.
pub const MIN_RUN_MM: f32 = 3.0;

impl Thin {
    /// Enough thin ink to matter: a hairline at least [`MIN_RUN_MM`] long,
    /// or thin ink making up a large part of the design (many short ones,
    /// such as tiny text).
    pub fn found(&self) -> bool {
        self.long_mm2 >= 0.3 || (self.ink_mm2 > 0.0 && self.area_mm2 >= 0.08 * self.ink_mm2)
    }
}

/// Analysis pixels at most (memory and time on big designs).
const THIN_MAX_PX: f32 = 8.0e6;
/// Alpha that counts as ink for the line-width check: half coverage, so an
/// anti-aliased edge's faint fringe isn't taken for a hairline.
const THIN_ALPHA: u8 = 127;

/// Find thin lines in `img` printed at `w_mm × h_mm`: ink narrower than
/// `min_mm` (gone after an opening with a disc of that diameter), grouped
/// into connected runs, on a grid fine enough that `min_mm` spans several
/// pixels (capped for huge designs). A run's length is its area over its
/// width (a line `min_mm` wide at most), and never more than its extent.
pub fn thin_parts(img: &RgbaImage, w_mm: f32, h_mm: f32, min_mm: f32) -> Thin {
    if img.width() == 0 || img.height() == 0 || w_mm <= 0.0 || h_mm <= 0.0 || min_mm <= 0.0 {
        return Thin::default();
    }
    // 12 px across the minimum at best; never coarser than 4 px across it.
    let want = 12.0 / min_mm;
    let cap = (THIN_MAX_PX / (w_mm * h_mm)).sqrt();
    let ppmm = want.min(cap).max(4.0 / min_mm);
    let (w, h) = (
        ((w_mm * ppmm).round() as usize).max(1),
        ((h_mm * ppmm).round() as usize).max(1),
    );
    let ink = ink_mask_at(img, w as u32, h as u32, THIN_ALPHA);
    let r = min_mm * ppmm / 2.0;
    // Distance from each ink pixel to the nearest clear one.
    let to_clear = edt_sq(w, h, |i| !ink[i]);
    // Centers of the discs that fit; the ink they cover is wide enough.
    let fits: Vec<bool> = to_clear.iter().map(|&d| d >= r * r).collect();
    let to_fit = edt_sq(w, h, |i| fits[i]);
    let thin: Vec<bool> = (0..w * h).map(|i| ink[i] && to_fit[i] > r * r).collect();
    let all = ink.iter().filter(|&&v| v).count();
    let mm2 = 1.0 / (ppmm * ppmm);
    let mut out = Thin {
        ink_mm2: all as f32 * mm2,
        ..Thin::default()
    };
    // Connected runs (8-neighbors).
    let mut seen = vec![false; w * h];
    let mut stack = Vec::new();
    for start in 0..w * h {
        if !thin[start] || seen[start] {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        let (mut n, mut half) = (0usize, 0f32);
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0usize, 0usize);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            n += 1;
            half += to_clear[i].sqrt();
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            for dy in -1i64..=1 {
                for dx in -1i64..=1 {
                    let (nx, ny) = (x as i64 + dx, y as i64 + dy);
                    if nx < 0 || ny < 0 || nx >= w as i64 || ny >= h as i64 {
                        continue;
                    }
                    let j = ny as usize * w + nx as usize;
                    if thin[j] && !seen[j] {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
        }
        // Across a line `w` px wide the distances to the clear pixels beside
        // it are 1..=w/2 twice over: their mean is (w + 2) / 4.
        let width_px = (4.0 * half / n as f32 - 2.0).clamp(1.0, 2.0 * r);
        let extent = (((x1 - x0 + 1) as f32).powi(2) + ((y1 - y0 + 1) as f32).powi(2)).sqrt();
        let len_mm = (n as f32 / width_px).min(extent) / ppmm;
        let area = n as f32 * mm2;
        out.area_mm2 += area;
        out.longest_mm = out.longest_mm.max(len_mm);
        if len_mm >= MIN_RUN_MM {
            out.long_mm2 += area;
        }
    }
    out
}

/// Squared Euclidean distance from every pixel to the nearest pixel where
/// `seed` is true (Felzenszwalb–Huttenlocher), in pixels².
fn edt_sq(w: usize, h: usize, seed: impl Fn(usize) -> bool) -> Vec<f32> {
    const INF: f32 = 1e20;
    let mut d: Vec<f32> = (0..w * h)
        .map(|i| if seed(i) { 0.0 } else { INF })
        .collect();
    let n = w.max(h);
    let mut f = vec![0f32; n];
    let mut out = vec![0f32; n];
    let mut v = vec![0usize; n];
    let mut z = vec![0f32; n + 1];
    // Columns, then rows.
    for x in 0..w {
        for y in 0..h {
            f[y] = d[y * w + x];
        }
        edt_1d(&f[..h], &mut out[..h], &mut v, &mut z);
        for y in 0..h {
            d[y * w + x] = out[y];
        }
    }
    for y in 0..h {
        f[..w].copy_from_slice(&d[y * w..(y + 1) * w]);
        edt_1d(&f[..w], &mut out[..w], &mut v, &mut z);
        d[y * w..(y + 1) * w].copy_from_slice(&out[..w]);
    }
    d
}

/// The 1-D squared distance transform of `f` (lower envelope of parabolas).
fn edt_1d(f: &[f32], out: &mut [f32], v: &mut [usize], z: &mut [f32]) {
    let n = f.len();
    if n == 0 {
        return;
    }
    let mut k = 0usize;
    v[0] = 0;
    z[0] = f32::NEG_INFINITY;
    z[1] = f32::INFINITY;
    for q in 1..n {
        let fq = f[q] + (q * q) as f32;
        loop {
            let p = v[k];
            let s = (fq - (f[p] + (p * p) as f32)) / (2.0 * q as f32 - 2.0 * p as f32);
            if s <= z[k] && k > 0 {
                k -= 1;
                continue;
            }
            if s <= z[k] {
                // k == 0 and the new parabola wins everywhere left of it.
                v[0] = q;
                z[0] = f32::NEG_INFINITY;
                z[1] = f32::INFINITY;
                break;
            }
            k += 1;
            v[k] = q;
            z[k] = s;
            z[k + 1] = f32::INFINITY;
            break;
        }
    }
    let mut k = 0usize;
    for (q, o) in out.iter_mut().enumerate() {
        while z[k + 1] < q as f32 {
            k += 1;
        }
        let p = v[k];
        let dq = q as f32 - p as f32;
        *o = dq * dq + f[p];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;
    use std::io::Cursor;

    fn solid(w: u32, h: u32, c: [u8; 4]) -> Arc<RgbaImage> {
        Arc::new(RgbaImage::from_pixel(w, h, Rgba(c)))
    }

    fn png_of(c: &Canvas) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        write_png(c, &mut out, &|_| true).unwrap();
        out.into_inner()
    }

    #[test]
    fn png_has_the_size_resolution_srgb_and_a_clear_background() {
        // A 2 × 1 in canvas at 300 dpi with a 0.5 in red square inside.
        let mut c = Canvas::new(px(50.8, 300), px(25.4, 300), 300);
        assert_eq!((c.width, c.height), (600, 300));
        c.items.push(Placement {
            image: solid(40, 40, [200, 20, 20, 255]),
            x: 100,
            y: 50,
            w: 150,
            h: 150,
            dots: false,
        });
        let bytes = png_of(&c);
        let dec = png::Decoder::new(Cursor::new(&bytes));
        let mut r = dec.read_info().unwrap();
        let info = r.info();
        assert_eq!((info.width, info.height), (600, 300));
        let d = info.pixel_dims.expect("pHYs");
        assert_eq!(d.unit, png::Unit::Meter);
        assert_eq!((d.xppu as f64 * 0.0254).round() as u32, 300);
        assert_eq!(d.xppu, d.yppu);
        assert!(info.srgb.is_some(), "sRGB chunk");
        let mut buf = vec![0; r.output_buffer_size().unwrap()];
        r.next_frame(&mut buf).unwrap();
        let img = RgbaImage::from_raw(600, 300, buf).unwrap();
        assert_eq!(img.get_pixel(0, 0).0, [0, 0, 0, 0], "clear outside");
        assert_eq!(img.get_pixel(599, 299).0, [0, 0, 0, 0]);
        assert_eq!(img.get_pixel(175, 125).0, [200, 20, 20, 255]);
        assert_eq!(img, c.render(), "the file holds the rendered canvas");
    }

    #[test]
    fn soft_edges_become_solid_or_clear_at_the_print_threshold() {
        // A gradient of alpha 0..=255: each pixel either prints or doesn't.
        let src = RgbaImage::from_fn(256, 4, |x, _| Rgba([10, 200, 30, x as u8]));
        let mut c = Canvas::new(256, 4, 300);
        c.items.push(Placement {
            image: Arc::new(src),
            x: 0,
            y: 0,
            w: 256,
            h: 4,
            dots: false,
        });
        let out = c.render();
        for p in out.pixels() {
            assert!(p[3] == 0 || p[3] == 255, "{p:?}");
            if p[3] == 0 {
                assert_eq!(p.0, [0, 0, 0, 0], "clear pixels carry no color");
            }
        }
        let t = print_threshold() as u32;
        assert_eq!(out.get_pixel(t, 0)[3], 0);
        assert_eq!(out.get_pixel(t + 1, 0)[3], 255);
    }

    #[test]
    fn the_canvas_matches_the_rip_artwork_stage() {
        // Any design: the canvas pixel is the artwork stage's, made opaque.
        let src = RgbaImage::from_fn(97, 61, |x, y| {
            Rgba([
                (x * 3) as u8,
                (y * 4) as u8,
                (x ^ y) as u8,
                if (x / 7 + y / 5) % 3 == 0 { 0 } else { 255 },
            ])
        });
        let (w, h) = (143u32, 90u32);
        let mut c = Canvas::new(w + 20, h + 10, 300);
        c.items.push(Placement {
            image: Arc::new(src.clone()),
            x: 20,
            y: 10,
            w,
            h,
            dots: false,
        });
        let out = c.render();
        let st = ArtworkStage::new(&src, w, h, false, print_threshold());
        let mut rows = vec![0u8; (w * h * 4) as usize];
        st.rows(0, &mut rows);
        for y in 0..h {
            for x in 0..w {
                let s = &rows[((y * w + x) * 4) as usize..][..4];
                let want = if s[3] == 0 {
                    [0, 0, 0, 0]
                } else {
                    [s[0], s[1], s[2], 255]
                };
                assert_eq!(out.get_pixel(x + 20, y + 10).0, want, "at {x},{y}");
            }
        }
    }

    #[test]
    fn tiff_has_the_size_resolution_and_alpha() {
        // Taller than a band: several LZW strips.
        let mut c = Canvas::new(px(25.4, 150), px(63.5, 150), 150);
        assert_eq!((c.width, c.height), (150, 375));
        c.items.push(Placement {
            image: solid(10, 10, [5, 90, 250, 255]),
            x: 10,
            y: 10,
            w: 30,
            h: 300,
            dots: false,
        });
        let mut out = Cursor::new(Vec::new());
        write_tiff(&c, &mut out, &|_| true).unwrap();
        let bytes = out.into_inner();
        let mut dec = tiff::decoder::Decoder::new(Cursor::new(&bytes)).unwrap();
        assert_eq!(dec.dimensions().unwrap(), (150, 375));
        assert_eq!(
            dec.colortype().unwrap(),
            tiff::ColorType::RGBA(8),
            "RGB plus alpha"
        );
        use tiff::tags::Tag;
        let unit = dec.get_tag_u32(Tag::ResolutionUnit).unwrap();
        assert_eq!(unit, 2, "inches");
        let xr = dec.get_tag_u32_vec(Tag::XResolution).unwrap();
        assert_eq!(xr[0] / xr[1], 150);
        let yr = dec.get_tag_u32_vec(Tag::YResolution).unwrap();
        assert_eq!(yr[0] / yr[1], 150);
        assert_eq!(
            dec.get_tag_u32(Tag::ExtraSamples).unwrap(),
            2,
            "unassociated alpha"
        );
        let tiff::decoder::DecodingResult::U8(px) = dec.read_image().unwrap() else {
            panic!("8-bit");
        };
        let img = RgbaImage::from_raw(150, 375, px).unwrap();
        assert_eq!(
            img.get_pixel(20, 300).0,
            [5, 90, 250, 255],
            "in a later strip"
        );
        assert_eq!(img.get_pixel(0, 0).0, [0, 0, 0, 0]);
        assert_eq!(img.get_pixel(20, 20).0, [5, 90, 250, 255]);
        assert_eq!(img, c.render());
    }

    #[test]
    fn later_designs_cover_earlier_ones_and_off_canvas_parts_are_cut() {
        let mut c = Canvas::new(100, 50, 300);
        c.items.push(Placement {
            image: solid(4, 4, [255, 0, 0, 255]),
            x: -20,
            y: -10,
            w: 60,
            h: 40,
            dots: false,
        });
        c.items.push(Placement {
            image: solid(4, 4, [0, 0, 255, 255]),
            x: 30,
            y: 20,
            w: 100,
            h: 100,
            dots: false,
        });
        let out = c.render();
        assert_eq!(out.get_pixel(0, 0).0, [255, 0, 0, 255]);
        assert_eq!(out.get_pixel(35, 25).0, [0, 0, 255, 255], "on top");
        assert_eq!(out.get_pixel(99, 49).0, [0, 0, 255, 255]);
        assert_eq!(out.get_pixel(50, 5).0, [0, 0, 0, 0]);
    }

    #[test]
    fn a_canceled_export_stops_with_interrupted() {
        let c = Canvas::new(64, 1000, 300);
        let mut out = Cursor::new(Vec::new());
        let e = write_png(&c, &mut out, &|f| f < 0.3).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::Interrupted);
    }

    #[test]
    fn white_box_finds_a_white_background_only() {
        // A logo on a white box.
        let boxed = RgbaImage::from_fn(200, 120, |x, y| {
            if (60..140).contains(&x) && (30..90).contains(&y) {
                Rgba([200, 30, 30, 255])
            } else {
                Rgba([252, 252, 250, 255])
            }
        });
        assert!(white_box(&boxed));
        // The same logo on transparency.
        let clear = RgbaImage::from_fn(200, 120, |x, y| {
            if (60..140).contains(&x) && (30..90).contains(&y) {
                Rgba([200, 30, 30, 255])
            } else {
                Rgba([255, 255, 255, 0])
            }
        });
        assert!(!white_box(&clear));
        // A photo with a dark frame (opaque, but not white).
        assert!(!white_box(&RgbaImage::from_pixel(
            90,
            90,
            Rgba([40, 60, 80, 255])
        )));
    }

    #[test]
    fn thin_parts_finds_hairlines_not_bold_shapes() {
        // 20 × 20 mm design at 40 px/mm.
        let ppmm = 40.0;
        let mm = |v: f32| (v * ppmm) as u32;
        let shape = |line_mm: f32| {
            RgbaImage::from_fn(mm(20.0), mm(20.0), |x, y| {
                let bold = x >= mm(2.0) && x < mm(8.0) && y >= mm(2.0) && y < mm(18.0);
                let line = x >= mm(12.0) && x < mm(12.0 + line_mm) && y >= mm(2.0) && y < mm(18.0);
                Rgba([0, 0, 0, if bold || line { 255 } else { 0 }])
            })
        };
        // A 0.2 mm line, 16 mm long.
        let hair = thin_parts(&shape(0.2), 20.0, 20.0, 0.3);
        assert!(hair.found(), "{hair:?}");
        assert!((hair.area_mm2 - 3.2).abs() < 1.2, "{hair:?}");
        assert!((hair.longest_mm - 16.0).abs() < 2.0, "{hair:?}");
        // 0.5 mm is printable: no warning (the old 0.5 mm check flagged less
        // than that only).
        let bold = thin_parts(&shape(0.5), 20.0, 20.0, 0.3);
        assert!(!bold.found(), "{bold:?}");
        assert!((bold.ink_mm2 - (6.0 * 16.0 + 8.0)).abs() < 5.0, "{bold:?}");
    }

    /// Tiny text: every stroke is short, but nearly all the ink is thinner
    /// than the minimum.
    #[test]
    fn thin_parts_finds_tiny_text() {
        // 30 × 10 mm at 40 px/mm: rows of "E"-like letters 1.6 mm tall with
        // 0.18 mm strokes, 1.4 mm apart.
        let ppmm = 40.0f32;
        let img = RgbaImage::from_fn(1200, 400, |x, y| {
            let (xm, ym) = (x as f32 / ppmm, y as f32 / ppmm);
            let (cx, cy) = (xm % 1.4, ym % 2.4);
            let stroke = 0.18;
            let stem = cx < stroke && cy < 1.6;
            let bar = cx < 1.0
                && (cy < stroke
                    || (cy - 0.8).abs() < stroke / 2.0
                    || (1.6 - stroke..1.6).contains(&cy));
            Rgba([20, 20, 20, if stem || bar { 255 } else { 0 }])
        });
        let t = thin_parts(&img, 30.0, 10.0, 0.3);
        assert!(t.longest_mm < MIN_RUN_MM, "short strokes: {t:?}");
        assert!(t.found(), "{t:?}");
        // The same letters 3× bigger (0.54 mm strokes) are fine.
        let big = RgbaImage::from_fn(1200, 400, |x, y| {
            let (xm, ym) = (x as f32 / ppmm * 0.333, y as f32 / ppmm * 0.333);
            let (cx, cy) = (xm % 1.4, ym % 2.4);
            let stroke = 0.18;
            let stem = cx < stroke && cy < 1.6;
            let bar = cx < 1.0
                && (cy < stroke
                    || (cy - 0.8).abs() < stroke / 2.0
                    || (1.6 - stroke..1.6).contains(&cy));
            Rgba([20, 20, 20, if stem || bar { 255 } else { 0 }])
        });
        let t = thin_parts(&big, 30.0, 10.0, 0.3);
        assert!(!t.found(), "{t:?}");
    }

    /// Fur, spines and soft edges: short wisps on a big body, and an
    /// anti-aliased outline, are not lines that break off.
    #[test]
    fn thin_parts_ignores_wisps_and_soft_edges() {
        // A 20 mm disc at 40 px/mm with a soft 0.3 mm edge, and 60 hairs
        // 0.1 mm wide, 1.5 mm long, sticking out of it.
        let ppmm = 40.0f32;
        let img = RgbaImage::from_fn(1200, 1200, |x, y| {
            let (dx, dy) = (x as f32 / ppmm - 15.0, y as f32 / ppmm - 15.0);
            let r = (dx * dx + dy * dy).sqrt();
            let mut a = ((10.0 - r) / 0.3 + 0.5).clamp(0.0, 1.0);
            let ang = dy.atan2(dx).rem_euclid(std::f32::consts::TAU);
            let k = (ang / std::f32::consts::TAU * 60.0).round() / 60.0 * std::f32::consts::TAU;
            // Distance across the hair at angle k.
            let across = (dx * k.sin() - dy * k.cos()).abs();
            if (9.8..11.5).contains(&r) && across < 0.05 {
                a = 1.0;
            }
            Rgba([200, 120, 40, (a * 255.0) as u8])
        });
        let t = thin_parts(&img, 30.0, 30.0, 0.3);
        assert!(t.area_mm2 > 0.5, "the hairs are thin: {t:?}");
        assert!(t.longest_mm < MIN_RUN_MM, "{t:?}");
        assert!(!t.found(), "{t:?}");
    }

    #[test]
    fn edt_matches_brute_force() {
        let (w, h) = (23usize, 17usize);
        let seed = |i: usize| (i * 7919).is_multiple_of(13);
        let d = edt_sq(w, h, seed);
        for y in 0..h {
            for x in 0..w {
                let mut best = f32::MAX;
                for j in 0..w * h {
                    if seed(j) {
                        let (dx, dy) = (x as f32 - (j % w) as f32, y as f32 - (j / w) as f32);
                        best = best.min(dx * dx + dy * dy);
                    }
                }
                assert_eq!(d[y * w + x], best, "at {x},{y}");
            }
        }
    }

    #[test]
    fn estimate_grows_with_ink() {
        let a = estimate_bytes(6600, 12000, 0.1, Format::Png);
        let b = estimate_bytes(6600, 12000, 0.6, Format::Png);
        assert!(b > a * 3);
        assert!(estimate_bytes(6600, 12000, 0.6, Format::Tiff) > b);
    }
}
