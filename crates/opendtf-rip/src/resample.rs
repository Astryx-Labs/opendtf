//! Triangle (bilinear) resampling onto the device grid, in parallel row
//! bands, byte-identical to `image::imageops::resize(.., FilterType::Triangle)`.
//!
//! `imageops::resize` first samples vertically into a full-size 32-bit float
//! RGBA image (source width × output height × 16 bytes: ≈ 0.9 GB for a
//! 13 × 10 in photo at 720 × 1440 dpi), then horizontally. Each output row
//! only depends on its own taps, so this does the same two passes one band
//! of rows at a time, with the same weights and the same order of float
//! operations, keeping just a band of float rows per thread.

use image::RgbaImage;

/// The taps of one output pixel: the first source index and the
/// normalized weights.
struct Taps {
    left: usize,
    w: Vec<f32>,
}

fn triangle_kernel(x: f32) -> f32 {
    if x.abs() < 1.0 { 1.0 - x.abs() } else { 0.0 }
}

/// `image`'s clamp (keeps its exact comparisons).
fn clamp<N: PartialOrd>(a: N, min: N, max: N) -> N {
    if a < min {
        min
    } else if a > max {
        max
    } else {
        a
    }
}

/// The filter a [`Resampler`] uses onto the output grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kernel {
    /// Bilinear (triangle): the print step's filter until 1.12.8.
    #[default]
    Triangle,
    /// Each output pixel copies the nearest source pixel (pixel art).
    Nearest,
    /// Bicubic (Catmull–Rom).
    CatmullRom,
    /// Lanczos, 3 lobes.
    Lanczos3,
}

fn catmull_rom(x: f32) -> f32 {
    let x = x.abs();
    if x < 1.0 {
        1.5 * x * x * x - 2.5 * x * x + 1.0
    } else if x < 2.0 {
        -0.5 * x * x * x + 2.5 * x * x - 4.0 * x + 2.0
    } else {
        0.0
    }
}

fn lanczos3(x: f32) -> f32 {
    let x = x.abs();
    if x < 1e-6 {
        1.0
    } else if x < 3.0 {
        let px = std::f32::consts::PI * x;
        3.0 * px.sin() * (px / 3.0).sin() / (px * px)
    } else {
        0.0
    }
}

/// Taps for `kernel` (see [`taps`] for the triangle).
fn taps_with(src: u32, dst: u32, kernel: Kernel) -> Vec<Taps> {
    let (f, support): (fn(f32) -> f32, f32) = match kernel {
        Kernel::Triangle => return taps(src, dst),
        Kernel::Nearest => {
            let ratio = src as f32 / dst as f32;
            return (0..dst)
                .map(|o| Taps {
                    left: (((o as f32 + 0.5) * ratio) as usize).min(src as usize - 1),
                    w: vec![1.0],
                })
                .collect();
        }
        Kernel::CatmullRom => (catmull_rom, 2.0),
        Kernel::Lanczos3 => (lanczos3, 3.0),
    };
    taps_kernel(src, dst, f, support)
}

/// Taps for resampling `src` samples to `dst`, as `imageops`'s
/// `vertical_sample` / `horizontal_sample` compute them (support 1.0).
fn taps(src: u32, dst: u32) -> Vec<Taps> {
    taps_kernel(src, dst, triangle_kernel, 1.0)
}

fn taps_kernel(src: u32, dst: u32, kernel: fn(f32) -> f32, support: f32) -> Vec<Taps> {
    let ratio = src as f32 / dst as f32;
    let sratio = if ratio < 1.0 { 1.0 } else { ratio };
    let src_support = support * sratio;
    (0..dst)
        .map(|o| {
            let input = (o as f32 + 0.5) * ratio;
            let left = (input - src_support).floor() as i64;
            let left = clamp(left, 0, i64::from(src) - 1) as u32;
            let right = (input + src_support).ceil() as i64;
            let right = clamp(right, i64::from(left) + 1, i64::from(src)) as u32;
            let input = input - 0.5;
            let mut w = Vec::with_capacity((right - left) as usize);
            let mut sum = 0.0;
            for i in left..right {
                let k = kernel((i as f32 - input) / sratio);
                w.push(k);
                sum += k;
            }
            for k in w.iter_mut() {
                *k /= sum;
            }
            Taps {
                left: left as usize,
                w,
            }
        })
        .collect()
}

