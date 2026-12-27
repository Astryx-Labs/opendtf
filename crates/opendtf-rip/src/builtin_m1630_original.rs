//! The built-in color conversion for the original (non-Pro) M1630: color
//! out of the box, with no profile package loaded.
//!
//! The same kind of compact model as the Pro's ([`crate::builtin_m1630`]),
//! fitted to a different route: the one a working original M1630 prints
//! with in Colorbox. That is sRGB IEC61966-2.1 → the printer's Colorbox
//! equipment profile (v720x1080-DTF-4C, a MainTop-made ICC v4 output profile
//! with 17⁴ A2B and 25³ B2A tables), Perceptual, at the 100 % maximum ink
//! on every channel. The owner sampled it from their own files at run time.
//! Only the fitted numbers below are kept; no vendor file is shipped or
//! embedded (`tools/color/BUILTIN_PROFILE.md`).
//!
//! The model is the Pro's: tetrahedral interpolation in a 5 × 5 × 5 lattice
//! of each ink to the power 1 / [`OUT_POWER`], then the power, then the
//! clips. Two things differ, because the profiles differ:
//! - [`KNOTS`] sit higher (0.3, 0.55, 0.8): this profile bends most in the
//!   mid tones and highlights, not in the darks;
//! - the limits are the profile's own: its B2A table never puts out more
//!   than 250 % ink in total or 90 % black, so [`TOTAL_LIMIT`] is 2.5 and
//!   K is clipped at 0.9.
//!
//! Against that route, on a check grid it wasn't fitted on: mean ΔE2000
//! 0.87, 95th percentile 2.1, max 4.3 (through the equipment profile,
//! relative colorimetric). The white node is exactly zero, so paper white
//! prints no ink. Colorbox's density sliders and any curves aren't in the
//! profile and so aren't in the model.

use crate::builtin_m1630::{Model, N};
use crate::separation::Cmyk;
use image::RgbaImage;

/// sRGB levels of the lattice nodes on each axis.
pub const KNOTS: [f32; N] = [0.0, 0.3, 0.55, 0.8, 1.0];

/// The lattice holds each ink to the power 1 / OUT_POWER.
pub const OUT_POWER: f32 = 1.25;

/// Per-ink maximum, K C M Y: the equipment profile's own largest K is 0.9.
pub const MAX_INK: [f32; 4] = [0.9, 1.0, 1.0, 1.0];

/// Total ink limit: the equipment profile's own (250 %).
pub const TOTAL_LIMIT: f32 = 2.5;

