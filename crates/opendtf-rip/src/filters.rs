//! Neighborhood and color filters of the edit stack: color replace (soft
//! mask), edge-preserving denoise (bilateral) and upscaling for low-dpi art
//! (Lanczos3 with optional edge-aware smoothing and an unsharp pass).

use image::{RgbaImage, imageops};

/// Run `f(first_row, rows_out)` over horizontal bands of `dst` in parallel.
/// `f` may read anything it captured (e.g. a source image) while writing
/// only its band.
pub fn par_bands(dst: &mut RgbaImage, f: impl Fn(usize, &mut [u8]) + Sync) {
    let w = dst.width() as usize;
    let rows = dst.height() as usize;
    let row = w * 4;
    if row == 0 || rows == 0 {
        return;
    }
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(16);
    if threads <= 1 || row * rows < 128 * 1024 {
        f(0, dst.as_mut());
        return;
    }
    let per_rows = rows.div_ceil(threads * 2);
    let f = &f;
    std::thread::scope(|sc| {
        for (k, band) in dst.as_mut().chunks_mut(per_rows * row).enumerate() {
            sc.spawn(move || f(k * per_rows, band));
        }
    });
}

// ── color replace ─────────────────────────────────────────────────────

/// Replace one color (and what's near it) with another, through a soft
/// mask: pixels fade out of the effect with their distance from the source
/// color, so anti-aliased edges blend instead of breaking up.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ColorReplace {
    /// The color to replace (picked with the eyedropper).
    pub from: [u8; 3],
    /// Fuzziness: the mask's reach as a CIE ΔE distance, 0…100. Within half
    /// of it the replacement is full; it fades to nothing at the full reach.
    pub fuzz: f32,
    /// The color `from` becomes. `None`: only the shifts below.
    pub to: Option<[u8; 3]>,
    /// Extra hue shift in degrees, −180…+180.
    pub hue: f32,
    /// Extra saturation shift, −100…+100.
    pub saturation: f32,
    /// Extra lightness shift, −100…+100.
    pub lightness: f32,
}

impl Default for ColorReplace {
    fn default() -> Self {
        Self {
            from: [255, 0, 0],
            fuzz: 30.0,
            to: None,
            hue: 0.0,
            saturation: 0.0,
            lightness: 0.0,
        }
    }
}

impl ColorReplace {
    /// Nothing would change.
    pub fn is_noop(&self) -> bool {
        self.to.is_none_or(|t| t == self.from)
            && self.hue == 0.0
            && self.saturation == 0.0
            && self.lightness == 0.0
    }

    /// The HSL shift (hue in degrees, saturation and lightness 0…1) that
    /// takes `from` to the target, plus the extra shifts.
    fn shift(&self) -> [f32; 3] {
        let f = rgb_to_hsl(self.from);
        let (mut dh, mut ds, mut dl) = (0.0, 0.0, 0.0);
        if let Some(t) = self.to {
            let t = rgb_to_hsl(t);
            // A gray source has no hue: the target's hue is the hue.
            dh = if f[1] < 1e-4 { t[0] } else { t[0] - f[0] };
            ds = t[1] - f[1];
            dl = t[2] - f[2];
        }
        [
            dh + self.hue,
            ds + self.saturation / 100.0,
            dl + self.lightness / 100.0,
        ]
    }

    /// The mask weight (0…1) of a color.
    pub fn weight(&self, rgb: [u8; 3]) -> f32 {
        mask_weight(delta_e(lab(rgb), lab(self.from)), self.fuzz)
    }
}

fn mask_weight(de: f32, fuzz: f32) -> f32 {
    let r = fuzz.max(0.0);
    if r <= 0.0 {
        return if de < 0.5 { 1.0 } else { 0.0 };
    }
    let inner = r * 0.5;
    if de <= inner {
        1.0
    } else if de >= r {
        0.0
    } else {
        let t = (de - inner) / (r - inner);
        1.0 - t * t * (3.0 - 2.0 * t)
    }
}

/// sRGB 8-bit → linear, as a table.
fn lin_table() -> [f32; 256] {
    std::array::from_fn(|i| {
        let v = i as f32 / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    })
}