/// Triangle resampling of an 8-bit image with `C` channels (4 = RGBA,
/// 1 = gray) onto `nw × nh`, optionally mirrored left–right, produced any
/// band of output rows at a time. Every row is byte-identical to
/// `imageops::resize(.., FilterType::Triangle)` (+ `flip_horizontal`).
/// A resampler's source pixels: borrowed, or shared with a cache.
pub enum Src<'a> {
    Borrowed(&'a [u8]),
    Shared(std::sync::Arc<Vec<u8>>),
}

impl std::ops::Deref for Src<'_> {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            Src::Borrowed(s) => s,
            Src::Shared(s) => s,
        }
    }
}

impl<'a> From<&'a [u8]> for Src<'a> {
    fn from(s: &'a [u8]) -> Self {
        Src::Borrowed(s)
    }
}

impl<'a> From<&'a Vec<u8>> for Src<'a> {
    fn from(s: &'a Vec<u8>) -> Self {
        Src::Borrowed(s)
    }
}

impl From<std::sync::Arc<Vec<u8>>> for Src<'_> {
    fn from(s: std::sync::Arc<Vec<u8>>) -> Self {
        Src::Shared(s)
    }
}

pub struct Resampler<'a, const C: usize> {
    src: Src<'a>,
    sw: usize,
    sh: usize,
    nw: usize,
    nh: usize,
    mirror: bool,
    vt: Vec<Taps>,
    ht: Vec<Taps>,
}

impl<'a, const C: usize> Resampler<'a, C> {
    /// `src` is `sw × sh` pixels of `C` bytes, row-major.
    pub fn new(src: impl Into<Src<'a>>, sw: u32, sh: u32, nw: u32, nh: u32, mirror: bool) -> Self {
        Self::with_kernel(src, sw, sh, nw, nh, mirror, Kernel::Triangle)
    }

    /// [`Self::new`] with another filter.
    pub fn with_kernel(
        src: impl Into<Src<'a>>,
        sw: u32,
        sh: u32,
        nw: u32,
        nh: u32,
        mirror: bool,
        kernel: Kernel,
    ) -> Self {
        let src = src.into();
        assert_eq!(src.len(), sw as usize * sh as usize * C, "source size");
        // `imageops::resize` copies when the size is unchanged and returns
        // black when the source is empty; no taps are needed then.
        let direct = sw == 0 || sh == 0 || (sw, sh) == (nw, nh);
        Self {
            src,
            sw: sw as usize,
            sh: sh as usize,
            nw: nw as usize,
            nh: nh as usize,
            mirror,
            vt: if direct {
                Vec::new()
            } else {
                taps_with(sh, nh, kernel)
            },
            ht: if direct {
                Vec::new()
            } else {
                taps_with(sw, nw, kernel)
            },
        }
    }

    pub fn height(&self) -> usize {
        self.nh
    }

    /// Output rows from `y0` into `out` (whole rows of `nw · C` bytes).
    pub fn rows(&self, y0: usize, out: &mut [u8]) {
        let row = self.nw * C;
        if row == 0 {
            return;
        }
        assert!(
            out.len().is_multiple_of(row) && y0 + out.len() / row <= self.nh,
            "rows in range"
        );
        if self.sw == 0 || self.sh == 0 {
            out.fill(0);
        } else if self.vt.is_empty() {
            out.copy_from_slice(&self.src[y0 * row..y0 * row + out.len()]);
        } else {
            let mut tmp = vec![[0f32; C]; self.sw];
            for (r, orow) in out.chunks_mut(row).enumerate() {
                // Vertical: one float row at the source width.
                let t = &self.vt[y0 + r];
                for (x, acc) in tmp.iter_mut().enumerate() {
                    let mut s = [0f32; C];
                    for (i, &w) in t.w.iter().enumerate() {
                        let p = &self.src[((t.left + i) * self.sw + x) * C..][..C];
                        for (a, &v) in s.iter_mut().zip(p) {
                            *a += v as f32 * w;
                        }
                    }
                    *acc = s;
                }
                // Horizontal: to the output width, rounded to 8 bits.
                for (o, px) in self.ht.iter().zip(orow.as_chunks_mut::<C>().0) {
                    let mut s = [0f32; C];
                    for (i, &w) in o.w.iter().enumerate() {
                        for (a, &v) in s.iter_mut().zip(&tmp[o.left + i]) {
                            *a += v * w;
                        }
                    }
                    for (d, v) in px.iter_mut().zip(s) {
                        *d = clamp(v, 0.0, 255.0).round() as u8;
                    }
                }
            }
        }
        if self.mirror {
            for orow in out.chunks_mut(row) {
                let (px, _) = orow.as_chunks_mut::<C>();
                px.reverse();
            }
        }
    }
}

