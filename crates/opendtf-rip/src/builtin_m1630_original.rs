//! The built-in color conversion for the original (non-Pro) M1630: color
//! out of the box, with no profile package loaded.
//!
//! The same kind of compact model as the Pro's ([`crate::builtin_m1630`]),
//! fitted to a different route: sRGB IEC61966-2.1 → the printer's Colorbox
//! equipment profile (v720x1080-DTF-4C, a MainTop-made ICC v4 output profile
//! with 17⁴ A2B and 25³ B2A tables, which describes this printer's inks),
//! Perceptual → the M1630 Pro's measured ML 720×1080 calibration curves for
//! K C M Y → that calibration's 200 % total ink limit. It is made for
//! 720 × 1080 prints. The white layer has no curve. The owner sampled it
//! from their own files at run time.
//! Only the fitted numbers below are kept; no vendor file is shipped or
//! embedded (`tools/color/BUILTIN_PROFILE.md`).
//!
//! The model is the Pro's: tetrahedral interpolation in a 5 × 5 × 5 lattice
//! of each ink to the power 1 / [`OUT_POWER`], then the power, then the
//! clips. Two things differ, because the profiles differ:
//! - [`KNOTS`] sit higher (0.3, 0.55, 0.8): this profile bends most in the
//!   mid tones and highlights, not in the darks;
//! - the limits are the route's: after the curves no color takes more than
//!   about 177 % ink or 0.6 black, so [`TOTAL_LIMIT`] is the calibration's
//!   2.0 and K is clipped at 0.6.
//!
//! Against that route, on a check grid it wasn't fitted on: mean ΔE2000
//! 0.78, 95th percentile 1.8, max 4.0 (through the equipment profile and
//! the curves, relative colorimetric). The white node is exactly zero, so
//! paper white prints no ink. Colorbox's density sliders aren't in the
//! model.

use crate::builtin_m1630::{Model, N};
use crate::separation::Cmyk;
use image::RgbaImage;

/// sRGB levels of the lattice nodes on each axis.
pub const KNOTS: [f32; N] = [0.0, 0.3, 0.55, 0.8, 1.0];

/// The lattice holds each ink to the power 1 / OUT_POWER.
pub const OUT_POWER: f32 = 1.25;

/// Per-ink maximum, K C M Y: the route's largest K is 0.6.
pub const MAX_INK: [f32; 4] = [0.6, 1.0, 1.0, 1.0];

/// Total ink limit: the ML 720×1080 calibration's (200 %).
pub const TOTAL_LIMIT: f32 = 2.0;

