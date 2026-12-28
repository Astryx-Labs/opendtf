//! The built-in color conversion for the M1630 Pro printing at 720 × 1080:
//! color out of the box, with no profile package loaded.
//!
//! The same kind of compact model as the Pro's 720 × 1440 one
//! ([`crate::builtin_m1630`]), fitted the same way to the Pro's ML 720×1080
//! route: sRGB → ISO Coated v2 (ECI), Perceptual → that package's device
//! link → its calibration curves → its 200 % total ink limit. The owner
//! sampled it from their own files at run time. Only the fitted numbers
//! below are kept; no vendor file is shipped or embedded
//! (`tools/color/BUILTIN_PROFILE.md`).
//!
//! Against that route, on a check grid it wasn't fitted on: mean ΔE2000
//! 1.2, 95th percentile 2.6, max 4.8 (through the package's printer
//! profile). The white node is exactly zero, so paper white prints no ink.

use crate::builtin_m1630::{Model, N};
use crate::separation::Cmyk;
use image::RgbaImage;

/// sRGB levels of the lattice nodes on each axis (the 1440 model's).
pub const KNOTS: [f32; N] = [0.0, 0.2, 0.4, 0.65, 1.0];

/// The lattice holds each ink to the power 1 / OUT_POWER.
pub const OUT_POWER: f32 = 1.25;

/// Per-ink maximum, K C M Y: the route's largest K is 0.731.
pub const MAX_INK: [f32; 4] = [0.731, 1.0, 1.0, 1.0];

/// Total ink limit: the ML 720×1080 calibration's (200 %).
pub const TOTAL_LIMIT: f32 = 2.0;

