//! The built-in color conversion for the M1630 Pro printing 720 × 1080 with
//! three drop sizes (Colorbox's SML: the 2.5 pl drop added on K C M Y).
//!
//! The same kind of compact model as the Pro's others
//! ([`crate::builtin_m1630`]), fitted the same way to the Pro's SML
//! 720×1080 route: sRGB → ISO Coated v2 (ECI), Perceptual → that package's
//! device link → its calibration curves → its 210 % total ink limit. The
//! owner sampled it from their own files at run time. Only the fitted
//! numbers below are kept; no vendor file is shipped or embedded
//! (`tools/color/BUILTIN_PROFILE.md`).
//!
//! Against that route, on a check grid it wasn't fitted on: mean ΔE2000
//! 1.2, 95th percentile 2.7, max 4.9 (through the package's printer
//! profile). The white node is exactly zero, so paper white prints no ink.

use crate::builtin_m1630::{Model, N};
use crate::separation::Cmyk;
use image::RgbaImage;

/// sRGB levels of the lattice nodes on each axis (the 1440 model's).
pub const KNOTS: [f32; N] = [0.0, 0.2, 0.4, 0.65, 1.0];

/// The lattice holds each ink to the power 1 / OUT_POWER.
pub const OUT_POWER: f32 = 1.25;

/// Per-ink maximum, K C M Y: the route's largest K is 0.56.
pub const MAX_INK: [f32; 4] = [0.56, 1.0, 1.0, 1.0];

/// Total ink limit: the SML 720×1080 calibration's (210 %).
pub const TOTAL_LIMIT: f32 = 2.1;