/// `imageops::resize(img, nw, nh, FilterType::Triangle)`, then mirrored
/// left–right when `mirror`, with the same bytes; in parallel row bands
/// without the full-size float intermediate.
pub fn resize_triangle(img: &RgbaImage, nw: u32, nh: u32, mirror: bool) -> RgbaImage {
    let (sw, sh) = img.dimensions();
    let rs = Resampler::<4>::new(img.as_raw(), sw, sh, nw, nh, mirror);
    let mut out = vec![0u8; nw as usize * nh as usize * 4];
    crate::par::rows_mut(&mut out, nw as usize * 4, |y0, band| rs.rows(y0, band));
    RgbaImage::from_raw(nw, nh, out).expect("buffer matches the size")
}

/// How new pixels are made when a design is enlarged (its upscale) and
/// when it's resampled onto the head's grid to print. Saved per design.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "snake_case")
)]
pub enum Method {
    /// Picks by the design: [`Method::Nearest`] for few colors with hard
    /// edges (pixel art, flat logos), else [`Method::PreserveDetails`].
    #[default]
    Automatic,
    /// The upscaler OpenDTF has had: Lanczos, edge smoothing, light
    /// sharpening (and Reduce noise). Prints with bilinear, as before.
    PreserveDetails,
    /// Bicubic (Catmull–Rom).
    Smooth,
    /// Lanczos and a firmer sharpen: for printing smaller than the file.
    Sharp,
    Lanczos,
    Nearest,
    Bilinear,
}

impl Method {
    pub const ALL: [Method; 7] = [
        Method::Automatic,
        Method::PreserveDetails,
        Method::Smooth,
        Method::Sharp,
        Method::Lanczos,
        Method::Nearest,
        Method::Bilinear,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Method::Automatic => "Automatic",
            Method::PreserveDetails => "Preserve details",
            Method::Smooth => "Smooth (bicubic)",
            Method::Sharp => "Sharp",
            Method::Lanczos => "Lanczos",
            Method::Nearest => "Nearest neighbor",
            Method::Bilinear => "Bilinear",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Method::Automatic => "Recommended · picks by the design",
            Method::PreserveDetails => "For enlarging photos and illustrations",
            Method::Smooth => "Soft, even gradients",
            Method::Sharp => "For printing smaller than the file",
            Method::Lanczos => "Crisp; may ring at hard edges",
            Method::Nearest => "Hard edges · pixel art",
            Method::Bilinear => "Soft and fast",
        }
    }

    /// The method used for `img`: [`Method::Automatic`] decided by its
    /// content, any other as is.
    pub fn resolve(self, img: &image::RgbaImage) -> Method {
        match self {
            Method::Automatic if hard_edged_few_colors(img) => Method::Nearest,
            Method::Automatic => Method::PreserveDetails,
            m => m,
        }
    }

    /// The print step's filter for a resolved method.
    pub fn kernel(self) -> Kernel {
        match self {
            Method::Nearest => Kernel::Nearest,
            Method::Smooth => Kernel::CatmullRom,
            Method::Sharp | Method::Lanczos => Kernel::Lanczos3,
            Method::Automatic | Method::PreserveDetails | Method::Bilinear => Kernel::Triangle,
        }
    }
}

/// Colors (RGBA) at most this many: flat art without anti-aliasing.
pub const FEW_COLORS: usize = 64;

