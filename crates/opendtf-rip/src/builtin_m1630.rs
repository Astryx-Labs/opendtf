//! The built-in M1630 Pro color conversion: color out of the box, with no
//! printer profile package and no reference profile.
//!
//! A compact model OpenDTF fitted to the printer's confirmed-good route
//! (sRGB → ISO Coated v2, Perceptual → the package's device link → its
//! calibration curves → its 180 % total ink limit, at a 100 % ink cap),
//! sampled from the owner's own files at run time. Only the fitted numbers
//! below are kept; no vendor file is shipped or embedded
//! (`tools/color/BUILTIN_PROFILE.md`).
//!
//! The model, per pixel (8-bit sRGB in, raw inks K C M Y out):
//! 1. tetrahedral interpolation in a 5 × 5 × 5 lattice ([`LATTICE`], nodes at
//!    the sRGB levels [`KNOTS`], closer together in the darks where black
//!    generation and the ink limit bend fastest) of each ink to the power
//!    1 / [`OUT_POWER`];
//! 2. the power [`OUT_POWER`] (so the ramps bend like the reference does);
//! 3. each ink clipped to [`MAX_INK`], then the total scaled down to
//!    [`TOTAL_LIMIT`] when above it.
//!
//! Against the reference route, on a check grid it wasn't fitted on: mean
//! ΔE2000 1.2, 95th percentile 2.4, max 4.2 (measured through the printer's
//! own profile; see the doc). The white node is exactly zero, so
//! paper white prints no ink. The white layer needs no curve (the
//! package's White curve is the identity).

use crate::separation::Cmyk;
use image::RgbaImage;

/// Lattice nodes per axis.
pub const N: usize = 5;

/// The sRGB levels (0..=1) of the lattice nodes on each axis.
pub const KNOTS: [f32; N] = [0.0, 0.2, 0.4, 0.65, 1.0];

/// Ink power applied after interpolation.
pub const OUT_POWER: f32 = 1.25;

/// Largest raw ink per channel, K C M Y (the package's K clip).
pub const MAX_INK: [f32; 4] = [0.847, 1.0, 1.0, 1.0];

/// Total ink limit, as a fraction (1.8 = 180 %).
pub const TOTAL_LIMIT: f32 = 1.8;