fn lab_with(lin: &[f32; 256], rgb: [u8; 3]) -> [f32; 3] {
    let [r, g, b] = rgb.map(|c| lin[c as usize]);
    // D65 sRGB → XYZ, normalized by the white point.
    let x = (0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.950_47;
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let z = (0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.088_83;
    let f = |t: f32| {
        if t > 0.008_856 {
            t.cbrt()
        } else {
            7.787 * t + 16.0 / 116.0
        }
    };
    let (fx, fy, fz) = (f(x), f(y), f(z));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

/// CIE L*a*b* of an sRGB color.
pub fn lab(rgb: [u8; 3]) -> [f32; 3] {
    lab_with(&lin_table(), rgb)
}

/// CIE76 ΔE.
pub fn delta_e(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

fn rgb_to_hsl(c: [u8; 3]) -> [f32; 3] {
    let [r, g, b] = c.map(|v| v as f32 / 255.0);
    let mx = r.max(g).max(b);
    let mn = r.min(g).min(b);
    let l = (mx + mn) / 2.0;
    let d = mx - mn;
    if d < 1e-6 {
        return [0.0, 0.0, l];
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-6);
    let h = if mx == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if mx == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    [h, s.min(1.0), l]
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> [f32; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h.rem_euclid(360.0) / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    [r + m, g + m, b + m]
}

/// Replace a color in place (RGB only; alpha is kept).
pub fn color_replace(img: &mut RgbaImage, cr: &ColorReplace) {
    if cr.is_noop() {
        return;
    }
    let lin = lin_table();
    let from = lab_with(&lin, cr.from);
    let [dh, ds, dl] = cr.shift();
    let fuzz = cr.fuzz;
    crate::edit::par_rows(img, |px| {
        for p in px.as_chunks_mut::<4>().0 {
            if p[3] == 0 {
                continue;
            }
            let rgb = [p[0], p[1], p[2]];
            let w = mask_weight(delta_e(lab_with(&lin, rgb), from), fuzz);
            if w <= 0.0 {
                continue;
            }
            let [h, s, l] = rgb_to_hsl(rgb);
            let out = hsl_to_rgb(h + dh, (s + ds).clamp(0.0, 1.0), (l + dl).clamp(0.0, 1.0));
            for i in 0..3 {
                let v = p[i] as f32 + (out[i] * 255.0 - p[i] as f32) * w;
                p[i] = v.round().clamp(0.0, 255.0) as u8;
            }
        }
    });
}

/// The mask itself as a gray image (255 = fully replaced): for display.
pub fn color_replace_mask(img: &RgbaImage, cr: &ColorReplace) -> image::GrayImage {
    let lin = lin_table();
    let from = lab_with(&lin, cr.from);
    image::GrayImage::from_fn(img.width(), img.height(), |x, y| {
        let p = img.get_pixel(x, y).0;
        let w = mask_weight(delta_e(lab_with(&lin, [p[0], p[1], p[2]]), from), cr.fuzz);
        image::Luma([(w * 255.0).round() as u8])
    })
}

// ── denoise ───────────────────────────────────────────────────────────

/// Edge-preserving noise reduction (a bilateral filter): neighbors count
/// by distance and by how close their color is, so flat areas smooth out
/// while edges, whose sides differ a lot, stay sharp.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Denoise {
    /// 0…100: how different (in 8-bit levels) colors may be and still be
    /// averaged; 100 ≈ 40 levels.
    pub strength: f32,
    /// Neighborhood radius in pixels, 1…8.
    pub radius: f32,
}

impl Default for Denoise {
    fn default() -> Self {
        Self {
            strength: 40.0,
            radius: 2.0,
        }
    }
}

/// Largest radius the bilateral filter runs at (pixels).
pub const DENOISE_MAX_RADIUS: u32 = 8;

pub fn denoise(img: &RgbaImage, d: &Denoise) -> RgbaImage {
    let sigma_r = d.strength.clamp(0.0, 100.0) * 0.4;
    if sigma_r <= 0.0 || d.radius < 0.5 {
        return img.clone();
    }
    bilateral(img, d.radius, sigma_r)
}

/// A bilateral filter of RGB, `radius` in pixels (Gaussian σ = radius / 2
/// over a window of ±ceil(radius)), range σ in 8-bit levels on the summed
/// absolute channel difference. Clear pixels neither change nor contribute.
pub fn bilateral(img: &RgbaImage, radius: f32, sigma_r: f32) -> RgbaImage {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let r = (radius.ceil() as usize).clamp(1, DENOISE_MAX_RADIUS as usize);
    let ss = (radius / 2.0).max(0.5);
    // Spatial weights, then range weights by summed |ΔR|+|ΔG|+|ΔB| (0…765)
    // (the sum reads as about √3 × a per-channel difference).
    let side = 2 * r + 1;
    let spatial: Vec<f32> = (0..side * side)
        .map(|k| {
            let (dx, dy) = ((k % side) as f32 - r as f32, (k / side) as f32 - r as f32);
            (-(dx * dx + dy * dy) / (2.0 * ss * ss)).exp()
        })
        .collect();
    let sr = sigma_r * 1.7;
    let range: Vec<f32> = (0..766)
        .map(|d| (-(d as f32).powi(2) / (2.0 * sr * sr)).exp())
        .collect();
    let src = img.as_raw();
    let mut out = img.clone();
    par_bands(&mut out, |y0, band| {
        let rows = band.len() / (w * 4);
        for yy in 0..rows {
            let y = y0 + yy;
            for x in 0..w {
                let i = (y * w + x) * 4;
                let c = &src[i..i + 4];
                if c[3] == 0 {
                    continue;
                }
                let (mut sum, mut wt) = ([0.0f32; 3], 0.0f32);
                let ylo = y.saturating_sub(r);
                let yhi = (y + r).min(h - 1);
                let xlo = x.saturating_sub(r);
                let xhi = (x + r).min(w - 1);
                for ny in ylo..=yhi {
                    let srow = (ny + r - y) * side;
                    let base = ny * w;
                    for nx in xlo..=xhi {
                        let j = (base + nx) * 4;
                        let q = &src[j..j + 4];
                        if q[3] == 0 {
                            continue;
                        }
                        let d = c[0].abs_diff(q[0]) as usize
                            + c[1].abs_diff(q[1]) as usize
                            + c[2].abs_diff(q[2]) as usize;
                        let k = spatial[srow + nx + r - x] * range[d];
                        sum[0] += k * q[0] as f32;
                        sum[1] += k * q[1] as f32;
                        sum[2] += k * q[2] as f32;
                        wt += k;
                    }
                }
                let o = &mut band[(yy * w + x) * 4..(yy * w + x) * 4 + 3];
                for ch in 0..3 {
                    o[ch] = (sum[ch] / wt).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    });
    out
}

// ── upscale ───────────────────────────────────────────────────────────

/// Enlarge low-resolution artwork before the other edits (Lanczos3).
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Upscale {
    /// Linear factor, 1…8.
    pub factor: f32,
    /// Unsharp amount after enlarging, percent (0 = off).
    pub sharpen: f32,
    /// Edge-aware smoothing after enlarging: softens stair-stepped edges
    /// and resampling ripples while keeping edges crisp.
    pub smooth: bool,
    /// The resolution step it was set to (360 or 720 ppi at the print size
    /// then): the step shown as chosen. `None` for 2× / 3× / 4×, and for
    /// projects from before 1.12.8 (their "300" keeps its factor).
    #[cfg_attr(feature = "serde", serde(default))]
    pub target_ppi: Option<u32>,
    /// Preserve details only: noise reduction before enlarging, 0–100 (0 =
    /// off), the Denoise filter at this strength.
    #[cfg_attr(feature = "serde", serde(default))]
    pub reduce_noise: f32,
}

impl Default for Upscale {
    fn default() -> Self {
        Self {
            factor: 2.0,
            sharpen: 40.0,
            smooth: true,
            target_ppi: None,
            reduce_noise: 0.0,
        }
    }
}

/// Largest upscale factor.
pub const UPSCALE_MAX: f32 = 8.0;

impl Upscale {
    /// The factor that brings `dpi` to `target` (at least 1, at most
    /// [`UPSCALE_MAX`]).
    pub fn factor_for(dpi: f32, target: f32) -> f32 {
        if dpi <= 0.0 {
            return 1.0;
        }
        (target / dpi).clamp(1.0, UPSCALE_MAX)
    }

    /// Output size for a `w × h` input.
    pub fn size(&self, w: u32, h: u32) -> (u32, u32) {
        let f = self.factor.clamp(1.0, UPSCALE_MAX);
        (
            ((w as f32 * f).round() as u32).max(1),
            ((h as f32 * f).round() as u32).max(1),
        )
    }
}

/// Lanczos3 to `nw × nh` with premultiplied alpha, so clear pixels' hidden
/// colors don't bleed into the edges.
pub fn resize_premultiplied(img: &RgbaImage, nw: u32, nh: u32) -> RgbaImage {
    if img.dimensions() == (nw, nh) {
        return img.clone();
    }
    let opaque = img.pixels().all(|p| p.0[3] == 255);
    if opaque {
        return imageops::resize(img, nw, nh, imageops::FilterType::Lanczos3);
    }
    let pre = image::ImageBuffer::<image::Rgba<f32>, Vec<f32>>::from_fn(
        img.width(),
        img.height(),
        |x, y| {
            let p = img.get_pixel(x, y).0;
            let a = p[3] as f32 / 255.0;
            image::Rgba([
                p[0] as f32 / 255.0 * a,
                p[1] as f32 / 255.0 * a,
                p[2] as f32 / 255.0 * a,
                a,
            ])
        },
    );
    let big = imageops::resize(&pre, nw, nh, imageops::FilterType::Lanczos3);
    RgbaImage::from_fn(nw, nh, |x, y| {
        let p = big.get_pixel(x, y).0;
        let a = p[3].clamp(0.0, 1.0);
        if a <= 1.0 / 510.0 {
            return image::Rgba([0, 0, 0, 0]);
        }
        let c = |v: f32| ((v / a).clamp(0.0, 1.0) * 255.0).round() as u8;
        image::Rgba([c(p[0]), c(p[1]), c(p[2]), (a * 255.0).round() as u8])
    })
}

/// Smoothing and sharpening after an enlargement by `factor`, with pixel
/// sizes multiplied by `k` (a display proxy runs it at its own scale).
pub fn upscale_finish(img: &mut RgbaImage, u: &Upscale, factor: f32, k: f32) {
    if u.smooth {
        let sigma = factor * 0.75 * k;
        if sigma >= 0.4 {
            *img = smooth_edges(img, sigma);
        }
    }
    if u.sharpen > 0.0 {
        let r = (factor * 0.5 * k).clamp(0.3, 10.0);
        let blurred = imageops::fast_blur(img, r);
        let amt = u.sharpen / 100.0;
        for (p, b) in img.pixels_mut().zip(blurred.pixels()) {
            for i in 0..3 {
                let v = p.0[i] as f32 + amt * (p.0[i] as f32 - b.0[i] as f32);
                p.0[i] = v.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

/// Round off the stair steps an enlargement inherits from hard-edged
/// low-res art: a premultiplied Gaussian of `sigma` pixels (so clear
/// pixels' hidden colors don't bleed in), then the alpha edge is
/// re-tightened with a smoothstep over 40…60 %, which keeps cut-out edges
/// crisp (a narrow anti-aliased band) but follows the rounded outline.
pub fn smooth_edges(img: &RgbaImage, sigma: f32) -> RgbaImage {
    let (w, h) = img.dimensions();
    let pre = image::ImageBuffer::<image::Rgba<f32>, Vec<f32>>::from_fn(w, h, |x, y| {
        let p = img.get_pixel(x, y).0;
        let a = p[3] as f32 / 255.0;
        image::Rgba([
            p[0] as f32 / 255.0 * a,
            p[1] as f32 / 255.0 * a,
            p[2] as f32 / 255.0 * a,
            a,
        ])
    });
    let soft = imageops::blur(&pre, sigma);
    let opaque = img.pixels().all(|p| p.0[3] == 255);
    RgbaImage::from_fn(w, h, |x, y| {
        let p = soft.get_pixel(x, y).0;
        let a = p[3].clamp(0.0, 1.0);
        if a <= 1.0 / 510.0 {
            return image::Rgba([0, 0, 0, 0]);
        }
        let c = |v: f32| ((v / a).clamp(0.0, 1.0) * 255.0).round() as u8;
        let a2 = if opaque {
            1.0
        } else {
            let t = ((a - 0.4) / 0.2).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        image::Rgba([c(p[0]), c(p[1]), c(p[2]), (a2 * 255.0).round() as u8])
    })
}

/// The enlarged image with `method` (resolved: not Automatic).
pub fn upscale_with(img: &RgbaImage, u: &Upscale, method: crate::resample::Method) -> RgbaImage {
    use crate::resample::Method;
    let f = u.factor.clamp(1.0, UPSCALE_MAX);
    let (nw, nh) = u.size(img.width(), img.height());
    match method {
        Method::Automatic | Method::PreserveDetails => {
            let src;
            let img = if u.reduce_noise > 0.0 {
                src = denoise(
                    img,
                    &Denoise {
                        strength: u.reduce_noise.clamp(0.0, 100.0),
                        ..Default::default()
                    },
                );
                &src
            } else {
                img
            };
            upscale(img, u)
        }
        Method::Nearest => imageops::resize(img, nw, nh, imageops::FilterType::Nearest),
        Method::Bilinear => resize_filter(img, nw, nh, imageops::FilterType::Triangle),
        Method::Smooth => resize_filter(img, nw, nh, imageops::FilterType::CatmullRom),
        Method::Lanczos => resize_premultiplied(img, nw, nh),
        Method::Sharp => {
            let mut out = resize_premultiplied(img, nw, nh);
            sharpen_after(&mut out, SHARP_AMOUNT, f, 1.0);
            out
        }
    }
}

/// Sharp's unsharp amount, percent.
pub const SHARP_AMOUNT: f32 = 70.0;

/// Unsharp mask after an enlargement by `factor` (pixel sizes × `k`).
pub fn sharpen_after(img: &mut RgbaImage, amount: f32, factor: f32, k: f32) {
    let r = (factor * 0.5 * k).clamp(0.3, 10.0);
    let blurred = imageops::fast_blur(img, r);
    let amt = amount / 100.0;
    for (p, b) in img.pixels_mut().zip(blurred.pixels()) {
        for i in 0..3 {
            let v = p.0[i] as f32 + amt * (p.0[i] as f32 - b.0[i] as f32);
            p.0[i] = v.round().clamp(0.0, 255.0) as u8;
        }
    }
}

/// [`resize_premultiplied`] with another filter.
pub fn resize_filter(img: &RgbaImage, nw: u32, nh: u32, f: imageops::FilterType) -> RgbaImage {
    if img.dimensions() == (nw, nh) {
        return img.clone();
    }
    if img.pixels().all(|p| p.0[3] == 255) {
        return imageops::resize(img, nw, nh, f);
    }
    let pre = image::ImageBuffer::<image::Rgba<f32>, Vec<f32>>::from_fn(
        img.width(),
        img.height(),
        |x, y| {
            let p = img.get_pixel(x, y).0;
            let a = p[3] as f32 / 255.0;
            image::Rgba([
                p[0] as f32 / 255.0 * a,
                p[1] as f32 / 255.0 * a,
                p[2] as f32 / 255.0 * a,
                a,
            ])
        },
    );
    let big = imageops::resize(&pre, nw, nh, f);
    RgbaImage::from_fn(nw, nh, |x, y| {
        let p = big.get_pixel(x, y).0;
        let a = p[3].clamp(0.0, 1.0);
        if a <= 1.0 / 510.0 {
            return image::Rgba([0, 0, 0, 0]);
        }
        let c = |v: f32| ((v / a).clamp(0.0, 1.0) * 255.0).round() as u8;
        image::Rgba([c(p[0]), c(p[1]), c(p[2]), (a * 255.0).round() as u8])
    })
}

/// The enlarged image (Preserve details: today's upscaler).
pub fn upscale(img: &RgbaImage, u: &Upscale) -> RgbaImage {
    let f = u.factor.clamp(1.0, UPSCALE_MAX);
    let (nw, nh) = u.size(img.width(), img.height());
    let mut out = resize_premultiplied(img, nw, nh);
    if f > 1.0 {
        upscale_finish(&mut out, u, f, 1.0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn color_replace_swaps_the_color_and_spares_the_rest() {
        let red = [220, 30, 40];
        let img = RgbaImage::from_fn(30, 10, |x, _| match x {
            0..10 => Rgba([red[0], red[1], red[2], 255]),
            10..20 => Rgba([30, 90, 200, 255]),
            _ => Rgba([250, 250, 250, 255]),
        });
        let cr = ColorReplace {
            from: red,
            to: Some([20, 160, 60]),
            fuzz: 25.0,
            ..Default::default()
        };
        let mut out = img.clone();
        color_replace(&mut out, &cr);
        let p = out.get_pixel(2, 2).0;
        for (got, want) in p[..3].iter().zip([20u8, 160, 60]) {
            assert!(got.abs_diff(want) <= 2, "{p:?}");
        }
        assert_eq!(out.get_pixel(15, 2), img.get_pixel(15, 2), "blue untouched");
        assert_eq!(
            out.get_pixel(25, 2),
            img.get_pixel(25, 2),
            "white untouched"
        );
    }

    #[test]
    fn color_replace_mask_is_soft_on_anti_aliased_edges() {
        let red = [220u8, 30, 40];
        let white = [255u8, 255, 255];
        // An anti-aliased edge: red → white over 11 steps.
        let ramp: Vec<[u8; 3]> = (0..=10)
            .map(|k| {
                let t = k as f32 / 10.0;
                [0, 1, 2].map(|i| (red[i] as f32 * (1.0 - t) + white[i] as f32 * t).round() as u8)
            })
            .collect();
        let cr = ColorReplace {
            from: red,
            to: Some([0, 0, 255]),
            fuzz: 60.0,
            ..Default::default()
        };
        let w: Vec<f32> = ramp.iter().map(|&c| cr.weight(c)).collect();
        assert_eq!(w[0], 1.0, "the color itself is fully replaced");
        assert_eq!(w[10], 0.0, "white isn't");
        assert!(
            w.windows(2).all(|p| p[1] <= p[0]),
            "weights fall off: {w:?}"
        );
        let partial = w.iter().filter(|&&v| v > 0.0 && v < 1.0).count();
        assert!(partial >= 2, "edge pixels get partial weight: {w:?}");
        // The replaced edge stays a smooth ramp: no hard jump between
        // neighbors bigger than the jump from fully replaced to the next.
        let mut img = RgbaImage::from_fn(11, 1, |x, _| {
            let c = ramp[x as usize];
            Rgba([c[0], c[1], c[2], 255])
        });
        color_replace(&mut img, &cr);
        let steps: Vec<u32> = (0..10)
            .map(|x| {
                let (a, b) = (img.get_pixel(x, 0).0, img.get_pixel(x + 1, 0).0);
                (0..3).map(|i| a[i].abs_diff(b[i]) as u32).sum()
            })
            .collect();
        let max = *steps.iter().max().unwrap();
        assert!(max < 330, "no hard step at the mask edge: {steps:?}");
        let mask = color_replace_mask(&img, &cr);
        assert_eq!(mask.dimensions(), (11, 1));
    }

    #[test]
    fn color_replace_hue_shift_without_target() {
        let mut img = RgbaImage::from_pixel(2, 2, Rgba([220, 30, 40, 255]));
        color_replace(
            &mut img,
            &ColorReplace {
                from: [220, 30, 40],
                hue: 120.0,
                ..Default::default()
            },
        );
        let p = img.get_pixel(0, 0).0;
        assert!(p[1] > p[0] && p[1] > p[2], "red + 120° = green: {p:?}");
        assert!(ColorReplace::default().is_noop());
    }

    /// A noisy step edge: 70 | 170, ± up to 8 levels of noise.
    fn noisy_step(w: u32, h: u32) -> RgbaImage {
        let mut seed = 12345u32;
        RgbaImage::from_fn(w, h, |x, _| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let n = ((seed >> 16) % 17) as i32 - 8;
            let base = if x < w / 2 { 70 } else { 170 };
            let v = (base + n).clamp(0, 255) as u8;
            Rgba([v, v, v, 255])
        })
    }

    fn row_stats(img: &RgbaImage, x0: u32, x1: u32) -> (f32, f32) {
        let v: Vec<f32> = (0..img.height())
            .flat_map(|y| (x0..x1).map(move |x| (x, y)))
            .map(|(x, y)| img.get_pixel(x, y).0[0] as f32)
            .collect();
        let m = v.iter().sum::<f32>() / v.len() as f32;
        let var = v.iter().map(|a| (a - m).powi(2)).sum::<f32>() / v.len() as f32;
        (m, var.sqrt())
    }

    #[test]
    fn denoise_smooths_flat_areas_and_keeps_the_edge_sharp() {
        let img = noisy_step(64, 32);
        let out = denoise(
            &img,
            &Denoise {
                strength: 60.0,
                radius: 3.0,
            },
        );
        let (_, before) = row_stats(&img, 4, 24);
        let (m, after) = row_stats(&out, 4, 24);
        assert!(after < before * 0.6, "noise {before:.2} → {after:.2}");
        assert!((m - 70.0).abs() < 2.0);
        // The edge: the two columns either side still differ by ~100.
        for y in 0..32 {
            let a = out.get_pixel(31, y).0[0] as i32;
            let b = out.get_pixel(32, y).0[0] as i32;
            assert!(b - a > 85, "edge blurred at row {y}: {a} → {b}");
        }
        // A plain blur of the same radius would not keep it.
        let blur = imageops::blur(&img, 1.5);
        let soft = (0..32)
            .filter(|&y| {
                blur.get_pixel(32, y).0[0] as i32 - blur.get_pixel(31, y).0[0] as i32 <= 85
            })
            .count();
        assert!(soft > 16, "the test edge is one a blur softens");
    }

    #[test]
    fn denoise_leaves_clear_pixels_alone() {
        let mut img = noisy_step(20, 20);
        for x in 0..20 {
            img.put_pixel(x, 0, Rgba([255, 0, 0, 0]));
        }
        let out = denoise(&img, &Denoise::default());
        assert_eq!(out.get_pixel(5, 0).0, [255, 0, 0, 0]);
    }

    #[test]
    fn upscale_sizes_and_dpi() {
        let img = RgbaImage::from_fn(50, 30, |x, y| Rgba([(x * 5) as u8, (y * 8) as u8, 90, 255]));
        for f in [2.0, 3.0, 4.0] {
            let u = Upscale {
                factor: f,
                ..Default::default()
            };
            let out = upscale(&img, &u);
            assert_eq!(out.dimensions(), ((50.0 * f) as u32, (30.0 * f) as u32));
        }
        // "To 300 dpi": 100 dpi art needs 3×; already-sharp art needs nothing.
        assert_eq!(Upscale::factor_for(100.0, 300.0), 3.0);
        assert_eq!(Upscale::factor_for(400.0, 300.0), 1.0);
        assert_eq!(Upscale::factor_for(10.0, 300.0), UPSCALE_MAX);
    }

    /// Mean alpha error against the ideal (anti-aliased) disc.
    fn disc_error(img: &RgbaImage, cx: f32, cy: f32, r: f32) -> f32 {
        let mut e = 0.0;
        let mut n = 0.0;
        for (x, y, p) in img.enumerate_pixels() {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            if (d - r).abs() < 3.0 {
                let ideal = (r - d + 0.5).clamp(0.0, 1.0);
                e += (p.0[3] as f32 / 255.0 - ideal).abs();
                n += 1.0;
            }
        }
        e / n
    }

    #[test]
    fn upscale_smoothing_rounds_off_jaggies() {
        // A hard-edged (aliased) disc at low resolution.
        let img = RgbaImage::from_fn(40, 40, |x, y| {
            let d = ((x as f32 + 0.5 - 20.0).powi(2) + (y as f32 + 0.5 - 20.0).powi(2)).sqrt();
            Rgba([230, 60, 40, if d < 14.0 { 255 } else { 0 }])
        });
        let f = 4.0;
        let up = |smooth| {
            upscale(
                &img,
                &Upscale {
                    factor: f,
                    sharpen: 0.0,
                    smooth,
                    ..Default::default()
                },
            )
        };
        let plain = disc_error(&up(false), 80.0, 80.0, 56.0);
        let smooth = disc_error(&up(true), 80.0, 80.0, 56.0);
        assert!(
            smooth < plain * 0.8,
            "stair steps: {plain:.3} → {smooth:.3}"
        );
        // Still a crisp edge: few partly clear pixels per edge pixel.
        let soft = up(true)
            .pixels()
            .filter(|p| p.0[3] > 25 && p.0[3] < 230)
            .count();
        assert!(
            soft < (2.0 * std::f32::consts::PI * 56.0 * 3.0) as usize,
            "{soft}"
        );
    }

    #[test]
    fn upscale_keeps_clear_pixels_clear_and_colors_clean() {
        // A red square on a clear background whose hidden color is green:
        // premultiplied resampling mustn't pull green into the edge.
        let img = RgbaImage::from_fn(20, 20, |x, y| {
            if (5..15).contains(&x) && (5..15).contains(&y) {
                Rgba([230, 20, 20, 255])
            } else {
                Rgba([0, 255, 0, 0])
            }
        });
        let out = upscale(
            &img,
            &Upscale {
                factor: 3.0,
                sharpen: 0.0,
                smooth: false,
                ..Default::default()
            },
        );
        assert_eq!(out.get_pixel(2, 2).0[3], 0);
        assert_eq!(out.get_pixel(30, 30).0[3], 255);
        for p in out.pixels().filter(|p| p.0[3] > 20) {
            assert!(p.0[1] < 90, "no green fringe: {:?}", p.0);
        }
    }
}

#[cfg(test)]
mod bench {
    use super::*;

    /// `cargo test -p opendtf-rip bench_denoise -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench_denoise_proxy() {
        let img = RgbaImage::from_fn(1600, 1067, |x, y| {
            image::Rgba([(x % 251) as u8, (y % 241) as u8, ((x + y) % 239) as u8, 255])
        });
        for r in [1.0, 2.0, 3.0, 5.0, 8.0] {
            let t = std::time::Instant::now();
            let _ = denoise(
                &img,
                &Denoise {
                    strength: 60.0,
                    radius: r,
                },
            );
            println!(
                "1600 px proxy, radius {r}: {:.0} ms",
                t.elapsed().as_secs_f32() * 1000.0
            );
        }
    }

    /// Each method enlarges to the same size; Nearest copies pixels;
    /// Preserve details is today's upscaler (byte for byte without Reduce
    /// noise); Sharp is crisper than Lanczos.
    #[test]
    fn upscale_methods() {
        use crate::resample::Method;
        let img = RgbaImage::from_fn(40, 30, |x, y| {
            let v = if (x as i32 - 20).pow(2) + (y as i32 - 15).pow(2) < 100 {
                230
            } else {
                30
            };
            image::Rgba([v, v / 2, 255 - v, 255])
        });
        let u = Upscale {
            factor: 3.0,
            ..Default::default()
        };
        for m in Method::ALL {
            assert_eq!(upscale_with(&img, &u, m).dimensions(), (120, 90), "{m:?}");
        }
        assert_eq!(
            upscale_with(&img, &u, Method::PreserveDetails),
            upscale(&img, &u)
        );
        let n = upscale_with(&img, &u, Method::Nearest);
        assert_eq!(n.get_pixel(61, 46), img.get_pixel(20, 15));
        let contrast = |o: &RgbaImage| {
            o.pixels()
                .zip(o.pixels().skip(1))
                .map(|(a, b)| a.0[0].abs_diff(b.0[0]) as u64)
                .sum::<u64>()
        };
        let (l, s) = (
            upscale_with(&img, &u, Method::Lanczos),
            upscale_with(&img, &u, Method::Sharp),
        );
        assert!(contrast(&s) > contrast(&l));
        // Reduce noise changes a noisy image's result.
        let noisy = RgbaImage::from_fn(40, 30, |x, y| {
            let n = ((x * 7919 + y * 104_729) % 23) as u8;
            image::Rgba([120 + n, 120, 120, 255])
        });
        let quiet = Upscale {
            reduce_noise: 60.0,
            ..u
        };
        assert_ne!(
            upscale_with(&noisy, &quiet, Method::PreserveDetails),
            upscale_with(&noisy, &u, Method::PreserveDetails)
        );
    }
}
