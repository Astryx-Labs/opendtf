//! Cost and time estimates: ink per channel (counted drops × drop volume),
//! film (length × width), print time (passes) and the price of a print from
//! the user's ink and film prices.
//!
//! Two sources, the same model:
//! * the print plan: drops counted exactly in the composed sheet job while it
//!   is prepared ([`Drops::count`]);
//! * the status bar: the item previews (each knows its drop density from the
//!   real job encoder at preview resolution), scaled to the device grid.

use std::path::{Path, PathBuf};

use opendtf_protocol::job::JobHeader;
#[cfg(test)]
use opendtf_protocol::weave::PrintDirection;
use opendtf_protocol::weave::{WeaveParams, WhiteVolume};
use serde::{Deserialize, Serialize};

use crate::print::SETUP_SECS;

/// The smallest XP600 drop, picoliters (on-wire value 1: three drop sizes
/// only, Colorbox's SML weights 1/3 of the large).
pub const TINY_PL: f64 = 2.5;
/// Small XP600 drop, picoliters (on-wire value 2).
pub const SMALL_PL: f64 = 5.0;
/// Large XP600 drop, picoliters (on-wire value 3).
pub const LARGE_PL: f64 = 7.5;
/// Channels in job order.
pub const INKS: [&str; 5] = ["K", "C", "M", "Y", "W"];
/// The head has two white rows (Wa, Wb); each prints every white pixel.
pub const WHITE_HEAD_ROWS: f64 = 2.0;
/// Prices file name, next to the app settings.
const PRICES_FILE: &str = "prices.json";

/// Drops per channel (K C M Y W) in a job, by size.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Drops {
    pub tiny: [u64; 5],
    pub small: [u64; 5],
    pub large: [u64; 5],
}

/// For each byte of 2-bit pixels: (tiny, small, large drops) in it.
const fn lut() -> [(u8, u8, u8); 256] {
    let mut t = [(0u8, 0u8, 0u8); 256];
    let mut b = 0;
    while b < 256 {
        let mut k = 0;
        while k < 4 {
            match (b >> (k * 2)) & 3 {
                1 => t[b].0 += 1,
                2 => t[b].1 += 1,
                3 => t[b].2 += 1,
                _ => {}
            }
            k += 1;
        }
        b += 1;
    }
    t
}
static LUT: [(u8, u8, u8); 256] = lut();

impl Drops {
    /// Count the drops of a layer-A job (`header` + its row data). Linear in
    /// the job size, a byte at a time through a table: ≈ 0.1 s per 100 MB.
    pub fn count(header: &JobHeader, data: &[u8]) -> Self {
        let mut d = Drops::default();
        let rb = header.row_bytes as usize;
        let ch = header.channels.min(5) as usize;
        if rb == 0 {
            return d;
        }
        for (i, row) in data.chunks_exact(rb).enumerate() {
            let c = i % header.channels.max(1) as usize;
            if c >= ch || row.iter().all(|&b| b == 0) {
                continue;
            }
            let (mut t, mut s, mut l) = (0u64, 0u64, 0u64);
            for &b in row {
                let (x, a, z) = LUT[b as usize];
                t += x as u64;
                s += a as u64;
                l += z as u64;
            }
            d.tiny[c] += t;
            d.small[c] += s;
            d.large[c] += l;
        }
        d
    }

    /// Picoliters per channel in the job itself (before the weave repeats white).
    pub fn pl(&self) -> [f64; 5] {
        std::array::from_fn(|c| {
            self.tiny[c] as f64 * TINY_PL
                + self.small[c] as f64 * SMALL_PL
                + self.large[c] as f64 * LARGE_PL
        })
    }
}

/// Ink actually fired per channel, ml, for job picoliters `pl`: color once,
/// white once per white head row and again in double white.
pub fn fired_ml(pl: [f64; 5], volume: WhiteVolume) -> [f64; 5] {
    let mut ml = pl.map(|p| p * 1e-9);
    ml[4] *= WHITE_HEAD_ROWS * volume.white_prints() as f64;
    ml
}

/// What a print uses and how long it takes.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Estimate {
    /// Ink per channel K C M Y W, ml.
    pub ink_ml: [f64; 5],
    /// Film advanced, mm.
    pub film_mm: f64,
    /// Film width (the media), mm.
    pub film_width_mm: f64,
    pub passes: usize,
    pub secs: f64,
}