/// K C M Y (each to the power 1 / [`OUT_POWER`]) at node `(r, g, b)`, index
/// `(r · N + g) · N + b`, nodes at [`KNOTS`]. White (the last node) is zero.
#[rustfmt::skip]
pub const LATTICE: [[f32; 4]; N * N * N] = [
    [0.3131, 0.3338, 0.2148, 0.2912],
    [0.2131, 0.4932, 0.3398, 0.0418],
    [0.0516, 0.3823, 0.4716, 0.0770],
    [0.0008, 0.3734, 0.3395, 0.0353],
    [-0.0006, 0.3724, 0.2881, 0.0456],
    [0.2360, 0.2964, 0.0493, 0.8121],
    [0.2486, 0.3755, 0.0429, 0.2485],
    [0.1068, 0.3884, 0.2353, 0.0705],
    [-0.0079, 0.3986, 0.3116, 0.0442],
    [0.0019, 0.3663, 0.3023, 0.0402],
    [0.1125, 0.2623, 0.1017, 0.7542],
    [0.1102, 0.2901, 0.0893, 0.5756],
    [0.1182, 0.2973, 0.0999, 0.2057],
    [0.0027, 0.3684, 0.1925, 0.0564],
    [0.0007, 0.3372, 0.2497, 0.0551],
    [-0.0040, 0.2409, 0.0397, 0.6231],
    [-0.0058, 0.2510, 0.0402, 0.5818],
    [-0.0045, 0.2767, 0.0499, 0.4399],
    [-0.0028, 0.3142, 0.0196, 0.1805],
    [-0.0001, 0.2849, 0.0627, 0.0029],
    [0.0002, 0.1905, 0.0299, 0.4183],
    [0.0013, 0.1925, 0.0300, 0.3681],
    [0.0013, 0.1928, 0.0270, 0.3006],
    [0.0009, 0.1939, 0.0257, 0.2547],
    [0.0006, 0.1812, -0.0022, 0.1151],
    [0.2847, 0.0544, 0.7593, 0.2875],
    [0.1667, 0.3059, 0.7179, 0.0345],
    [0.0643, 0.3256, 0.5140, 0.0779],
    [-0.0042, 0.3627, 0.3775, 0.0254],
    [0.0004, 0.3624, 0.2913, 0.0455],
    [0.2563, 0.0994, 0.0639, 0.7427],
    [0.2805, 0.1368, 0.1191, 0.1530],
    [0.0895, 0.3040, 0.2903, 0.0730],
    [-0.0138, 0.3770, 0.3408, 0.0340],
    [0.0038, 0.3606, 0.3108, 0.0410],
    [0.1160, 0.2229, 0.1037, 0.7240],
    [0.1174, 0.2361, 0.0922, 0.4820],
    [0.1345, 0.2472, 0.0940, 0.1752],
    [0.0026, 0.3275, 0.2012, 0.0555],
    [0.0019, 0.3276, 0.2434, 0.0501],
    [-0.0057, 0.2266, 0.0477, 0.6252],
    [-0.0067, 0.2344, 0.0538, 0.5584],
    [-0.0045, 0.2566, 0.0598, 0.4199],
    [-0.0033, 0.2941, 0.0376, 0.1782],
    [-0.0001, 0.2722, 0.0747, -0.0020],
    [0.0013, 0.1857, 0.0283, 0.4023],
    [0.0024, 0.1870, 0.0256, 0.3650],
    [0.0021, 0.1870, 0.0231, 0.2911],
    [0.0016, 0.1902, 0.0217, 0.2575],
    [0.0008, 0.1794, -0.0093, 0.1089],
    [0.1856, 0.0465, 0.8490, 0.4318],
    [0.1199, 0.1478, 0.7979, 0.0622],
    [0.0406, 0.2401, 0.6486, 0.0980],
    [-0.0026, 0.2848, 0.4497, 0.0153],
    [0.0004, 0.3485, 0.3467, 0.0300],
    [0.1860, 0.0665, 0.2390, 0.7760],
    [0.2052, 0.0635, 0.2952, 0.2217],
    [0.0956, 0.2050, 0.3836, 0.0952],
    [-0.0090, 0.2920, 0.3693, 0.0308],
    [0.0034, 0.3485, 0.3468, 0.0298],
    [0.1357, 0.1272, 0.1137, 0.8587],
    [0.1436, 0.1231, 0.1069, 0.4168],
    [0.1559, 0.1379, 0.1216, 0.1400],
    [0.0028, 0.2542, 0.2324, 0.0575],
    [0.0020, 0.2849, 0.2429, 0.0433],
    [-0.0025, 0.1878, 0.0644, 0.6611],
    [-0.0060, 0.1932, 0.0696, 0.5509],
    [-0.0047, 0.2015, 0.0745, 0.3616],
    [0.0002, 0.2304, 0.0661, 0.1592],
    [-0.0005, 0.2330, 0.0984, -0.0090],
    [0.0008, 0.1659, 0.0283, 0.3999],
    [0.0022, 0.1666, 0.0250, 0.3576],
    [0.0024, 0.1703, 0.0224, 0.2864],
    [0.0012, 0.1757, 0.0202, 0.2518],
    [0.0005, 0.1709, -0.0157, 0.0981],
    [0.0625, 0.0522, 0.8255, 0.4091],
    [0.0268, 0.0958, 0.7877, 0.1592],
    [-0.0028, 0.1255, 0.6648, 0.0358],
    [-0.0016, 0.1404, 0.5652, 0.0027],
    [0.0003, 0.2357, 0.3935, 0.0166],
    [0.0778, 0.0619, 0.4519, 0.6416],
    [0.0617, 0.0756, 0.5510, 0.3169],
    [0.0129, 0.1197, 0.5000, 0.0978],
    [-0.0059, 0.1465, 0.4530, 0.0138],
    [0.0020, 0.2306, 0.3417, 0.0230],
    [0.0278, 0.1081, 0.2246, 0.8145],
    [0.0370, 0.1004, 0.2271, 0.4576],
    [0.0505, 0.1058, 0.2393, 0.2016],
    [-0.0026, 0.1508, 0.2767, 0.0523],
    [0.0016, 0.2153, 0.2422, 0.0364],
    [-0.0035, 0.1146, 0.0815, 0.7949],
    [-0.0044, 0.1180, 0.0916, 0.5833],
    [0.0001, 0.1211, 0.0992, 0.3283],
    [0.0027, 0.1396, 0.1153, 0.1364],
    [-0.0008, 0.1765, 0.1400, -0.0058],
    [0.0005, 0.1344, 0.0298, 0.3846],
    [0.0014, 0.1328, 0.0240, 0.3722],
    [0.0011, 0.1379, 0.0246, 0.3115],
    [-0.0002, 0.1406, 0.0106, 0.2273],
    [-0.0005, 0.1376, -0.0205, 0.0715],
    [-0.0011, 0.0295, 0.7046, 0.3416],
    [-0.0086, 0.0337, 0.6678, 0.2178],
    [-0.0016, 0.0290, 0.5650, 0.0751],
    [0.0008, 0.0526, 0.4684, -0.0037],
    [0.0001, 0.1218, 0.3879, 0.0124],
    [-0.0063, 0.0337, 0.5454, 0.4174],
    [-0.0144, 0.0308, 0.6172, 0.2824],
    [-0.0075, 0.0339, 0.5014, 0.1146],
    [0.0014, 0.0447, 0.4319, -0.0086],
    [0.0005, 0.1135, 0.3610, 0.0172],
    [-0.0116, 0.0473, 0.3019, 0.5077],
    [-0.0154, 0.0462, 0.3129, 0.3967],
    [-0.0118, 0.0547, 0.3260, 0.2328],
    [-0.0034, 0.0397, 0.3167, 0.0402],
    [0.0016, 0.0987, 0.2719, 0.0242],
    [-0.0021, 0.0199, 0.1361, 0.6191],
    [-0.0035, 0.0214, 0.1496, 0.4772],
    [-0.0062, 0.0304, 0.1709, 0.2905],
    [-0.0044, 0.0390, 0.1916, 0.1224],
    [0.0012, 0.0804, 0.1756, -0.0104],
    [0.0011, 0.0304, 0.0159, 0.5044],
    [0.0019, 0.0326, 0.0135, 0.4646],
    [0.0019, 0.0314, 0.0159, 0.3455],
    [0.0007, 0.0290, 0.0100, 0.2187],
    [0.0000, 0.0000, 0.0000, 0.0000],
];