/// Inks K C M Y (to the power 1 / [`OUT_POWER`]) at the lattice nodes, index
/// `(r · N + g) · N + b` over [`KNOTS`].
// Fitted numbers; one may happen to look like a math constant.
#[allow(clippy::approx_constant)]
#[rustfmt::skip]
pub const LATTICE: [[f32; 4]; N * N * N] = [
    [0.7160, 0.4122, 0.2744, 0.5172],
    [0.3115, 0.8641, 0.7739, -0.0063],
    [0.0044, 0.7796, 0.9216, 0.0062],
    [0.0039, 0.7305, 0.6071, 0.0016],
    [-0.0020, 0.7130, 0.5128, 0.0027],
    [0.3518, 0.5675, 0.0634, 1.1312],
    [0.4113, 0.6818, 0.0238, 0.3912],
    [0.1741, 0.8250, 0.4023, 0.0873],
    [-0.0147, 0.7731, 0.5605, -0.0033],
    [0.0017, 0.7069, 0.5497, -0.0029],
    [0.2411, 0.4536, 0.1126, 0.9528],
    [0.1932, 0.5986, 0.0705, 1.0534],
    [0.2006, 0.5949, 0.1208, 0.3661],
    [-0.0030, 0.6828, 0.2933, 0.0485],
    [0.0018, 0.6152, 0.4191, 0.0241],
    [-0.0052, 0.4581, 0.0228, 0.9975],
    [-0.0079, 0.4809, 0.0145, 0.9580],
    [-0.0055, 0.5120, 0.0334, 0.7529],
    [-0.0075, 0.5456, 0.0102, 0.2770],
    [0.0011, 0.4773, 0.0820, -0.0339],
    [0.0004, 0.3332, 0.0141, 0.6947],
    [0.0019, 0.3265, 0.0208, 0.6162],
    [0.0015, 0.3126, 0.0265, 0.4950],
    [0.0016, 0.3033, 0.0337, 0.3951],
    [0.0014, 0.2888, -0.0100, 0.1613],
    [0.4696, 0.0605, 0.9472, 0.5174],
    [0.3125, 0.4973, 0.9914, -0.0206],
    [0.0320, 0.6265, 0.9712, 0.0301],
    [0.0007, 0.7144, 0.6658, 0.0002],
    [-0.0021, 0.6909, 0.5316, -0.0008],
    [0.4162, 0.1761, 0.0945, 1.1896],
    [0.4825, 0.1962, 0.1650, 0.1730],
    [0.1063, 0.6680, 0.6421, 0.0587],
    [-0.0188, 0.7287, 0.6087, -0.0090],
    [0.0034, 0.6940, 0.5710, -0.0007],
    [0.2416, 0.3865, 0.1231, 0.9524],
    [0.2130, 0.4707, 0.0910, 0.9857],
    [0.2444, 0.4425, 0.1063, 0.2862],
    [-0.0070, 0.5762, 0.3290, 0.0424],
    [0.0045, 0.5914, 0.4143, 0.0173],
    [-0.0045, 0.4248, 0.0373, 1.0055],
    [-0.0099, 0.4448, 0.0398, 0.9486],
    [-0.0031, 0.4615, 0.0574, 0.7141],
    [-0.0095, 0.5009, 0.0439, 0.2669],
    [0.0027, 0.4526, 0.0996, -0.0441],
    [0.0011, 0.3222, 0.0146, 0.6754],
    [0.0032, 0.3151, 0.0144, 0.6086],
    [0.0022, 0.3006, 0.0208, 0.4748],
    [0.0030, 0.2956, 0.0288, 0.4005],
    [0.0020, 0.2864, -0.0217, 0.1522],
    [0.3319, 0.0378, 0.9137, 0.9207],
    [0.3391, 0.1422, 0.8893, 0.0609],
    [0.1186, 0.3608, 0.9050, 0.1684],
    [-0.0079, 0.4950, 0.8087, -0.0086],
    [0.0001, 0.6658, 0.6340, 0.0015],
    [0.3325, 0.0753, 0.3631, 1.1149],
    [0.3463, 0.0564, 0.6593, 0.5038],
    [0.0927, 0.3793, 0.8239, 0.0959],
    [-0.0186, 0.5085, 0.6848, -0.0206],
    [0.0046, 0.6698, 0.6356, 0.0031],
    [0.2862, 0.1746, 0.1292, 0.9497],
    [0.2674, 0.1734, 0.1194, 0.8727],
    [0.2954, 0.1773, 0.1632, 0.1878],
    [-0.0081, 0.4078, 0.3990, 0.0562],
    [0.0056, 0.4845, 0.4292, 0.0149],
    [0.0041, 0.3373, 0.0778, 1.0371],
    [-0.0063, 0.3496, 0.0847, 0.9560],
    [-0.0009, 0.3295, 0.1018, 0.5877],
    [0.0002, 0.3787, 0.0969, 0.2338],
    [0.0022, 0.3692, 0.1480, -0.0566],
    [0.0001, 0.2833, 0.0195, 0.6617],
    [0.0027, 0.2752, 0.0157, 0.5885],
    [0.0029, 0.2684, 0.0225, 0.4616],
    [0.0017, 0.2729, 0.0263, 0.3928],
    [0.0011, 0.2737, -0.0353, 0.1333],
    [0.1681, 0.0191, 0.8841, 0.8789],
    [0.1080, 0.1253, 0.8656, 0.3650],
    [0.0168, 0.1829, 0.9109, 0.1011],
    [-0.0064, 0.2133, 0.9168, 0.0029],
    [0.0016, 0.3863, 0.6924, -0.0023],
    [0.1823, 0.0462, 0.6301, 1.0848],
    [0.1411, 0.0581, 0.9033, 0.6833],
    [0.0136, 0.1804, 0.8872, 0.0701],
    [-0.0130, 0.2225, 0.7751, -0.0168],
    [0.0048, 0.3717, 0.6046, 0.0036],
    [0.1131, 0.1368, 0.3205, 0.9907],
    [0.1053, 0.1065, 0.3741, 0.9067],
    [0.1049, 0.1285, 0.4033, 0.2935],
    [-0.0127, 0.2269, 0.4851, 0.0421],
    [0.0060, 0.3303, 0.4219, 0.0091],
    [0.0074, 0.1877, 0.1176, 1.0688],
    [0.0107, 0.1894, 0.1283, 0.9717],
    [0.0154, 0.1788, 0.1441, 0.5283],
    [0.0120, 0.2017, 0.1792, 0.1810],
    [-0.0010, 0.2650, 0.2312, -0.0445],
    [-0.0025, 0.2208, 0.0313, 0.6739],
    [-0.0029, 0.2155, 0.0223, 0.6266],
    [-0.0028, 0.2156, 0.0286, 0.5055],
    [-0.0034, 0.2139, 0.0103, 0.3483],
    [-0.0021, 0.2114, -0.0425, 0.0839],
    [0.0073, 0.0530, 0.8759, 0.6765],
    [-0.0249, 0.0593, 0.8774, 0.4661],
    [-0.0139, 0.0220, 0.9092, 0.0699],
    [-0.0007, 0.0661, 0.7440, -0.0214],
    [0.0015, 0.1811, 0.6625, 0.0022],
    [0.0145, 0.0098, 0.8703, 0.9880],
    [-0.0261, 0.0345, 0.9174, 0.5679],
    [-0.0228, 0.0267, 0.8701, 0.1089],
    [0.0027, 0.0528, 0.6907, -0.0348],
    [0.0019, 0.1670, 0.6177, 0.0100],
    [-0.0218, 0.0651, 0.5128, 0.9724],
    [-0.0247, 0.0480, 0.5876, 0.8340],
    [-0.0261, 0.0633, 0.6002, 0.3582],
    [-0.0037, 0.0360, 0.5518, 0.0135],
    [0.0038, 0.1370, 0.4802, 0.0041],
    [-0.0110, 0.0164, 0.2208, 1.0034],
    [-0.0184, 0.0243, 0.2429, 0.8656],
    [-0.0162, 0.0338, 0.2686, 0.4645],
    [-0.0099, 0.0357, 0.3116, 0.1752],
    [0.0021, 0.0995, 0.2903, -0.0503],
    [0.0003, 0.0291, 0.0078, 0.8417],
    [0.0014, 0.0321, 0.0047, 0.7716],
    [0.0005, 0.0278, 0.0143, 0.5552],
    [-0.0013, 0.0199, 0.0037, 0.3488],
    [0.0000, 0.0000, 0.0000, 0.0000],
];