impl Estimate {
    /// From a prepared plan (exact drop counts and passes).
    pub fn from_plan(plan: &crate::print::Plan, film_width_mm: f32) -> Self {
        Estimate {
            ink_ml: fired_ml(plan.drops.pl(), plan.white_volume),
            film_mm: plan.film_mm,
            film_width_mm: film_width_mm as f64,
            passes: plan.passes,
            secs: plan.est_secs,
        }
    }

    pub fn ink_total_ml(&self) -> f64 {
        self.ink_ml.iter().sum()
    }

    /// Film area, m².
    pub fn film_m2(&self) -> f64 {
        self.film_mm * self.film_width_mm * 1e-6
    }

    pub fn cost(&self, p: &Prices) -> Cost {
        let ink = (0..5)
            .map(|c| self.ink_ml[c] / 1000.0 * p.ink_per_l(c))
            .sum();
        let film = self.film_mm / 1000.0 * p.film_per_m;
        Cost {
            ink,
            film,
            total: ink + film,
        }
    }
}

/// Passes of the 8-pass weave for an inked span of `print_mm` along the film
/// (≈: gaps with no ink are skipped by the real weave).
pub fn passes_for(print_mm: f64, weave: impl Into<WeaveParams>) -> usize {
    let w = weave.into();
    if print_mm <= 0.0 {
        return 0;
    }
    let rows =
        print_mm / 25.4 * w.mode.dpi_y as f64 + crate::print::white_shift_rows(w.mode) as f64;
    ((rows + w.lead() as f64) / w.step_rows() as f64).ceil() as usize
}

/// Seconds for `passes` with a weave's direction and speed, plus the
/// set-up around them.
pub fn secs_for_weave(passes: usize, weave: WeaveParams) -> f64 {
    if passes == 0 {
        0.0
    } else {
        passes as f64 * crate::print::secs_per_pass_at(weave.direction, weave.speed) + SETUP_SECS
    }
}

/// Seconds for `passes` passes plus the set-up around them, at High.
/// Unidirectional takes ≈ 1.75× per pass.
#[cfg(test)]
pub fn secs_for_dir(passes: usize, direction: PrintDirection) -> f64 {
    if passes == 0 {
        0.0
    } else {
        passes as f64 * crate::print::secs_per_pass(direction) + SETUP_SECS
    }
}

/// Film advanced for `passes` passes, mm (the weave feeds one step a pass).
pub fn film_for(passes: usize, weave: impl Into<WeaveParams>) -> f64 {
    let w = weave.into();
    passes as f64 * w.step_rows() as f64 / w.mode.dpi_y as f64 * 25.4
}

/// Money spent on a print.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Cost {
    pub ink: f64,
    pub film: f64,
    pub total: f64,
}

/// The user's prices (Preferences): ink per liter (one price for every ink,
/// or one per channel) and film per meter of roll.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prices {
    /// Currency symbol shown before amounts.
    pub currency: String,
    /// Price each channel separately (else `ink_per_l` for all).
    pub per_channel: bool,
    /// One price per liter for every ink.
    pub ink_per_l: f64,
    /// Per liter, K C M Y W.
    pub channel_per_l: [f64; 5],
    /// Film per meter of roll.
    pub film_per_m: f64,
}

impl Default for Prices {
    fn default() -> Self {
        Self {
            currency: "$".into(),
            per_channel: false,
            ink_per_l: 60.0,
            channel_per_l: [60.0, 60.0, 60.0, 60.0, 80.0],
            film_per_m: 1.0,
        }
    }
}

impl Prices {
    /// Price per liter of channel `c` (0..5 = K C M Y W).
    pub fn ink_per_l(&self, c: usize) -> f64 {
        if self.per_channel {
            self.channel_per_l[c.min(4)]
        } else {
            self.ink_per_l
        }
    }

    /// `$1.23`, or `$0.004` for amounts under a cent.
    pub fn money(&self, v: f64) -> String {
        if v > 0.0 && v < 0.01 {
            format!("{}{v:.3}", self.currency)
        } else {
            format!("{}{v:.2}", self.currency)
        }
    }

    pub fn path(dir: &Path) -> PathBuf {
        dir.join(PRICES_FILE)
    }