/// Inks K C M Y (to the power 1 / [`OUT_POWER`]) at the lattice nodes, index
/// `(r · N + g) · N + b` over [`KNOTS`].
#[rustfmt::skip]
pub const LATTICE: [[f32; 4]; N * N * N] = [
    [0.9575, 0.4761, 0.4581, 0.5869],
    [0.1597, 1.0062, 0.8908, 0.2027],
    [-0.0213, 0.9650, 0.7187, -0.0219],
    [0.0154, 0.9759, 0.5993, 0.0191],
    [0.0035, 0.9510, 0.5351, 0.0048],
    [0.3731, 0.7686, 0.2497, 1.1216],
    [0.4102, 0.7857, 0.3819, 0.6273],
    [0.1050, 0.8419, 0.5586, 0.1422],
    [-0.0037, 0.8905, 0.5392, -0.0048],
    [0.0067, 0.8985, 0.4841, 0.0140],
    [-0.0218, 0.6839, 0.0998, 1.0121],
    [0.0044, 0.6995, 0.1678, 0.8414],
    [0.0516, 0.7305, 0.1399, 0.5048],
    [0.0102, 0.7792, 0.1301, 0.0477],
    [0.0028, 0.8152, 0.1470, 0.0053],
    [0.0020, 0.5251, 0.0022, 1.0052],
    [0.0041, 0.5593, -0.0062, 0.9380],
    [-0.0022, 0.5872, 0.0057, 0.6362],
    [-0.0045, 0.6022, 0.0083, 0.3559],
    [-0.0007, 0.6390, -0.0028, 0.0360],
    [0.0007, 0.3618, -0.0005, 0.9863],
    [-0.0006, 0.3895, 0.0035, 1.0164],
    [-0.0007, 0.4586, 0.0107, 0.7924],
    [0.0003, 0.4821, 0.0073, 0.4996],
    [0.0006, 0.5011, 0.0157, 0.2225],
    [0.6452, 0.2835, 1.0036, 0.7570],
    [0.0871, 0.7457, 1.0134, 0.1097],
    [0.0181, 0.7529, 0.7862, 0.0269],
    [0.0235, 0.8095, 0.7053, 0.0323],
    [0.0152, 0.8361, 0.6371, 0.0262],
    [0.5675, 0.4018, 0.2711, 1.0656],
    [0.4654, 0.5745, 0.4705, 0.4905],
    [0.0744, 0.7287, 0.6641, 0.1042],
    [0.0047, 0.7841, 0.6232, 0.0147],
    [0.0101, 0.8086, 0.5617, 0.0189],
    [-0.0009, 0.6349, 0.2166, 0.9970],
    [0.0264, 0.6552, 0.2738, 0.8489],
    [0.0883, 0.6677, 0.2590, 0.4740],
    [0.0077, 0.7104, 0.2782, 0.0246],
    [0.0030, 0.7471, 0.3041, 0.0139],
    [0.0053, 0.4924, -0.0225, 1.0069],
    [0.0046, 0.5295, -0.0395, 0.9239],
    [-0.0088, 0.5603, -0.0205, 0.6181],
    [-0.0109, 0.5817, -0.0240, 0.3380],
    [-0.0003, 0.6279, -0.0435, 0.0153],
    [-0.0011, 0.3375, 0.0015, 0.9889],
    [-0.0024, 0.3592, 0.0122, 1.0059],
    [-0.0000, 0.4265, 0.0202, 0.7902],
    [0.0028, 0.4572, 0.0151, 0.4972],
    [0.0018, 0.4763, 0.0294, 0.2097],
    [0.1207, 0.4283, 1.0371, 0.8801],
    [0.0425, 0.4894, 0.9930, 0.1035],
    [0.0117, 0.5716, 0.8679, 0.0251],
    [0.0276, 0.6621, 0.7374, 0.0510],
    [0.0153, 0.6938, 0.7268, 0.0318],
    [0.1824, 0.4077, 0.6858, 1.0476],
    [0.2037, 0.4444, 0.7144, 0.6246],
    [0.0306, 0.5538, 0.7675, 0.0532],
    [0.0139, 0.6398, 0.6982, 0.0408],
    [0.0152, 0.6700, 0.6627, 0.0325],
    [0.0997, 0.4231, 0.3239, 1.0015],
    [0.1158, 0.4596, 0.3650, 0.8017],
    [0.0802, 0.4941, 0.4243, 0.4325],
    [-0.0005, 0.5626, 0.4777, 0.0016],
    [0.0041, 0.6071, 0.4817, 0.0332],
    [-0.0086, 0.4051, -0.0174, 0.9978],
    [-0.0166, 0.4455, -0.0070, 0.8845],
    [-0.0131, 0.4729, 0.0146, 0.6014],
    [-0.0084, 0.4971, 0.0133, 0.2745],
    [0.0004, 0.5593, 0.0103, -0.0198],
    [-0.0004, 0.2691, 0.0084, 1.0029],
    [0.0013, 0.2831, 0.0207, 0.9905],
    [0.0025, 0.3355, 0.0222, 0.7645],
    [0.0039, 0.3741, 0.0195, 0.4996],
    [0.0020, 0.4070, 0.0324, 0.1655],
    [0.0049, 0.1492, 0.9999, 0.7943],
    [0.0074, 0.1691, 0.9844, 0.1638],
    [0.0096, 0.2480, 0.8905, 0.0266],
    [0.0094, 0.3782, 0.8492, 0.0257],
    [0.0071, 0.5073, 0.7399, 0.0256],
    [-0.0002, 0.2423, 0.7599, 0.9886],
    [0.0300, 0.2273, 0.7874, 0.6111],
    [0.0104, 0.2575, 0.8159, 0.0074],
    [0.0046, 0.3827, 0.7663, 0.0317],
    [0.0049, 0.4987, 0.7116, 0.0153],
    [-0.0141, 0.2599, 0.4836, 0.9735],
    [-0.0117, 0.2774, 0.5020, 0.7810],
    [0.0200, 0.2525, 0.5358, 0.4111],
    [-0.0044, 0.3313, 0.5783, -0.0297],
    [0.0019, 0.4462, 0.5477, 0.0346],
    [-0.0075, 0.2439, 0.0944, 0.9500],
    [-0.0138, 0.2653, 0.1270, 0.8394],
    [-0.0154, 0.2748, 0.1665, 0.5908],
    [-0.0099, 0.2928, 0.2025, 0.2350],
    [0.0022, 0.3717, 0.2290, -0.0205],
    [0.0015, 0.1634, -0.0003, 0.9959],
    [0.0051, 0.1707, -0.0063, 0.9262],
    [0.0062, 0.2006, -0.0165, 0.7073],
    [0.0045, 0.2199, -0.0213, 0.4665],
    [0.0013, 0.2785, -0.0286, 0.1054],
    [0.0003, 0.0004, 0.9815, 0.9509],
    [0.0032, -0.0087, 0.9727, 0.3497],
    [0.0035, -0.0087, 0.9033, -0.0113],
    [0.0045, 0.0458, 0.8603, 0.0293],
    [0.0088, 0.1531, 0.8051, 0.0478],
    [0.0040, -0.0039, 0.7822, 0.9669],
    [0.0066, -0.0103, 0.8032, 0.6326],
    [0.0028, -0.0148, 0.8402, 0.0036],
    [0.0045, 0.0469, 0.7944, 0.0497],
    [0.0042, 0.1446, 0.7436, 0.0271],
    [0.0018, 0.0128, 0.5185, 0.9445],
    [0.0059, 0.0124, 0.5305, 0.7805],
    [-0.0010, 0.0068, 0.5892, 0.4152],
    [-0.0014, 0.0242, 0.6313, -0.0342],
    [0.0006, 0.1153, 0.6195, 0.0364],
    [0.0021, 0.0324, 0.2190, 0.9289],
    [0.0051, 0.0250, 0.2453, 0.8260],
    [0.0026, 0.0193, 0.2856, 0.5892],
    [-0.0003, 0.0140, 0.3310, 0.1794],
    [0.0019, 0.0513, 0.3777, -0.0139],
    [0.0007, 0.0248, -0.0127, 0.9466],
    [0.0012, 0.0262, -0.0145, 0.8728],
    [0.0019, 0.0290, -0.0051, 0.6662],
    [0.0026, 0.0183, 0.0104, 0.4179],
    [0.0000, 0.0000, 0.0000, 0.0000],
];