/// The M1630 Pro's 720 × 1080 model.
pub static PRO_1080: Model = Model::new(KNOTS, OUT_POWER, MAX_INK, TOTAL_LIMIT, &LATTICE);

/// Raw inks K C M Y (0..=1) for one 8-bit sRGB color.
pub fn ink(rgb: [u8; 3]) -> [f32; 4] {
    PRO_1080.ink(rgb)
}

/// Separate an RGBA image (8-bit sRGB) into K C M Y planes. Fully
/// transparent pixels get no ink.
pub fn separate(img: &RgbaImage) -> Cmyk {
    PRO_1080.separate(img)
}

/// [`separate`] for RGBA pixels `src` into the matching K C M Y bytes.
pub(crate) fn separate_rows(src: &[u8], out: [&mut [u8]; 4]) {
    PRO_1080.separate_rows(src, out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builtin_m1630::tests::{accuracy, checksum, sweep};

    #[test]
    fn white_prints_no_ink_and_every_color_keeps_the_limits() {
        assert_eq!(ink([255, 255, 255]), [0.0; 4]);
        let k = ink([0, 0, 0]);
        assert!(k[0] > 0.5, "{k:?}");
        for r in (0..=255u8).step_by(51) {
            for g in (0..=255u8).step_by(51) {
                for b in (0..=255u8).step_by(51) {
                    let v = ink([r, g, b]);
                    assert!(v.iter().sum::<f32>() <= TOTAL_LIMIT + 1e-5, "{v:?}");
                    assert!(v.iter().zip(MAX_INK).all(|(x, m)| *x >= 0.0 && *x <= m));
                }
            }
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

    #[test]
    fn differs_from_the_1440_model() {
        assert_ne!(
            checksum(&separate(&sweep())),
            checksum(&crate::builtin_m1630::separate(&sweep()))
        );
    }

    /// The model against the ML 720×1080 package route. Needs the owner's
    /// files, never in the repo: `OPENDTF_PMM=…ML720x1080…pmm
    /// OPENDTF_REFERENCE=…/ISOcoated_v2_eci.icc cargo test -p opendtf-rip
    /// builtin_m1630_pro1080 -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs OPENDTF_PMM and OPENDTF_REFERENCE"]
    fn close_to_the_package_route() {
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
}