/// Inks K C M Y (to the power 1 / [`OUT_POWER`]) at the lattice nodes, index
/// `(r · N + g) · N + b` over [`KNOTS`].
// Fitted numbers; one may happen to look like a math constant.
#[allow(clippy::approx_constant)]
#[rustfmt::skip]
pub const LATTICE: [[f32; 4]; N * N * N] = [
    [0.5767, 0.4911, 0.3875, 0.4642],
    [0.1995, 0.8495, 0.6906, 0.0675],
    [0.0185, 0.8415, 0.8471, 0.0117],
    [0.0001, 0.8247, 0.5969, 0.0056],
    [0.0010, 0.6729, 0.4286, 0.0049],
    [0.2803, 0.4963, 0.1033, 1.0907],
    [0.2252, 0.6715, 0.1752, 0.4249],
    [0.0808, 0.8421, 0.3445, 0.1473],
    [-0.0046, 0.7849, 0.4856, -0.0054],
    [0.0021, 0.6801, 0.4689, 0.0038],
    [0.1403, 0.4556, 0.1246, 1.0940],
    [0.1348, 0.5452, 0.0863, 0.8792],
    [0.0802, 0.5477, 0.1673, 0.3447],
    [-0.0020, 0.6550, 0.2124, 0.0492],
    [0.0017, 0.5718, 0.3514, 0.0196],
    [0.0013, 0.4373, 0.0205, 0.8842],
    [-0.0022, 0.4608, 0.0179, 0.7995],
    [0.0023, 0.4922, 0.0250, 0.5923],
    [-0.0024, 0.5046, 0.0019, 0.2486],
    [0.0005, 0.4636, 0.0609, -0.0251],
    [-0.0006, 0.3341, 0.0042, 0.5617],
    [0.0005, 0.3303, 0.0047, 0.5006],
    [0.0001, 0.3160, 0.0015, 0.4304],
    [0.0001, 0.3018, 0.0156, 0.3523],
    [0.0005, 0.2691, 0.0011, 0.1606],
    [0.3363, 0.1393, 1.0096, 0.4537],
    [0.1637, 0.4854, 1.0688, 0.0548],
    [0.0037, 0.5702, 1.0029, 0.0086],
    [0.0013, 0.8222, 0.6782, 0.0020],
    [0.0003, 0.6612, 0.4404, 0.0034],
    [0.2763, 0.2558, 0.2174, 1.1274],
    [0.1876, 0.3619, 0.3593, 0.3647],
    [0.0723, 0.5741, 0.5088, 0.0934],
    [-0.0080, 0.7666, 0.5636, -0.0078],
    [0.0026, 0.6779, 0.4910, 0.0043],
    [0.1418, 0.3684, 0.1519, 1.0382],
    [0.1453, 0.4087, 0.1312, 0.7555],
    [0.0954, 0.4390, 0.2023, 0.3111],
    [-0.0028, 0.5288, 0.2690, 0.0420],
    [0.0033, 0.5395, 0.3499, 0.0147],
    [0.0022, 0.4075, 0.0317, 0.8975],
    [-0.0011, 0.4221, 0.0346, 0.7672],
    [0.0067, 0.4455, 0.0349, 0.5646],
    [-0.0031, 0.4691, 0.0219, 0.2418],
    [0.0010, 0.4427, 0.0809, -0.0307],
    [-0.0002, 0.3229, 0.0020, 0.5373],
    [0.0008, 0.3202, -0.0009, 0.4909],
    [-0.0006, 0.3045, -0.0020, 0.4168],
    [0.0002, 0.2959, 0.0129, 0.3592],
    [0.0008, 0.2645, -0.0055, 0.1511],
    [0.2683, 0.0655, 1.0440, 0.6337],
    [0.1105, 0.2572, 1.0603, 0.1469],
    [0.0198, 0.3491, 1.0772, 0.0656],
    [-0.0013, 0.4624, 0.7643, -0.0046],
    [-0.0005, 0.6605, 0.5905, -0.0001],
    [0.2318, 0.1211, 0.3894, 1.1740],
    [0.1859, 0.1725, 0.6236, 0.4285],
    [0.0446, 0.3556, 0.7167, 0.1032],
    [-0.0063, 0.4630, 0.6011, -0.0087],
    [0.0017, 0.6685, 0.5893, 0.0022],
    [0.1322, 0.2221, 0.2233, 1.0559],
    [0.1288, 0.2322, 0.2235, 0.7463],
    [0.0755, 0.2903, 0.2912, 0.2796],
    [0.0018, 0.3840, 0.3664, 0.0396],
    [0.0019, 0.4329, 0.3811, 0.0180],
    [0.0091, 0.3181, 0.0618, 0.9474],
    [0.0065, 0.3218, 0.0625, 0.7486],
    [0.0098, 0.3141, 0.0688, 0.4859],
    [0.0015, 0.3604, 0.0759, 0.2133],
    [-0.0001, 0.3767, 0.1336, -0.0431],
    [-0.0014, 0.2815, -0.0005, 0.5205],
    [-0.0013, 0.2824, -0.0056, 0.4888],
    [-0.0018, 0.2759, -0.0061, 0.4145],
    [-0.0007, 0.2632, 0.0073, 0.3512],
    [0.0005, 0.2511, -0.0167, 0.1356],
    [0.1365, 0.0412, 1.0031, 0.7498],
    [0.0433, 0.1397, 1.0084, 0.2250],
    [0.0024, 0.1600, 0.9880, 0.0200],
    [-0.0015, 0.1876, 0.8736, -0.0024],
    [0.0004, 0.3459, 0.6282, 0.0003],
    [0.1404, 0.0521, 0.6043, 1.1457],
    [0.0899, 0.0902, 0.8504, 0.4697],
    [-0.0099, 0.1647, 0.8322, 0.0516],
    [-0.0026, 0.1943, 0.7120, -0.0131],
    [0.0013, 0.3306, 0.5385, 0.0037],
    [0.0650, 0.1420, 0.3217, 1.0398],
    [0.0677, 0.1241, 0.3440, 0.6810],
    [0.0297, 0.1622, 0.3864, 0.2622],
    [-0.0035, 0.2010, 0.4494, 0.0338],
    [0.0014, 0.3128, 0.4044, 0.0131],
    [0.0047, 0.1602, 0.1107, 1.0433],
    [0.0021, 0.1612, 0.1246, 0.8019],
    [0.0047, 0.1587, 0.1383, 0.4480],
    [0.0015, 0.1844, 0.1757, 0.1756],
    [-0.0004, 0.2547, 0.2230, -0.0302],
    [-0.0021, 0.2015, -0.0078, 0.5859],
    [-0.0022, 0.1981, -0.0167, 0.5501],
    [-0.0019, 0.1924, -0.0145, 0.4535],
    [-0.0010, 0.1830, -0.0115, 0.3153],
    [-0.0002, 0.1866, -0.0296, 0.0974],
    [0.0012, 0.0089, 0.9768, 0.5123],
    [-0.0095, 0.0030, 0.9831, 0.2623],
    [-0.0049, 0.0226, 0.9113, 0.0267],
    [-0.0000, 0.0487, 0.7384, -0.0040],
    [0.0004, 0.1615, 0.6090, 0.0010],
    [-0.0034, -0.0024, 0.8683, 0.6671],
    [-0.0175, -0.0015, 0.9998, 0.3557],
    [-0.0083, 0.0089, 0.8561, 0.0386],
    [0.0028, 0.0412, 0.6600, -0.0087],
    [0.0000, 0.1512, 0.5748, 0.0032],
    [-0.0046, 0.0079, 0.4620, 0.9597],
    [-0.0032, 0.0051, 0.5306, 0.6351],
    [-0.0061, 0.0247, 0.5764, 0.2532],
    [0.0008, 0.0260, 0.5236, -0.0137],
    [0.0003, 0.1291, 0.4531, 0.0110],
    [-0.0050, 0.0057, 0.1977, 0.9041],
    [-0.0077, 0.0103, 0.2211, 0.7095],
    [-0.0029, 0.0215, 0.2528, 0.3954],
    [-0.0013, 0.0228, 0.3121, 0.1357],
    [0.0006, 0.0929, 0.2880, -0.0238],
    [-0.0001, 0.0367, -0.0162, 0.7115],
    [0.0011, 0.0394, -0.0228, 0.6507],
    [0.0006, 0.0341, -0.0172, 0.5074],
    [-0.0003, 0.0346, -0.0146, 0.3202],
    [0.0000, 0.0000, 0.0000, 0.0000],
];

