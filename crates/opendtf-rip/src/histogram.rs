//! Image histograms for the app's Preview panel: R, G, B and luminance in
//! 256 bins, weighted by alpha (transparent pixels print nothing, so they
//! don't count), with shadow / highlight clipping. Lives in the RIP crate so
//! it builds optimized even in the hot-reload profile.

use image::RgbaImage;

pub const BINS: usize = 256;
/// A clipping indicator lights up when more than this fraction of the
/// counted pixels sit at 0 (shadows) or 255 (highlights) in a channel.
pub const CLIP: f32 = 0.005;
/// Pixels sampled at most (a regular grid over larger images).
pub const MAX_SAMPLES: u64 = 160_000;

/// Channel order of [`Histogram::bins`].
pub const R: usize = 0;
pub const G: usize = 1;
pub const B: usize = 2;
pub const LUMA: usize = 3;

#[derive(Clone, Debug, PartialEq)]
pub struct Histogram {
    /// Share of the counted pixels per bin (each channel sums to 1, or 0
    /// when nothing was counted): R, G, B, luminance.
    pub bins: [[f32; BINS]; 4],
    /// Pixels sampled (any alpha above zero).
    pub samples: u32,
}

impl Default for Histogram {
    fn default() -> Self {
        Self {
            bins: [[0.0; BINS]; 4],
            samples: 0,
        }
    }
}

/// Rec. 709 luminance of 8-bit RGB (integer weights summing to 256).
#[inline]
pub fn luma(r: u8, g: u8, b: u8) -> u8 {
    ((54 * r as u32 + 183 * g as u32 + 19 * b as u32 + 128) >> 8) as u8
}

/// Grid step that keeps a `w` × `h` image under [`MAX_SAMPLES`].
pub fn stride(w: u32, h: u32) -> u32 {
    let n = w as u64 * h as u64;
    if n <= MAX_SAMPLES {
        1
    } else {
        ((n as f64 / MAX_SAMPLES as f64).sqrt().ceil() as u32).max(1)
    }
}

impl Histogram {
    /// The histogram of `img`, sampled on a grid (see [`stride`]).
    pub fn compute(img: &RgbaImage) -> Self {
        let (w, h) = img.dimensions();
        let step = stride(w, h) as usize;
        let mut counts = [[0u32; BINS]; 4];
        let mut total = 0u64;
        let mut samples = 0u32;
        let raw = img.as_raw();
        let row = w as usize * 4;
        for y in (0..h as usize).step_by(step) {
            let line = &raw[y * row..(y + 1) * row];
            for p in line.as_chunks::<4>().0.iter().step_by(step) {
                let a = p[3] as u32;
                if a == 0 {
                    continue;
                }
                samples += 1;
                total += a as u64;
                counts[R][p[0] as usize] += a;
                counts[G][p[1] as usize] += a;
                counts[B][p[2] as usize] += a;
                counts[LUMA][luma(p[0], p[1], p[2]) as usize] += a;
            }
        }
        let mut out = Histogram {
            samples,
            ..Default::default()
        };
        if total > 0 {
            let k = 1.0 / total as f64;
            for (o, c) in out.bins.iter_mut().zip(&counts) {
                for (o, &c) in o.iter_mut().zip(c) {
                    *o = (c as f64 * k) as f32;
                }
            }
        }
        out
    }

    /// Nothing was counted (a fully transparent image).
    pub fn is_empty(&self) -> bool {
        self.samples == 0
    }

    /// Channels (R, G, B) with more than [`CLIP`] of their pixels at 0.
    pub fn clips_shadows(&self) -> [bool; 3] {
        std::array::from_fn(|c| self.bins[c][0] > CLIP)
    }

    /// Channels (R, G, B) with more than [`CLIP`] of their pixels at 255.
    pub fn clips_highlights(&self) -> [bool; 3] {
        std::array::from_fn(|c| self.bins[c][BINS - 1] > CLIP)
    }

    /// Mean luminance, 0..=255.
    pub fn mean_luma(&self) -> f32 {
        self.bins[LUMA]
            .iter()
            .enumerate()
            .map(|(i, v)| i as f32 * v)
            .sum()
    }