/// A fitted built-in color model: the lattice and its knots, power and
/// limits. [`PRO`] is the M1630 Pro's; the original M1630's is in
/// [`crate::builtin_m1630_original`]. Both run the same code.
pub struct Model {
    pub knots: [f32; N],
    pub out_power: f32,
    pub max_ink: [f32; 4],
    pub total_limit: f32,
    pub lattice: &'static [[f32; 4]; N * N * N],
    cells: std::sync::OnceLock<[(u8, f32); 256]>,
    powers: std::sync::OnceLock<[f32; 1025]>,
}

/// The M1630 Pro's model.
pub static PRO: Model = Model::new(KNOTS, OUT_POWER, MAX_INK, TOTAL_LIMIT, &LATTICE);

impl Model {
    pub const fn new(
        knots: [f32; N],
        out_power: f32,
        max_ink: [f32; 4],
        total_limit: f32,
        lattice: &'static [[f32; 4]; N * N * N],
    ) -> Self {
        Self {
            knots,
            out_power,
            max_ink,
            total_limit,
            lattice,
            cells: std::sync::OnceLock::new(),
            powers: std::sync::OnceLock::new(),
        }
    }

    /// The interpolated inks before the power and the clips (tetrahedral
    /// interpolation as in the fit).
    fn raw(&self, rgb: [u8; 3]) -> [f32; 4] {
        let cell = self.cells();
        let i0 = rgb.map(|v| cell[v as usize].0 as usize);
        let f = rgb.map(|v| cell[v as usize].1);
        // Axes by decreasing fraction: the tetrahedron's path from the corner.
        // This is the order a stable `sort_by(|a, b| f[b].total_cmp(&f[a]))`
        // gives (unique for a total order: an axis goes before an earlier one
        // only on a strictly larger fraction), found without branches: the
        // fractions are noise in a photo, and mispredicted sorting branches
        // were most of the separation's time.
        let gt = |a: usize, b: usize| f[a].total_cmp(&f[b]).is_gt() as usize;
        let rank = [
            gt(1, 0) + gt(2, 0),
            1 - gt(1, 0) + gt(2, 1),
            2 - gt(2, 0) - gt(2, 1),
        ];
        let mut ord = [0usize; 3];
        for (axis, &r) in rank.iter().enumerate() {
            ord[r] = axis;
        }
        let stride = [N * N, N, 1];
        let mut at = (i0[0] * N + i0[1]) * N + i0[2];
        let mut acc = self.lattice[at].map(|v| v * (1.0 - f[ord[0]]));
        for k in 0..3 {
            at += stride[ord[k]];
            let w = f[ord[k]] - if k < 2 { f[ord[k + 1]] } else { 0.0 };
            for (a, v) in acc.iter_mut().zip(self.lattice[at]) {
                *a += w * v;
            }
        }
        acc
    }