/// The M1630 Pro's 720 × 1080 three-drop model.
pub static PRO_SML_1080: Model = Model::new(KNOTS, OUT_POWER, MAX_INK, TOTAL_LIMIT, &LATTICE);

/// Raw inks K C M Y (0..=1) for one 8-bit sRGB color.
pub fn ink(rgb: [u8; 3]) -> [f32; 4] {
    PRO_SML_1080.ink(rgb)
}

/// Separate an RGBA image (8-bit sRGB) into K C M Y planes. Fully
/// transparent pixels get no ink.
pub fn separate(img: &RgbaImage) -> Cmyk {
    PRO_SML_1080.separate(img)
}

/// [`separate`] for RGBA pixels `src` into the matching K C M Y bytes.
pub(crate) fn separate_rows(src: &[u8], out: [&mut [u8]; 4]) {
    PRO_SML_1080.separate_rows(src, out)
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
    fn differs_from_the_two_drop_model() {
        assert_ne!(
            checksum(&separate(&sweep())),
            checksum(&crate::builtin_m1630_pro1080::separate(&sweep()))
        );
    }

    /// The model against the SML 720×1080 package route. Needs the owner's
    /// files, never in the repo: `OPENDTF_PMM=…SML720x1080…pmm
    /// OPENDTF_REFERENCE=…/ISOcoated_v2_eci.icc cargo test -p opendtf-rip
    /// builtin_m1630_pro_sml1080 -- --ignored --nocapture`.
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