/// Inks K C M Y (to the power 1 / [`OUT_POWER`]) at the lattice nodes, index
/// `(r · N + g) · N + b` over [`KNOTS`].
// Fitted numbers; one may happen to look like a math constant.
#[allow(clippy::approx_constant)]
#[rustfmt::skip]
pub const LATTICE: [[f32; 4]; N * N * N] = [
    [0.6620, 0.2822, 0.2989, 0.4018],
    [0.0827, 0.7483, 0.6916, 0.1187],
    [-0.0113, 0.7265, 0.5340, -0.0119],
    [0.0089, 0.7386, 0.4172, 0.0118],
    [0.0020, 0.7106, 0.3578, 0.0032],
    [0.2102, 0.4938, 0.1472, 1.0911],
    [0.2316, 0.5161, 0.2262, 0.4215],
    [0.0615, 0.5900, 0.3684, 0.0856],
    [-0.0022, 0.6396, 0.3513, -0.0022],
    [0.0039, 0.6499, 0.3108, 0.0088],
    [-0.0118, 0.4325, 0.0604, 1.0069],
    [0.0037, 0.4438, 0.1034, 0.6560],
    [0.0302, 0.4682, 0.0839, 0.3261],
    [0.0059, 0.5158, 0.0757, 0.0286],
    [0.0017, 0.5540, 0.0857, 0.0036],
    [0.0011, 0.3141, 0.0015, 0.9968],
    [0.0021, 0.3409, -0.0039, 0.8059],
    [-0.0014, 0.3619, 0.0032, 0.4360],
    [-0.0026, 0.3710, 0.0053, 0.2219],
    [-0.0004, 0.3954, -0.0008, 0.0231],
    [0.0004, 0.2054, -0.0004, 0.9521],
    [-0.0003, 0.2206, 0.0021, 0.9882],
    [-0.0004, 0.2673, 0.0066, 0.5894],
    [0.0002, 0.2848, 0.0047, 0.3245],
    [0.0004, 0.2999, 0.0096, 0.1376],
    [0.3849, 0.1523, 0.8241, 0.5598],
    [0.0414, 0.4775, 0.8446, 0.0531],
    [0.0127, 0.4924, 0.5950, 0.0199],
    [0.0135, 0.5493, 0.5160, 0.0200],
    [0.0089, 0.5792, 0.4511, 0.0169],
    [0.3324, 0.2321, 0.1493, 0.9901],
    [0.2658, 0.3503, 0.3014, 0.3145],
    [0.0443, 0.4674, 0.4705, 0.0639],
    [0.0023, 0.5219, 0.4362, 0.0099],
    [0.0060, 0.5492, 0.3810, 0.0120],
    [-0.0011, 0.3962, 0.1332, 0.9826],
    [0.0153, 0.4108, 0.1664, 0.6616],
    [0.0511, 0.4187, 0.1517, 0.3005],
    [0.0044, 0.4513, 0.1632, 0.0146],
    [0.0018, 0.4860, 0.1815, 0.0090],
    [0.0030, 0.2897, -0.0139, 0.9909],
    [0.0025, 0.3186, -0.0242, 0.7853],
    [-0.0052, 0.3415, -0.0117, 0.4145],
    [-0.0063, 0.3565, -0.0127, 0.2111],
    [-0.0001, 0.3876, -0.0242, 0.0102],
    [-0.0006, 0.1908, 0.0009, 0.9544],
    [-0.0013, 0.2017, 0.0075, 0.9729],
    [0.0001, 0.2448, 0.0124, 0.5830],
    [0.0017, 0.2667, 0.0090, 0.3244],
    [0.0010, 0.2822, 0.0173, 0.1286],
    [0.0669, 0.2446, 0.9177, 0.6766],
    [0.0243, 0.2858, 0.8654, 0.0447],
    [0.0077, 0.3456, 0.6777, 0.0200],
    [0.0159, 0.4139, 0.5467, 0.0317],
    [0.0090, 0.4374, 0.5374, 0.0205],
    [0.1018, 0.2325, 0.4853, 1.0043],
    [0.1156, 0.2551, 0.5121, 0.4108],
    [0.0189, 0.3344, 0.5717, 0.0334],
    [0.0077, 0.3965, 0.5115, 0.0258],
    [0.0090, 0.4170, 0.4765, 0.0210],
    [0.0566, 0.2418, 0.1939, 0.9621],
    [0.0656, 0.2664, 0.2204, 0.5953],
    [0.0461, 0.2919, 0.2651, 0.2761],
    [-0.0003, 0.3414, 0.3014, 0.0006],
    [0.0025, 0.3712, 0.3054, 0.0211],
    [-0.0048, 0.2312, -0.0100, 0.9579],
    [-0.0092, 0.2569, -0.0037, 0.7145],
    [-0.0073, 0.2759, 0.0089, 0.4024],
    [-0.0048, 0.2941, 0.0077, 0.1706],
    [0.0002, 0.3403, 0.0049, -0.0116],
    [-0.0003, 0.1523, 0.0051, 0.9934],
    [0.0007, 0.1591, 0.0125, 0.9261],
    [0.0014, 0.1885, 0.0134, 0.5528],
    [0.0023, 0.2107, 0.0115, 0.3264],
    [0.0012, 0.2310, 0.0193, 0.1007],
    [0.0031, 0.0837, 0.8651, 0.5806],
    [0.0047, 0.0946, 0.8489, 0.0893],
    [0.0055, 0.1380, 0.7082, 0.0213],
    [0.0055, 0.2145, 0.6585, 0.0156],
    [0.0042, 0.3000, 0.5502, 0.0165],
    [0.0007, 0.1368, 0.5662, 0.8903],
    [0.0186, 0.1280, 0.5905, 0.4044],
    [0.0061, 0.1429, 0.6210, 0.0042],
    [0.0026, 0.2176, 0.5765, 0.0195],
    [0.0030, 0.2962, 0.5222, 0.0101],
    [-0.0077, 0.1470, 0.3068, 0.8893],
    [-0.0058, 0.1570, 0.3249, 0.5734],
    [0.0120, 0.1409, 0.3538, 0.2597],
    [-0.0026, 0.1855, 0.3912, -0.0188],
    [0.0012, 0.2591, 0.3663, 0.0220],
    [-0.0042, 0.1376, 0.0568, 0.8410],
    [-0.0078, 0.1497, 0.0752, 0.6503],
    [-0.0088, 0.1542, 0.0977, 0.3984],
    [-0.0056, 0.1636, 0.1198, 0.1450],
    [0.0012, 0.2091, 0.1336, -0.0119],
    [0.0008, 0.0914, -0.0005, 0.9563],
    [0.0029, 0.0957, -0.0038, 0.7901],
    [0.0035, 0.1127, -0.0097, 0.4978],
    [0.0025, 0.1235, -0.0123, 0.2997],
    [0.0007, 0.1555, -0.0157, 0.0637],
    [0.0002, 0.0003, 0.8406, 0.7857],
    [0.0018, -0.0049, 0.8350, 0.2100],
    [0.0020, -0.0048, 0.7289, -0.0030],
    [0.0027, 0.0260, 0.6711, 0.0174],
    [0.0051, 0.0846, 0.6127, 0.0309],
    [0.0023, -0.0023, 0.5857, 0.8559],
    [0.0036, -0.0060, 0.6046, 0.4212],
    [0.0015, -0.0081, 0.6471, -0.0000],
    [0.0027, 0.0265, 0.6022, 0.0311],
    [0.0025, 0.0786, 0.5530, 0.0178],
    [0.0009, 0.0069, 0.3389, 0.8301],
    [0.0031, 0.0064, 0.3524, 0.5738],
    [-0.0008, 0.0037, 0.4053, 0.2623],
    [-0.0008, 0.0139, 0.4442, -0.0209],
    [0.0004, 0.0627, 0.4346, 0.0231],
    [0.0012, 0.0179, 0.1293, 0.8000],
    [0.0028, 0.0135, 0.1431, 0.6370],
    [0.0014, 0.0106, 0.1670, 0.3963],
    [-0.0002, 0.0080, 0.1958, 0.1086],
    [0.0011, 0.0287, 0.2266, -0.0077],
    [0.0004, 0.0137, -0.0071, 0.8397],
    [0.0007, 0.0144, -0.0072, 0.7003],
    [0.0011, 0.0160, -0.0009, 0.4665],
    [0.0015, 0.0102, 0.0087, 0.2624],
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
        assert!(k[0] > 0.5 && k[1..].iter().all(|&v| v > 0.1), "{k:?}");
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

    /// The fitted inks of the pure colors, as the route puts them out (after
    /// the ML 720×1080 curves).
    #[test]
    fn primaries_match_the_equipment_route() {
        let near = |c: [u8; 3], want: [f32; 4]| {
            let got = ink(c);
            for (g, w) in got.iter().zip(want) {
                assert!((g - w).abs() < 0.07, "{c:?}: {got:?} vs {want:?}");
            }
        };
        near([0, 255, 255], [0.00, 0.22, 0.00, 0.08]); // cyan
        near([255, 0, 255], [0.00, 0.05, 0.53, 0.01]); // magenta
        near([255, 255, 0], [0.00, 0.01, 0.00, 0.81]); // yellow
        near([255, 0, 0], [0.00, 0.00, 0.78, 0.71]); // red
        near([0, 0, 255], [0.00, 0.63, 0.28, 0.00]); // blue
        near([128, 128, 128], [0.05, 0.22, 0.20, 0.21]); // mid gray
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

    /// The model against the route, both printed through the equipment
    /// profile. Needs the owner's files, never in the repo:
    /// `OPENDTF_EQUIPMENT=…/v720x1080-DTF-4C_mt.icm OPENDTF_CAL_PMM=…ML720x1080…pmm
    /// cargo test -p opendtf-rip builtin_m1630_original -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs OPENDTF_EQUIPMENT and OPENDTF_CAL_PMM"]
    fn close_to_the_equipment_route() {
        use crate::color::{
            ColorChain, ColorOptions, IccProfile, Intent, PrinterProfile, SourceProfile,
        };
        use std::sync::Arc;
        let e = std::env::var("OPENDTF_EQUIPMENT").expect("OPENDTF_EQUIPMENT");
        let p = std::env::var("OPENDTF_CAL_PMM").expect("OPENDTF_CAL_PMM");
        let cal = PrinterProfile::load(p.as_ref()).unwrap().calibration;
        let printer = Arc::new(
            PrinterProfile::from_parts(IccProfile::load(e.as_ref()).unwrap(), cal).unwrap(),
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
