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

/// Taps for resampling `src` samples to `dst`, as `imageops`'s
/// `vertical_sample` / `horizontal_sample` compute them (support 1.0).
fn taps(src: u32, dst: u32) -> Vec<Taps> {
    let ratio = src as f32 / dst as f32;
    let sratio = if ratio < 1.0 { 1.0 } else { ratio };
    let src_support = 1.0 * sratio;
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
                let k = triangle_kernel((i as f32 - input) / sratio);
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
            vt: if direct { Vec::new() } else { taps(sh, nh) },
            ht: if direct { Vec::new() } else { taps(sw, nw) },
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
}