    pub fn load(dir: &Path) -> Self {
        std::fs::read_to_string(Self::path(dir))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, dir: &Path) -> Result<(), String> {
        let t = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        crate::project::write_atomic(&Self::path(dir), t.as_bytes())
    }
}

/// The cost popover's fields: ink (one price), K C M Y W, film per meter.
pub fn price_fields(p: &Prices) -> [rune_kit::NumberFieldState; 7] {
    let v = [
        p.ink_per_l,
        p.channel_per_l[0],
        p.channel_per_l[1],
        p.channel_per_l[2],
        p.channel_per_l[3],
        p.channel_per_l[4],
        p.film_per_m,
    ];
    v.map(|x| rune_kit::NumberFieldState::new(Some(x)))
}

impl crate::State {
    /// A price field was committed (0 ink, 1..=5 K C M Y W, 6 film).
    pub fn commit_price(&mut self, i: usize, v: Option<f64>) {
        if let Some(v) = v.filter(|v| v.is_finite() && *v >= 0.0) {
            match i {
                0 => self.prices.ink_per_l = v,
                1..=5 => self.prices.channel_per_l[i - 1] = v,
                _ => self.prices.film_per_m = v,
            }
            self.save_prices();
        }
        self.price_fields = price_fields(&self.prices);
    }

    pub fn save_prices(&mut self) {
        if let Some(dir) = self.project.dir.clone()
            && let Err(e) = self.prices.save(&dir)
        {
            self.message = Some(format!("Couldn't save prices: {e}"));
        }
    }

    /// What the sheet as placed will use, from the item previews (items
    /// still rendering count as nothing yet). The print dialog's plan counts
    /// the real job instead.
    pub fn sheet_estimate(&self) -> Estimate {
        let weave = self.print.weave().with_mode(self.print_mode());
        let volume = weave.white;
        let mut pl = [0f64; 5];
        for it in &self.items {
            let Some(p) = &it.preview else { continue };
            let dev_px = (it.w_mm as f64 / 25.4 * 720.0)
                * (it.h_mm() as f64 / 25.4 * weave.mode.dpi_y as f64);
            for (c, v) in pl.iter_mut().enumerate() {
                *v += p.ink.pl_per_px[c] as f64 * dev_px;
            }
        }
        let (top, bottom) = self.items.iter().fold((f32::MAX, 0f32), |(t, b), it| {
            (t.min(it.y_mm), b.max(it.y_mm + it.h_mm()))
        });
        let span = if self.items.is_empty() {
            0.0
        } else {
            (bottom - top) as f64
        };
        let passes = passes_for(span, weave);
        let cut = self.auto_cut() && passes > 0;
        Estimate {
            ink_ml: fired_ml(pl, volume),
            film_mm: film_for(passes, weave)
                + if cut {
                    opendtf_usb::cutter::CUT_NET_MM
                } else {
                    0.0
                },
            film_width_mm: self.roll_mm as f64,
            passes,
            secs: secs_for_weave(passes, weave)
                + if cut {
                    opendtf_usb::cutter::CUT_SECS
                } else {
                    0.0
                },
        }
    }
}

/// "12 min 05 s" / "45 s".
pub fn fmt_secs(secs: f64) -> String {
    let s = secs.round() as u64;
    if s >= 60 {
        format!("{} min {:02} s", s / 60, s % 60)
    } else {
        format!("{s} s")
    }
}