/// The original M1630's model.
pub static ORIGINAL: Model = Model::new(KNOTS, OUT_POWER, MAX_INK, TOTAL_LIMIT, &LATTICE);

/// Raw inks K C M Y (0..=1) for one 8-bit sRGB color.
pub fn ink(rgb: [u8; 3]) -> [f32; 4] {
    ORIGINAL.ink(rgb)
}

/// Separate an RGBA image (8-bit sRGB) into K C M Y planes. Fully
/// transparent pixels get no ink.
pub fn separate(img: &RgbaImage) -> Cmyk {
    ORIGINAL.separate(img)
}

/// [`separate`] for RGBA pixels `src` into the matching K C M Y bytes.
pub(crate) fn separate_rows(src: &[u8], out: [&mut [u8]; 4]) {
    ORIGINAL.separate_rows(src, out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builtin_m1630::tests::{accuracy, checksum, sweep};
    use image::Rgba;

    #[test]
    fn white_prints_no_ink_and_black_is_rich_and_limited() {
        assert_eq!(ink([255, 255, 255]), [0.0; 4]);
        let k = ink([0, 0, 0]);
        assert!(k[0] > 0.8 && k[1..].iter().all(|&v| v > 0.3), "{k:?}");
        for c in [
            [0, 0, 0],
            [40, 0, 60],
            [0, 30, 0],
            [90, 60, 20],
            [20, 10, 5],
        ] {
            let v = ink(c);
            assert!(v.iter().sum::<f32>() <= TOTAL_LIMIT + 1e-5, "{c:?}: {v:?}");
            assert!(v.iter().zip(MAX_INK).all(|(x, m)| *x >= 0.0 && *x <= m));
        }
    }

    #[test]
    fn grays_darken_monotonically() {
        let mut last = -1.0f32;
        for v in (0..=255u8).rev().step_by(15) {
            let total: f32 = ink([v, v, v]).iter().sum();
            assert!(total >= last - 1e-3, "gray {v}: {total} after {last}");
            last = total;
        }
    }

    /// The fitted inks of the pure colors, as the equipment route puts them
    /// out (the route's own values in the comments): much more ink than the
    /// Pro's package, which is how this profile prints.
    #[test]
    fn primaries_match_the_equipment_route() {
        let near = |c: [u8; 3], want: [f32; 4]| {
            let got = ink(c);
            for (g, w) in got.iter().zip(want) {
                assert!((g - w).abs() < 0.07, "{c:?}: {got:?} vs {want:?}");
            }
        };
        near([0, 255, 255], [0.00, 0.42, 0.01, 0.15]); // cyan
        near([255, 0, 255], [0.00, 0.11, 0.75, 0.02]); // magenta
        near([255, 255, 0], [0.00, 0.01, 0.00, 0.94]); // yellow
        near([255, 0, 0], [0.00, 0.00, 0.95, 0.88]); // red
        near([0, 0, 255], [0.00, 0.92, 0.46, 0.00]); // blue
        near([128, 128, 128], [0.10, 0.43, 0.35, 0.35]); // mid gray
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

    #[test]
    fn differs_from_the_pro() {
        assert_ne!(
            checksum(&separate(&sweep())),
            checksum(&crate::builtin_m1630::separate(&sweep()))
        );
    }

    /// The model against the equipment route, both printed through the
    /// equipment profile. Needs the owner's file, never in the repo:
    /// `OPENDTF_EQUIPMENT=…/v720x1080-DTF-4C_mt.icm cargo test -p opendtf-rip
    /// builtin_m1630_original -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs OPENDTF_EQUIPMENT"]
    fn close_to_the_equipment_route() {
        use crate::color::{
            ColorChain, ColorOptions, IccProfile, Intent, PrinterProfile, SourceProfile,
        };
        use std::sync::Arc;
        let e = std::env::var("OPENDTF_EQUIPMENT").expect("OPENDTF_EQUIPMENT");
        let printer = Arc::new(
            PrinterProfile::from_parts(IccProfile::load(e.as_ref()).unwrap(), None).unwrap(),
        );
        let mut o = ColorOptions::new(printer.clone());
        o.source = SourceProfile::Srgb;
        o.chain = ColorChain::Direct;
        o.intent = Intent::Perceptual;
        o.black_point_compensation = false;
        let r = accuracy(&printer, |c| o.ink_for(c).unwrap(), ink);
        let (_, mean, p95, _) = r[0];
        assert!(mean < 1.2 && p95 < 2.5, "mean {mean} p95 {p95}");
        let (_, g, _, _) = r[1];
        assert!(g < 1.2, "grays {g}");
    }
}
