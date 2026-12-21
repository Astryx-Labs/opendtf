//! RGB → CMYK separation.
//!
//! This is a naive, profile-free placeholder with simple gray component
//! replacement (GCR). Phase 4 replaces it with an lcms2 ICC transform. The
//! function signature stays the same so the pipeline does not change.

use crate::Plane;
use image::RgbaImage;

pub struct Cmyk {
    pub c: Plane,
    pub m: Plane,
    pub y: Plane,
    pub k: Plane,
}

/// `gcr` in 0.0..=1.0: how much of the shared gray component moves to K.
/// `ink_limit` caps total C+M+Y+K coverage in percent (e.g. 280).
/// Fully transparent pixels get no ink.
pub fn naive_cmyk(img: &RgbaImage, gcr: f32, ink_limit: u32) -> Cmyk {
    // Per pixel, so row bands in parallel give the same bytes.
    crate::par::separate(img, |src, out| naive_rows(src, gcr, ink_limit, out))
}

/// [`naive_cmyk`] for RGBA pixels `src` into the matching K C M Y bytes
/// (left untouched where the pixel is fully transparent).
pub(crate) fn naive_rows(src: &[u8], gcr: f32, ink_limit: u32, [ok, oc, om, oy]: [&mut [u8]; 4]) {
    let limit = ink_limit as f32 / 100.0;
    for (i, px) in src.as_chunks::<4>().0.iter().enumerate() {
        let [r, g, b, a] = *px;
        if a == 0 {
            continue;
        }
        let (c, m, yy) = (
            1.0 - r as f32 / 255.0,
            1.0 - g as f32 / 255.0,
            1.0 - b as f32 / 255.0,
        );
        let k = c.min(m).min(yy) * gcr.clamp(0.0, 1.0);
        let mut v = [c - k, m - k, yy - k, k];
        let total: f32 = v.iter().sum();
        if total > limit {
            let s = limit / total;
            v.iter_mut().for_each(|c| *c *= s);
        }
        let to = |f: f32| (f * 255.0).round().clamp(0.0, 255.0) as u8;
        oc[i] = to(v[0]);
        om[i] = to(v[1]);
        oy[i] = to(v[2]);
        ok[i] = to(v[3]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn black_goes_to_k_with_full_gcr() {
        let img = RgbaImage::from_pixel(1, 1, Rgba([0, 0, 0, 255]));
        let s = naive_cmyk(&img, 1.0, 400);
        assert_eq!((s.c.get(0, 0), s.k.get(0, 0)), (0, 255));
    }

    #[test]
    fn ink_limit_applies() {
        let img = RgbaImage::from_pixel(1, 1, Rgba([0, 0, 0, 255]));
        let s = naive_cmyk(&img, 0.0, 200);
        let total: u32 = [&s.c, &s.m, &s.y, &s.k]
            .iter()
            .map(|p| p.get(0, 0) as u32)
            .sum();
        assert!(total <= 510 + 1, "total {total}");
    }

    #[test]
    fn transparent_gets_no_ink() {
        let img = RgbaImage::from_pixel(1, 1, Rgba([0, 0, 0, 0]));
        let s = naive_cmyk(&img, 1.0, 400);
        assert_eq!(s.k.get(0, 0), 0);
    }
}