/// Few distinct colors (alpha included, so anti-aliased or soft edges
/// count as many): pixel art and flat logos with hard edges. Looks at up
/// to 512 × 512 pixels spread over the image.
pub fn hard_edged_few_colors(img: &image::RgbaImage) -> bool {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return false;
    }
    let (sx, sy) = (w.div_ceil(512).max(1), h.div_ceil(512).max(1));
    let mut seen = std::collections::HashSet::new();
    for y in (0..h).step_by(sy as usize) {
        for x in (0..w).step_by(sx as usize) {
            let p = img.get_pixel(x, y).0;
            // Fully clear pixels count as one color whatever their RGB.
            let key = if p[3] == 0 { [0; 4] } else { p };
            seen.insert(key);
            if seen.len() > FEW_COLORS {
                return false;
            }
        }
    }
    seen.len() >= 2
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, imageops};

    fn card(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_fn(w, h, |x, y| {
            let n = ((x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503)) >> 13) as u8;
            let a = if (x + y) % 11 == 0 {
                0
            } else {
                255 - (x * 7 % 64) as u8
            };
            Rgba([(x * 255 / w) as u8 ^ (n & 15), (y * 255 / h) as u8, n, a])
        })
    }

    #[test]
    fn matches_imageops_triangle_byte_for_byte() {
        for (sw, sh) in [(1, 1), (3, 2), (37, 23), (120, 90)] {
            let img = card(sw, sh);
            for (nw, nh) in [
                (1, 1),
                (sw, sh),
                (sw * 3 + 1, sh * 6 - 1),
                (sw / 2 + 1, sh / 3 + 1),
                (257, 513),
            ] {
                for mirror in [false, true] {
                    let mut want = imageops::resize(&img, nw, nh, imageops::FilterType::Triangle);
                    if mirror {
                        imageops::flip_horizontal_in_place(&mut want);
                    }
                    let got = resize_triangle(&img, nw, nh, mirror);
                    assert!(got == want, "{sw}x{sh} -> {nw}x{nh} mirror {mirror}");
                    // Gray, as the white masks are resampled.
                    let gray = image::GrayImage::from_fn(sw, sh, |x, y| {
                        image::Luma([img.get_pixel(x, y).0[(x + y) as usize % 4]])
                    });
                    let mut want = imageops::resize(&gray, nw, nh, imageops::FilterType::Triangle);
                    if mirror {
                        imageops::flip_horizontal_in_place(&mut want);
                    }
                    let rs = Resampler::<1>::new(gray.as_raw(), sw, sh, nw, nh, mirror);
                    let mut got = vec![0u8; (nw * nh) as usize];
                    // In uneven bands.
                    let mut y = 0;
                    for (i, band) in got.chunks_mut(nw as usize * 5).enumerate() {
                        rs.rows(y, band);
                        y += band.len() / nw as usize;
                        assert!(i < 10_000);
                    }
                    assert!(
                        got == *want.as_raw(),
                        "gray {sw}x{sh} -> {nw}x{nh} mirror {mirror}"
                    );
                }
            }
        }
    }

    /// The other filters match `imageops::resize` with the same filter, so
    /// the print step's bicubic / Lanczos / nearest are the library's.
    #[test]
    fn kernels_match_the_image_library() {
        let img = card(37, 23);
        for (k, f) in [
            (Kernel::CatmullRom, imageops::FilterType::CatmullRom),
            (Kernel::Lanczos3, imageops::FilterType::Lanczos3),
            (Kernel::Nearest, imageops::FilterType::Nearest),
        ] {
            for (nw, nh) in [(90, 70), (20, 11)] {
                let rs = Resampler::<4>::with_kernel(img.as_raw(), 37, 23, nw, nh, false, k);
                let mut out = vec![0u8; nw as usize * nh as usize * 4];
                rs.rows(0, &mut out);
                let want = imageops::resize(&img, nw, nh, f);
                let diff = out
                    .iter()
                    .zip(want.as_raw())
                    .map(|(a, b)| a.abs_diff(*b))
                    .max()
                    .unwrap();
                assert!(diff <= 1, "{k:?} {nw}×{nh}: off by {diff}");
            }
        }
    }

    /// Nearest neighbor at 360 ppi onto 720 × 1080: every art pixel becomes
    /// an exact 2 × 3 block.
    #[test]
    fn nearest_at_360_ppi_makes_exact_dot_blocks() {
        let img = card(16, 12);
        let rs = Resampler::<4>::with_kernel(img.as_raw(), 16, 12, 32, 36, false, Kernel::Nearest);
        let mut out = vec![0u8; 32 * 36 * 4];
        rs.rows(0, &mut out);
        for y in 0..36usize {
            for x in 0..32usize {
                let src = img.get_pixel((x / 2) as u32, (y / 3) as u32).0;
                assert_eq!(&out[(y * 32 + x) * 4..][..4], &src[..], "({x}, {y})");
            }
        }
    }

    #[test]
    fn automatic_picks_nearest_for_few_colors_and_preserve_details_else() {
        let art = RgbaImage::from_fn(40, 40, |x, y| {
            if (x / 5 + y / 5) % 2 == 0 {
                Rgba([200, 30, 40, 255])
            } else {
                Rgba([0, 0, 0, 0])
            }
        });
        assert_eq!(Method::Automatic.resolve(&art), Method::Nearest);
        assert_eq!(
            Method::Automatic.resolve(&card(40, 40)),
            Method::PreserveDetails
        );
        assert_eq!(
            Method::Lanczos.resolve(&art),
            Method::Lanczos,
            "a choice is kept"
        );
        assert_eq!(
            Method::PreserveDetails.kernel(),
            Kernel::Triangle,
            "prints as before"
        );
        assert_eq!(Method::Sharp.kernel(), Kernel::Lanczos3);
    }
}