    /// For each 8-bit level: the lattice cell (lower node) and the position
    /// in it.
    fn cells(&self) -> &[(u8, f32); 256] {
        self.cells.get_or_init(|| {
            std::array::from_fn(|v| {
                let x = v as f32 / 255.0;
                let j = (0..N - 1)
                    .rfind(|&j| x >= self.knots[j])
                    .unwrap_or(0)
                    .min(N - 2);
                let f = ((x - self.knots[j]) / (self.knots[j + 1] - self.knots[j])).clamp(0.0, 1.0);
                (j as u8, f)
            })
        })
    }

    /// Raw inks K C M Y (0..=1) for one 8-bit sRGB color.
    pub fn ink(&self, rgb: [u8; 3]) -> [f32; 4] {
        self.finish(self.raw(rgb).map(|v| v.max(0.0).powf(self.out_power)))
    }

    fn finish(&self, mut v: [f32; 4]) -> [f32; 4] {
        for (x, m) in v.iter_mut().zip(self.max_ink) {
            *x = x.clamp(0.0, m);
        }
        let total: f32 = v.iter().sum();
        if total > self.total_limit {
            let s = self.total_limit / total;
            v.iter_mut().for_each(|x| *x *= s);
        }
        v
    }

    /// `x^out_power` for x in 0..=1 from a table (the separation's hot path).
    #[inline]
    fn pow_fast(&self, x: f32) -> f32 {
        let t = self
            .powers
            .get_or_init(|| std::array::from_fn(|i| (i as f32 / 1024.0).powf(self.out_power)));
        let p = x.clamp(0.0, 1.0) * 1024.0;
        let i = (p as usize).min(1023);
        let f = p - i as f32;
        t[i] + (t[i + 1] - t[i]) * f
    }

    /// Separate an RGBA image (8-bit sRGB) into K C M Y planes. Fully
    /// transparent pixels get no ink.
    pub fn separate(&self, img: &RgbaImage) -> Cmyk {
        // Per pixel, so row bands in parallel give the same bytes.
        crate::par::separate(img, |s, o| self.separate_rows(s, o))
    }

    /// [`Model::separate`] for RGBA pixels `src` into the matching K C M Y
    /// bytes (left untouched where the pixel is fully transparent).
    pub(crate) fn separate_rows(&self, src: &[u8], [ok, oc, om, oy]: [&mut [u8]; 4]) {
        let to = |f: f32| (f * 255.0).round().clamp(0.0, 255.0) as u8;
        // The last color's inks: flat areas repeat a color many times.
        let mut last: Option<([u8; 3], [u8; 4])> = None;
        for (i, p) in src.as_chunks::<4>().0.iter().enumerate() {
            if p[3] == 0 {
                continue;
            }
            let rgb = [p[0], p[1], p[2]];
            let [k, c, m, y] = match last {
                Some((l, ink)) if l == rgb => ink,
                _ => {
                    let ink = self.finish(self.raw(rgb).map(|v| self.pow_fast(v))).map(to);
                    last = Some((rgb, ink));
                    ink
                }
            };
            ok[i] = k;
            oc[i] = c;
            om[i] = m;
            oy[i] = y;
        }
    }
}

/// Raw inks K C M Y (0..=1) for one 8-bit sRGB color (the M1630 Pro's).
pub fn ink(rgb: [u8; 3]) -> [f32; 4] {
    PRO.ink(rgb)
}

/// Separate an RGBA image (8-bit sRGB) into K C M Y planes with the M1630
/// Pro's model. Fully transparent pixels get no ink.
pub fn separate(img: &RgbaImage) -> Cmyk {
    PRO.separate(img)
}