    /// Several histograms as one, each counting by `weight` (e.g. its
    /// printed area). Empty parts and non-positive weights are skipped.
    pub fn combine<'a>(parts: impl IntoIterator<Item = (&'a Histogram, f32)>) -> Histogram {
        let mut out = Histogram::default();
        let mut sum = 0.0f32;
        for (h, w) in parts {
            if h.is_empty() || w <= 0.0 {
                continue;
            }
            sum += w;
            out.samples += h.samples;
            for (o, c) in out.bins.iter_mut().zip(&h.bins) {
                for (o, v) in o.iter_mut().zip(c) {
                    *o += v * w;
                }
            }
        }
        if sum > 0.0 {
            for o in out.bins.iter_mut().flatten() {
                *o /= sum;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn bins_count_each_channel_and_sum_to_one() {
        // Half pure red, half mid gray.
        let img = RgbaImage::from_fn(10, 10, |x, _| {
            if x < 5 {
                Rgba([255, 0, 0, 255])
            } else {
                Rgba([128, 128, 128, 255])
            }
        });
        let h = Histogram::compute(&img);
        assert_eq!(h.samples, 100);
        assert!(close(h.bins[R][255], 0.5) && close(h.bins[R][128], 0.5));
        assert!(close(h.bins[G][0], 0.5) && close(h.bins[G][128], 0.5));
        for c in &h.bins {
            assert!(close(c.iter().sum::<f32>(), 1.0));
        }
        // Red's luminance is 54/256 of 255.
        assert!(close(h.bins[LUMA][luma(255, 0, 0) as usize], 0.5));
        assert_eq!(luma(255, 0, 0), 54);
        assert_eq!(luma(255, 255, 255), 255);
        assert_eq!(luma(0, 0, 0), 0);
        assert_eq!(luma(0, 255, 0), 182);
    }

    #[test]
    fn transparent_pixels_do_not_count_and_alpha_weights() {
        let img = RgbaImage::from_fn(4, 1, |x, _| match x {
            0 => Rgba([255, 255, 255, 0]),
            1 => Rgba([0, 0, 0, 255]),
            2 => Rgba([200, 200, 200, 255]),
            _ => Rgba([100, 100, 100, 0]),
        });
        let h = Histogram::compute(&img);
        assert_eq!(h.samples, 2);
        assert!(close(h.bins[LUMA][0], 0.5) && close(h.bins[LUMA][200], 0.5));
        assert!(h.bins[LUMA][255] == 0.0);
        // Half-transparent counts half.
        let img = RgbaImage::from_fn(2, 1, |x, _| {
            if x == 0 {
                Rgba([0, 0, 0, 255])
            } else {
                Rgba([255, 255, 255, 85])
            }
        });
        let h = Histogram::compute(&img);
        assert!(close(h.bins[LUMA][0], 0.75), "{}", h.bins[LUMA][0]);
        assert!(Histogram::compute(&RgbaImage::new(3, 3)).is_empty());
    }

    #[test]
    fn clipping_needs_more_than_half_a_percent() {
        // 1000 px: 4 black (0.4 %) → no; 6 white (0.6 %) → yes.
        let img = RgbaImage::from_fn(1000, 1, |x, _| match x {
            0..4 => Rgba([0, 0, 0, 255]),
            4..10 => Rgba([255, 255, 255, 255]),
            _ => Rgba([120, 130, 140, 255]),
        });
        let h = Histogram::compute(&img);
        assert_eq!(h.clips_shadows(), [false; 3]);
        assert_eq!(h.clips_highlights(), [true; 3]);
        // A blown-out red channel alone.
        let img = RgbaImage::from_fn(10, 10, |x, _| {
            if x < 2 {
                Rgba([255, 40, 40, 255])
            } else {
                Rgba([120, 0, 140, 255])
            }
        });
        let h = Histogram::compute(&img);
        assert_eq!(h.clips_highlights(), [true, false, false]);
        assert_eq!(h.clips_shadows(), [false, true, false]);
    }

    #[test]
    fn large_images_are_sampled_on_a_grid() {
        assert_eq!(stride(400, 400), 1);
        assert_eq!(stride(1600, 1067), 4);
        let img = RgbaImage::from_pixel(1600, 1067, Rgba([10, 20, 30, 255]));
        let t = std::time::Instant::now();
        let h = Histogram::compute(&img);
        let ms = t.elapsed().as_secs_f32() * 1000.0;
        assert!(h.samples as u64 <= MAX_SAMPLES);
        assert!(h.samples > 100_000, "{}", h.samples);
        assert!(close(h.bins[B][30], 1.0));
        eprintln!("histogram of 1600 × 1067: {ms:.2} ms");
    }

    #[test]
    fn combine_weights_by_area() {
        let black = Histogram::compute(&RgbaImage::from_pixel(2, 2, Rgba([0, 0, 0, 255])));
        let white = Histogram::compute(&RgbaImage::from_pixel(8, 8, Rgba([255, 255, 255, 255])));
        let empty = Histogram::compute(&RgbaImage::new(2, 2));
        // Weights, not sample counts, decide: 3 parts black to 1 white.
        let h = Histogram::combine([(&black, 3.0), (&white, 1.0), (&empty, 5.0)]);
        assert!(close(h.bins[LUMA][0], 0.75) && close(h.bins[LUMA][255], 0.25));
        assert_eq!(h.samples, 4 + 64);
        assert!(close(h.mean_luma(), 63.75));
        assert!(Histogram::combine([]).is_empty());
    }
}