/// "0.42 ml" (two decimals under 10 ml).
pub fn fmt_ml(ml: f64) -> String {
    if ml < 10.0 {
        format!("{ml:.2} ml")
    } else {
        format!("{ml:.1} ml")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::print::SECS_PER_PASS;

    fn secs_for_bi(passes: usize) -> f64 {
        secs_for_dir(passes, PrintDirection::Bidirectional)
    }

    /// A synthetic layer-A job: `w` px wide, `rows` rows, 5 channels, with
    /// `f(channel, x, y)` the 2-bit wire value of each pixel.
    fn job(w: u32, rows: u32, f: impl Fn(u32, u32, u32) -> u8) -> (JobHeader, Vec<u8>) {
        let row_bytes = (w * 2).div_ceil(8).div_ceil(4) * 4;
        let mut data = vec![0u8; (row_bytes * rows * 5) as usize];
        for y in 0..rows {
            for c in 0..5 {
                let base = ((y * 5 + c) * row_bytes) as usize;
                for x in 0..w {
                    let v = f(c, x, y) & 3;
                    let bit = x as usize * 2;
                    data[base + bit / 8] |= v << (6 - bit % 8);
                }
            }
        }
        let header = JobHeader {
            dpi_x: 720,
            dpi_y: 1440,
            row_bytes,
            rows,
            width_px: w,
            width_m: 0.0,
            channels: 5,
            bits: 2,
            passes: 8,
            vsd: 2,
        };
        (header, data)
    }

    #[test]
    fn drops_are_counted_by_size_per_channel() {
        // 10 × 4 px: K all large, C every other pixel small, M nothing,
        // Y one large drop, W all small. Value 1 is the 2.5 pl drop (three
        // drop sizes).
        let (h, data) = job(10, 4, |c, x, y| match c {
            0 => 3,
            1 => {
                if x % 2 == 0 {
                    2
                } else {
                    1
                }
            }
            3 => (x == 3 && y == 2) as u8 * 3,
            4 => 2,
            _ => 0,
        });
        let d = Drops::count(&h, &data);
        assert_eq!(d.large, [40, 0, 0, 1, 0]);
        assert_eq!(d.small, [0, 20, 0, 0, 40]);
        assert_eq!(d.tiny, [0, 20, 0, 0, 0]);
        let pl = d.pl();
        assert_eq!(pl, [300.0, 150.0, 0.0, 7.5, 200.0]);
        // White fires once per white head row; double white twice more.
        let n = fired_ml(pl, WhiteVolume::Normal);
        assert!((n[0] - 300e-9).abs() < 1e-15);
        assert!((n[4] - 400e-9).abs() < 1e-15);
        let dbl = fired_ml(pl, WhiteVolume::Double);
        assert!((dbl[4] - 800e-9).abs() < 1e-15);
        assert_eq!(dbl[1], n[1], "color is unchanged by double white");
    }

    #[test]
    fn a_solid_square_inch_of_large_black_is_7_78_microliters() {
        // 1 in² at 720 × 1440 dpi = 1 036 800 large drops × 7.5 pl.
        let (h, data) = job(720, 1440, |c, _, _| if c == 0 { 3 } else { 0 });
        let d = Drops::count(&h, &data);
        assert_eq!(d.large[0], 1_036_800);
        let ml = fired_ml(d.pl(), WhiteVolume::Normal);
        assert!((ml[0] - 0.007_776).abs() < 1e-9, "{}", ml[0]);
        // Three drop sizes: value 1 is the 2.5 pl drop, counted too.
        let (h3, data3) = job(720, 1440, |c, _, _| if c == 0 { 1 } else { 0 });
        let t = Drops::count(&h3, &data3);
        assert_eq!((t.tiny[0], t.small[0], t.large[0]), (1_036_800, 0, 0));
        assert!((t.pl()[0] - 1_036_800.0 * TINY_PL).abs() < 1e-6);
    }

    #[test]
    fn cost_math() {
        let e = Estimate {
            ink_ml: [1.0, 2.0, 3.0, 4.0, 10.0],
            film_mm: 500.0,
            film_width_mm: 330.0,
            passes: 100,
            secs: secs_for_bi(100),
        };
        assert!((e.ink_total_ml() - 20.0).abs() < 1e-12);
        assert!((e.film_m2() - 0.165).abs() < 1e-12);
        let mut p = Prices {
            ink_per_l: 50.0,
            film_per_m: 2.0,
            ..Prices::default()
        };
        // 20 ml at $50/L = $1, 0.5 m at $2/m = $1.
        let c = e.cost(&p);
        assert!((c.ink - 1.0).abs() < 1e-12 && (c.film - 1.0).abs() < 1e-12);
        assert!((c.total - 2.0).abs() < 1e-12);
        // Per channel: white at $100/L, the rest at $50/L.
        p.per_channel = true;
        p.channel_per_l = [50.0, 50.0, 50.0, 50.0, 100.0];
        let c = e.cost(&p);
        assert!((c.ink - (10.0 * 0.05 + 10.0 * 0.1)).abs() < 1e-12);
        assert_eq!(p.money(1.234), "$1.23");
        assert_eq!(p.money(0.0042), "$0.004");
        assert_eq!(secs_for_bi(100), 100.0 * SECS_PER_PASS + SETUP_SECS);
        assert_eq!(secs_for_bi(0), 0.0);
        assert_eq!(fmt_secs(125.0), "2 min 05 s");
    }

    #[test]
    fn pass_estimate_tracks_the_weave() {
        // Normal: 40 rows a pass; 1 in = 1440 rows (+ shift + lead).
        let n = passes_for(25.4, WhiteVolume::Normal);
        assert_eq!(n, (1440 + 12 + 1404usize).div_ceil(40));
        assert!(passes_for(25.4, WhiteVolume::Double) > 2 * n);
        assert_eq!(passes_for(0.0, WhiteVolume::Normal), 0);
        assert!((film_for(40, WhiteVolume::Normal) - 40.0 * 40.0 / 1440.0 * 25.4).abs() < 1e-9);
        // Feather Fine: the double-white step with normal white.
        use opendtf_protocol::weave::WeaveStep;
        let fine = WeaveParams::new(
            WeaveStep::Fine,
            WhiteVolume::Normal,
            PrintDirection::Bidirectional,
        );
        assert_eq!(
            passes_for(25.4, fine),
            passes_for(25.4, WhiteVolume::Double)
        );
        assert!((film_for(40, fine) - 40.0 * 16.0 / 1440.0 * 25.4).abs() < 1e-9);
        // Unidirectional: same passes, 1.75× the time per pass.
        assert!(
            (secs_for_dir(100, PrintDirection::Unidirectional)
                - SETUP_SECS
                - 1.75 * (secs_for_bi(100) - SETUP_SECS))
                .abs()
                < 1e-9
        );
        // Fine ink is unchanged (each pixel still printed once).
        let pl = [1.0e6; 5];
        assert_eq!(fired_ml(pl, fine.white), fired_ml(pl, WhiteVolume::Normal));
    }

    #[test]
    fn the_plan_counts_the_job_and_the_previews_agree() {
        // A 20 × 20 mm solid red square: drops counted in the prepared job.
        let mut s = crate::State::default();
        s.items.push(crate::Item::new(
            "red",
            image::RgbaImage::from_pixel(200, 200, image::Rgba([220, 20, 30, 255])),
            20.0,
        ));
        crate::scenes::render_all_now(&mut s);
        let prep = crate::print::prepare_with(
            &s.sheet_items(),
            s.roll_mm,
            true,
            105.0,
            WhiteVolume::Normal,
            13_600,
        )
        .unwrap();
        let exact = Estimate::from_plan(&prep.plan, s.roll_mm);
        assert!(exact.ink_ml[2] > 0.0 && exact.ink_ml[4] > 0.0, "{exact:?}");
        assert_eq!(exact.passes, prep.plan.passes);
        // White can't exceed full large drops on both white rows over 400 mm².
        let full = 20.0 / 25.4 * 720.0 * (20.0 / 25.4 * 1440.0) * LARGE_PL * 1e-9 * 2.0;
        assert!(
            exact.ink_ml[4] <= full * 1.01,
            "{} vs {full}",
            exact.ink_ml[4]
        );
        // The status bar's preview-based estimate is close to the real count.
        let approx = s.sheet_estimate();
        for c in [2, 3, 4] {
            let (a, e) = (approx.ink_ml[c], exact.ink_ml[c]);
            assert!(
                (a - e).abs() <= 0.15 * e,
                "channel {c}: preview {a} vs job {e}"
            );
        }
        assert!((approx.passes as f64 - exact.passes as f64).abs() <= 3.0);
    }

    #[test]
    fn prices_round_trip_on_disk() {
        let dir = crate::project::tests::temp_dir("prices");
        let p = Prices {
            currency: "€".into(),
            per_channel: true,
            ink_per_l: 42.0,
            channel_per_l: [1.0, 2.0, 3.0, 4.0, 5.0],
            film_per_m: 0.8,
        };
        p.save(&dir).unwrap();
        assert_eq!(Prices::load(&dir), p);
        // Missing or broken files fall back to the defaults.
        std::fs::write(Prices::path(&dir), "{ nope").unwrap();
        assert_eq!(Prices::load(&dir), Prices::default());
    }
}