/// [`separate`] for RGBA pixels `src` into the matching K C M Y bytes.
pub(crate) fn separate_rows(src: &[u8], out: [&mut [u8]; 4]) {
    PRO.separate_rows(src, out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn white_prints_no_ink_and_black_is_rich_and_limited() {
        assert_eq!(ink([255, 255, 255]), [0.0; 4]);
        let k = ink([0, 0, 0]);
        assert!(k[0] > 0.15 && k.iter().all(|&v| v > 0.1), "{k:?}");
        for c in [[0, 0, 0], [40, 0, 60], [0, 30, 0], [90, 60, 20]] {
            let v = ink(c);
            assert!(v.iter().sum::<f32>() <= TOTAL_LIMIT + 1e-5, "{c:?}: {v:?}");
            assert!(v.iter().zip(MAX_INK).all(|(x, m)| *x >= 0.0 && *x <= m));
        }
    }

    #[test]
    fn grays_are_balanced_and_darken_monotonically() {
        let mut last = -1.0f32;
        for v in (0..=255u8).rev().step_by(15) {
            let [k, c, m, y] = ink([v, v, v]);
            let total = k + c + m + y;
            assert!(total >= last - 1e-4, "gray {v}: {total} after {last}");
            last = total;
            // Neutral: C, M, Y stay close to each other along the gray axis.
            let (lo, hi) = (
                [c, m, y].into_iter().fold(1.0, f32::min),
                [c, m, y].into_iter().fold(0.0, f32::max),
            );
            assert!(hi - lo < 0.12, "gray {v}: C {c} M {m} Y {y}");
        }
    }

    #[test]
    fn primaries_use_the_right_inks() {
        let red = ink([255, 0, 0]);
        assert!(red[2] > 0.4 && red[3] > 0.2 && red[1] < 0.1, "red {red:?}");
        let blue = ink([0, 0, 255]);
        assert!(
            blue[1] > 0.2 && blue[2] > 0.15 && blue[3] < 0.1,
            "blue {blue:?}"
        );
        let yellow = ink([255, 255, 0]);
        assert!(
            yellow[3] > 0.3 && yellow[1] < 0.05 && yellow[2] < 0.1,
            "yellow {yellow:?}"
        );
    }

    #[test]
    fn separate_matches_ink_and_skips_transparent_pixels() {
        let mut img = RgbaImage::new(4, 1);
        let cols = [[200, 30, 90], [12, 140, 220], [128, 128, 128], [0, 0, 0]];
        for (x, c) in cols.iter().enumerate() {
            img.put_pixel(x as u32, 0, Rgba([c[0], c[1], c[2], 255]));
        }
        img.put_pixel(3, 0, Rgba([0, 0, 0, 0]));
        let s = separate(&img);
        for (x, c) in cols.iter().enumerate().take(3) {
            let v = ink(*c).map(|f| (f * 255.0).round() as i32);
            let got = [s.k.data[x], s.c.data[x], s.m.data[x], s.y.data[x]].map(i32::from);
            for (a, b) in got.iter().zip(v) {
                assert!((a - b).abs() <= 1, "{c:?}: {got:?} vs {v:?}");
            }
        }
        assert_eq!([s.k.data[3], s.c.data[3], s.m.data[3], s.y.data[3]], [0; 4]);
    }

    /// CIEDE2000 between two Lab colors.
    pub(crate) fn de2000(a: [f64; 3], b: [f64; 3]) -> f64 {
        use std::f64::consts::PI;
        let (l1, a1, b1, l2, a2, b2) = (a[0], a[1], a[2], b[0], b[1], b[2]);
        let cb = (a1.hypot(b1) + a2.hypot(b2)) / 2.0;
        let g = 0.5 * (1.0 - (cb.powi(7) / (cb.powi(7) + 25f64.powi(7))).sqrt());
        let (a1p, a2p) = ((1.0 + g) * a1, (1.0 + g) * a2);
        let (c1p, c2p) = (a1p.hypot(b1), a2p.hypot(b2));
        let hue = |b: f64, a: f64| {
            let h = b.atan2(a).to_degrees();
            if h < 0.0 { h + 360.0 } else { h }
        };
        let (h1p, h2p) = (hue(b1, a1p), hue(b2, a2p));
        let dl = l2 - l1;
        let dc = c2p - c1p;
        let mut dh = h2p - h1p;
        if c1p * c2p == 0.0 {
            dh = 0.0;
        } else if dh > 180.0 {
            dh -= 360.0;
        } else if dh < -180.0 {
            dh += 360.0;
        }
        let dhh = 2.0 * (c1p * c2p).sqrt() * (dh.to_radians() / 2.0).sin();
        let lb = (l1 + l2) / 2.0;
        let cbp = (c1p + c2p) / 2.0;
        let hb = if c1p * c2p == 0.0 {
            h1p + h2p
        } else if (h1p - h2p).abs() > 180.0 {
            if h1p + h2p < 360.0 {
                (h1p + h2p + 360.0) / 2.0
            } else {
                (h1p + h2p - 360.0) / 2.0
            }
        } else {
            (h1p + h2p) / 2.0
        };
        let t = 1.0 - 0.17 * ((hb - 30.0).to_radians()).cos()
            + 0.24 * ((2.0 * hb).to_radians()).cos()
            + 0.32 * ((3.0 * hb + 6.0).to_radians()).cos()
            - 0.20 * ((4.0 * hb - 63.0).to_radians()).cos();
        let dth = 30.0 * (-((hb - 275.0) / 25.0).powi(2)).exp();
        let rc = 2.0 * (cbp.powi(7) / (cbp.powi(7) + 25f64.powi(7))).sqrt();
        let sl = 1.0 + 0.015 * (lb - 50.0).powi(2) / (20.0 + (lb - 50.0).powi(2)).sqrt();
        let sc = 1.0 + 0.045 * cbp;
        let sh = 1.0 + 0.015 * cbp * t;
        let rt = -(2.0 * dth * PI / 180.0).sin() * rc;
        ((dl / sl).powi(2) + (dc / sc).powi(2) + (dhh / sh).powi(2) + rt * (dc / sc) * (dhh / sh))
            .sqrt()
    }

    #[test]
    fn de2000_reference_values() {
        // Sharma, Wu & Dalal (2005) test pairs 1 and 7.
        let d = de2000([50.0, 2.6772, -79.7751], [50.0, 0.0, -82.7485]);
        assert!((d - 2.0425).abs() < 1e-3, "{d}");
        let d = de2000([50.0, 0.0, 0.0], [50.0, -1.0, 2.0]);
        assert!((d - 2.3669).abs() < 1e-3, "{d}");
    }

    /// The built-in model against the confirmed-good reference route, both
    /// printed on this printer (Lab through the package's printer profile).
    /// Needs the owner's files, never in the repo:
    /// `OPENDTF_PMM=….pmm OPENDTF_REFERENCE=…/ISOcoated_v2_eci.icc cargo test
    /// -p opendtf-rip builtin_m1630 -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs OPENDTF_PMM and OPENDTF_REFERENCE"]
    fn close_to_the_reference_route() {
        use crate::color::{
            ColorChain, ColorOptions, Intent, PrinterProfile, ReferenceProfile, SourceProfile,
        };
        use std::sync::Arc;
        let pmm = std::env::var("OPENDTF_PMM").expect("OPENDTF_PMM");
        let rf = std::env::var("OPENDTF_REFERENCE").expect("OPENDTF_REFERENCE");
        let printer = Arc::new(PrinterProfile::load(pmm.as_ref()).unwrap());
        let mut o = ColorOptions::new(printer.clone());
        o.source = SourceProfile::Srgb;
        o.chain = ColorChain::Reference {
            profile: ReferenceProfile::load(rf.as_ref()).unwrap(),
            variant: Intent::Perceptual,
        };
        let r = accuracy(&printer, |c| o.ink_for(c).unwrap(), ink);
        let (_, mean, p95, _) = r[0];
        assert!(mean < 1.5 && p95 < 3.0, "mean {mean} p95 {p95}");
        let (_, g, _, _) = r[1];
        assert!(g < 1.5, "grays {g}");
    }

    /// ΔE2000 of `model` against `reference`, both printed on `printer`,
    /// per test set: (name, mean, p95, max). The sets: a 13³ check grid
    /// (no fit uses it), grays every 5 levels, skin tones, primaries,
    /// saturated mixes and dark warm tones.
    pub(crate) fn accuracy(
        printer: &crate::color::PrinterProfile,
        reference: impl Fn([u8; 3]) -> [f32; 4],
        model: impl Fn([u8; 3]) -> [f32; 4],
    ) -> Vec<(&'static str, f64, f64, f64)> {
        use crate::color::ink_to_lab;
        let lv = |i: u32| ((i * 255) as f64 / 12.0).round() as u8;
        let grid: Vec<[u8; 3]> = (0..13)
            .flat_map(|r| (0..13).flat_map(move |g| (0..13).map(move |b| [lv(r), lv(g), lv(b)])))
            .collect();
        let grays: Vec<[u8; 3]> = (0..=255u8).step_by(5).map(|v| [v, v, v]).collect();
        let sets: [(&'static str, Vec<[u8; 3]>); 6] = [
            ("check grid 13^3", grid),
            ("grays", grays),
            (
                "skin tones",
                vec![
                    [255, 224, 196],
                    [241, 194, 125],
                    [224, 172, 105],
                    [198, 134, 66],
                    [141, 85, 36],
                    [92, 51, 23],
                ],
            ),
            (
                "primaries",
                vec![
                    [255, 0, 0],
                    [0, 255, 0],
                    [0, 0, 255],
                    [0, 255, 255],
                    [255, 0, 255],
                    [255, 255, 0],
                ],
            ),
            (
                "saturated mixes",
                vec![
                    [255, 128, 0],
                    [128, 0, 255],
                    [0, 128, 255],
                    [255, 0, 128],
                    [128, 255, 0],
                    [0, 255, 128],
                ],
            ),
            (
                "dark warm tones",
                vec![
                    [96, 64, 0],
                    [80, 64, 16],
                    [80, 48, 0],
                    [64, 48, 16],
                    [96, 64, 32],
                    [80, 64, 48],
                ],
            ),
        ];
        sets.iter()
            .map(|(name, cols)| {
                let r: Vec<[f32; 4]> = cols.iter().map(|&c| reference(c)).collect();
                let m: Vec<[f32; 4]> = cols.iter().map(|&c| model(c)).collect();
                let (lr, lm) = (
                    ink_to_lab(printer, &r).unwrap(),
                    ink_to_lab(printer, &m).unwrap(),
                );
                let mut d: Vec<f64> = lr.iter().zip(&lm).map(|(a, b)| de2000(*a, *b)).collect();
                d.sort_by(f64::total_cmp);
                let mean = d.iter().sum::<f64>() / d.len() as f64;
                let p95 = d[((d.len() as f64 * 0.95) as usize).min(d.len() - 1)];
                let max = d[d.len() - 1];
                println!(
                    "{name:24} n {:5}  ΔE00 mean {mean:5.2}  p95 {p95:5.2}  max {max:5.2}",
                    d.len()
                );
                (*name, mean, p95, max)
            })
            .collect()
    }

    /// A stable checksum of a separation (FNV-1a over K, C, M, Y).
    pub(crate) fn checksum(s: &Cmyk) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for plane in [&s.k.data, &s.c.data, &s.m.data, &s.y.data] {
            for &b in plane.iter() {
                h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
            }
        }
        h
    }

    /// A 64 × 64 sweep through the whole cube.
    pub(crate) fn sweep() -> RgbaImage {
        RgbaImage::from_fn(64, 64, |x, y| {
            Rgba([(x * 4) as u8, (y * 4) as u8, ((x + y) * 2) as u8, 255])
        })
    }

    /// The Pro's separation is byte for byte what it was before the model
    /// was shared with the original M1630 (a hash of a gradient sweep).
    #[test]
    fn the_pro_separates_exactly_as_before() {
        let s = separate(&sweep());
        assert_eq!(checksum(&s), PRO_SWEEP, "{:#x}", checksum(&s));
    }

    /// [`the_pro_separates_exactly_as_before`]'s checksum, from the code
    /// before the shared model (1.11.0).
    const PRO_SWEEP: u64 = 0xc672_9ab8_a0a3_7cba;

    #[test]
    fn deterministic() {
        assert_eq!(ink([17, 99, 201]), ink([17, 99, 201]));
        let img = RgbaImage::from_pixel(3, 3, Rgba([10, 200, 60, 255]));
        assert_eq!(separate(&img).c.data, separate(&img).c.data);
    }
}
