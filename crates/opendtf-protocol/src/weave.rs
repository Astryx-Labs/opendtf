//! The weave: layer-A job → printed passes, 8 passes at 720 × 1440 dpi or
//! 6 passes at 720 × 1080 ([`crate::mode::PrintMode`]).
//!
//! The geometry below is written for 1440 (P = 8 rows per nozzle pitch).
//! At 1080 the same formulas hold with P = 6: `base(n) = STEP·n + D6[n % 6]`
//! with `D6 = [0, 1, 2, 3, 4, 5]` and STEP 36 (Colorbox's and Wellprint's
//! 216 rows per 6 passes: capture 019 on the Pro, ben-r4 on the original),
//! nozzle q at `6q`, the head-row offsets × 3/4 and `LEAD = 1083 − STEP`.
//!
//! Port of the model in `tools/raster_model.py` (byte-exact against the vendor
//! driver for the pass geometry and buffer layout), with two deliberate
//! differences:
//!
//! * **Feather mask.** The vendor's per-pixel pass assignment is learned from
//!   captures and is not used here. We generate our own (see [`Feather`]).
//! * **No pass cutoff.** The "driver drops passes n ≥ N" rule was a
//!   capture-window artefact (PASS_SPEC §0). Every inked pixel is printed.
//!
//! Geometry (image rows are 1/1440 in, columns 1/720 in), for the weave
//! parameters `v` ([`WeaveParams`]: feather step, white ink volume and print
//! direction; `tools/double_white/DOUBLE_WHITE.md` §4,
//! `tools/capture009/CAPTURE009.md` §1–2):
//!
//! * pass n prints, with nozzle q of head row r, the image row
//!   `y = Y0 − LEAD + base(n) + 8q + VOFF[r]`, where `Y0` is the first inked
//!   row of the job ([`first_ink_row`]), `base(n) = STEP·n + D[n % 8]`,
//!   `STEP` = 40 (feather Standard) or 16 (feather Fine, and always with
//!   double white) and `LEAD = 1444 − STEP`.
//! * color rows use nozzles 90..180, white rows 0..90. Each image row of a
//!   head row is covered by 2–3 (STEP 40) or 5–6 (STEP 16) passes whose
//!   feather weights sum to `91 − STEP` (51 / 75).
//! * every color pixel is printed once; every white pixel once per white head
//!   row (Wa, Wb) in normal and twice, by two different passes, in double.
//! * bidirectional: even n print away from home, odd n toward home;
//!   unidirectional: every pass prints away from home ([`Pass`] does the
//!   column mapping and bit placement). The feeds always follow n.

use crate::job::Job;
use crate::motion::Direction;
use crate::pass::{Drop, HeadRow, Pass};

/// Vertical offset of each head row in 1/1440-in rows: K C M Wa Y Wb.
pub const VOFF: [i64; 6] = [0, 4, 0, -8, 4, -4];
/// Layer-A channel (K C M Y W) printed by each head row.
pub const ROW_CHANNEL: [u32; 6] = [0, 1, 2, 4, 3, 4];
/// Per-pass row stagger of the 8-pass weave.
pub const D: [i64; 8] = [0, 4, 7, 1, 3, 5, 2, 6];
/// Inverse of [`D`]: `DINV[D[j]] = j`.
const DINV: [i64; 8] = [0, 3, 6, 4, 1, 5, 7, 2];
/// Per-pass row stagger of the 6-pass weave at 1080 (its own inverse).
pub const D6: [i64; 6] = [0, 1, 2, 3, 4, 5];
/// Normal-mode lead: image row of nozzle 0 of pass 0 (K) is `Y0 − LEAD`.
/// See [`WhiteVolume::lead`] for the general value.
pub const LEAD: i64 = 1404;
/// Normal-mode feather weight sum ([`WhiteVolume::weight_sum`]).
pub const WEIGHT_SUM: u32 = 51;
/// Period of the feather mask in x (same as the vendor's).
pub const MASK_PERIOD: u32 = 544;
/// Padding added to the right edge X1 (any value works for our own data, as
/// long as 0x4130/0x4134 derive from the same X1; the vendor used 5 and 15).
pub const E: u32 = 15;
/// Film feed scale: 286.65 steps/mm × 25.4 / 1440 = 728091 / 144000 steps/row.
/// The M1630 Pro's feed: steps per 1/1440 in row as a fraction
/// (= the profile's 728091/18000 steps per nozzle, over 8 rows).
pub const FEED_NUM: i64 = 728_091;
pub const FEED_DEN: i64 = 144_000;

/// Feed motor steps per 1/1440 in row for `v`'s printer, with its feed
/// calibration (hundredths of a percent): `(numerator, denominator)`. The
/// M1630 Pro uncalibrated is exactly [`FEED_NUM`] / [`FEED_DEN`].
pub fn feed_ratio(v: WeaveParams) -> (i64, i64) {
    let (n, d) = v.model.feed();
    let (n, d) = (n as i64, d as i64 * v.p());
    match v.feed_adjust {
        0 => (n, d),
        a => (n * (10_000 + a as i64), d * 10_000),
    }
}
/// Most passes that can cover one image row (the 1080 Fine step,
/// ceil(90/12); 6 at 1440 double).
pub const MAX_COVERS: usize = 8;

const ROWS: [HeadRow; 6] = [
    HeadRow::K,
    HeadRow::C,
    HeadRow::M,
    HeadRow::WhiteA,
    HeadRow::Y,
    HeadRow::WhiteB,
];

/// White ink volume (Colorbox "White ink volume": control op `23 01` / `23 02`).
///
/// Double prints every white pixel twice per white head row by using a finer
/// weave (16-row instead of 40-row advance, about 2.5× the passes). Color is
/// still printed once per pixel. Nothing outside the weave and feed changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum WhiteVolume {
    #[default]
    Normal,
    Double,
}

impl WhiteVolume {
    pub const ALL: [WhiteVolume; 2] = [WhiteVolume::Normal, WhiteVolume::Double];

    /// Rows the film advances per pass with the Standard feather (in
    /// 1/1440 in): 40 / 16 (double white forces the Fine step).
    pub const fn step(self) -> i64 {
        WeaveParams::white(self).step_rows()
    }

    /// `Y0 − lead()` is the row of nozzle 0 of pass 0 (K): 1404 / 1428.
    pub const fn lead(self) -> i64 {
        WeaveParams::white(self).lead()
    }

    /// Sum of the feather weights covering any image row: 51 / 75.
    pub const fn weight_sum(self) -> u32 {
        WeaveParams::white(self).weight_sum()
    }

    /// Prints per white pixel per white head row (Wa, Wb each): 1 / 2.
    pub const fn white_prints(self) -> u32 {
        match self {
            WhiteVolume::Normal => 1,
            WhiteVolume::Double => 2,
        }
    }

    /// Lower-case name, as used on the command line.
    pub const fn name(self) -> &'static str {
        match self {
            WhiteVolume::Normal => "normal",
            WhiteVolume::Double => "double",
        }
    }
}

impl std::str::FromStr for WhiteVolume {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "normal" | "1" => Ok(WhiteVolume::Normal),
            "double" | "2" => Ok(WhiteVolume::Double),
            _ => Err(format!("white volume must be normal or double, not {s:?}")),
        }
    }
}

impl std::fmt::Display for WhiteVolume {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// Weave step ("Feather Size" in Colorbox): how far the film advances per
/// pass, in 1/1440-in rows. CAPTURE009 §1: feather 70 gives a 40-row step,
/// feather 100 a 16-row step (the same as double white); the vendor's
/// feather mask then depends only on the step. Only the decoded values are
/// offered: a feather sweep (CAPTURE009 §6) can add more variants here (any
/// multiple of 8 from 16 up works with [`D`] and [`MAX_COVERS`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum WeaveStep {
    /// Colorbox feather 70: 40-row step, 2–3 passes per row.
    #[default]
    Standard,
    /// Colorbox feather 100: 16-row step, 5–6 passes per row (≈ 2.5× the
    /// passes).
    Fine,
}

impl WeaveStep {
    pub const ALL: [WeaveStep; 2] = [WeaveStep::Standard, WeaveStep::Fine];

    /// Film advance per pass, in 1/1440-in rows.
    pub const fn rows(self) -> i64 {
        match self {
            WeaveStep::Standard => 40,
            WeaveStep::Fine => 16,
        }
    }

    /// The Colorbox "Feather Size" this step was decoded from.
    pub const fn feather(self) -> u32 {
        match self {
            WeaveStep::Standard => 70,
            WeaveStep::Fine => 100,
        }
    }

    /// The step for a Colorbox feather value: only the decoded values are
    /// accepted (no interpolation).
    pub const fn from_feather(f: u32) -> Option<WeaveStep> {
        match f {
            70 => Some(WeaveStep::Standard),
            100 => Some(WeaveStep::Fine),
            _ => None,
        }
    }

    /// Lower-case name, as used on the command line.
    pub const fn name(self) -> &'static str {
        match self {
            WeaveStep::Standard => "standard",
            WeaveStep::Fine => "fine",
        }
    }

    /// UI label.
    pub const fn label(self) -> &'static str {
        match self {
            WeaveStep::Standard => "Standard",
            WeaveStep::Fine => "Fine",
        }
    }
}

impl std::str::FromStr for WeaveStep {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "standard" | "70" => Ok(WeaveStep::Standard),
            "fine" | "100" => Ok(WeaveStep::Fine),
            _ => Err(format!(
                "feather must be standard (70) or fine (100), not {s:?}"
            )),
        }
    }
}

impl std::fmt::Display for WeaveStep {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// Print direction (Colorbox "Bidirection" / "Unidirection", CAPTURE009 §2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PrintDirection {
    /// Even passes print away from home, odd passes toward home.
    #[default]
    Bidirectional,
    /// Every pass prints away from home; the carriage returns toward home,
    /// without firing, between passes (≈ 1.75× the printing time).
    Unidirectional,
}

impl PrintDirection {
    pub const ALL: [PrintDirection; 2] = [
        PrintDirection::Bidirectional,
        PrintDirection::Unidirectional,
    ];

    /// Lower-case name, as used on the command line.
    pub const fn name(self) -> &'static str {
        match self {
            PrintDirection::Bidirectional => "bi",
            PrintDirection::Unidirectional => "uni",
        }
    }

    /// UI label.
    pub const fn label(self) -> &'static str {
        match self {
            PrintDirection::Bidirectional => "Bidirectional",
            PrintDirection::Unidirectional => "Unidirectional",
        }
    }

    /// The direction pass `n` prints in.
    pub const fn pass_direction(self, n: u32) -> Direction {
        match self {
            PrintDirection::Unidirectional => Direction::Away,
            PrintDirection::Bidirectional if n.is_multiple_of(2) => Direction::Away,
            PrintDirection::Bidirectional => Direction::Toward,
        }
    }
}

impl std::str::FromStr for PrintDirection {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "bi" | "bidi" | "bidirectional" => Ok(PrintDirection::Bidirectional),
            "uni" | "unidirectional" => Ok(PrintDirection::Unidirectional),
            _ => Err(format!("direction must be bi or uni, not {s:?}")),
        }
    }
}

impl std::fmt::Display for PrintDirection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// Everything the weave depends on: the feather step, the white ink volume
/// and the print direction. A bare [`WhiteVolume`] converts to the Standard
/// step, bidirectional (every job before CAPTURE009).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct WeaveParams {
    pub step: WeaveStep,
    pub white: WhiteVolume,
    pub direction: PrintDirection,
    /// Print speed: it doesn't change the weave, only how each pass fires
    /// (carried into every [`Pass`]).
    pub speed: crate::pass::PrintSpeed,
    /// Two-way alignment for this job's speed, in encoder counts, carried
    /// into every [`Pass`] (home-ward fire start only).
    pub home_adjust: i32,
    /// The printer model, carried into every [`Pass`] (its print move).
    pub model: crate::model::PrinterModel,
    /// Feed calibration, hundredths of a percent (±[`FEED_ADJUST_MAX`]):
    /// the user's correction to the profile's feed scale.
    pub feed_adjust: i32,
    /// The print mode: 720 × 1440 (8 passes) or 720 × 1080 (6 passes).
    pub mode: crate::mode::PrintMode,
}

/// Feed calibration limit, hundredths of a percent (±1 %).
pub const FEED_ADJUST_MAX: i32 = 100;

impl From<WhiteVolume> for WeaveParams {
    fn from(white: WhiteVolume) -> Self {
        Self::white(white)
    }
}

impl WeaveParams {
    pub const fn new(step: WeaveStep, white: WhiteVolume, direction: PrintDirection) -> Self {
        Self {
            step,
            white,
            direction,
            speed: crate::pass::PrintSpeed::High,
            home_adjust: 0,
            model: crate::model::PrinterModel::Pro,
            feed_adjust: 0,
            mode: crate::mode::ML_720X1440,
        }
    }

    /// The same weave in another print mode.
    pub const fn with_mode(mut self, mode: crate::mode::PrintMode) -> Self {
        self.mode = mode;
        self
    }

    /// Rows per nozzle pitch, and passes per weave cycle: 8 / 6.
    pub const fn p(self) -> i64 {
        self.mode.nozzle_rows()
    }

    /// Row stagger of pass `n` within its cycle.
    pub const fn d(self, n: u32) -> i64 {
        if self.p() == 6 {
            D6[n as usize % 6]
        } else {
            D[n as usize % 8]
        }
    }

    /// The cycle index whose stagger is `t mod P`.
    const fn dinv(self, t: i64) -> i64 {
        if self.p() == 6 {
            t.rem_euclid(6)
        } else {
            DINV[t.rem_euclid(8) as usize]
        }
    }

    /// Vertical offset of head row `r` in this mode's rows (× P / 8).
    pub const fn voff(self, r: HeadRow) -> i64 {
        VOFF[r as usize] * self.p() / 8
    }

    /// The same weave with a feed calibration, hundredths of a percent
    /// (clamped to ±[`FEED_ADJUST_MAX`]).
    pub const fn with_feed_adjust(mut self, hundredths: i32) -> Self {
        self.feed_adjust = if hundredths > FEED_ADJUST_MAX {
            FEED_ADJUST_MAX
        } else if hundredths < -FEED_ADJUST_MAX {
            -FEED_ADJUST_MAX
        } else {
            hundredths
        };
        self
    }

    /// The same weave for another printer model.
    pub const fn with_model(mut self, model: crate::model::PrinterModel) -> Self {
        self.model = model;
        self
    }

    /// The same weave with a two-way alignment adjustment (clamped to
    /// ±[`crate::pass::HOME_ADJUST_MAX`]).
    pub const fn with_home_adjust(mut self, counts: i32) -> Self {
        self.home_adjust = crate::pass::clamp_home_adjust(counts);
        self
    }

    /// The same weave at another print speed.
    pub const fn with_speed(mut self, speed: crate::pass::PrintSpeed) -> Self {
        self.speed = speed;
        self
    }

    /// Standard step, bidirectional, with the given white volume.
    pub const fn white(white: WhiteVolume) -> Self {
        Self::new(WeaveStep::Standard, white, PrintDirection::Bidirectional)
    }

    /// The step actually used: double white forces [`WeaveStep::Fine`] (the
    /// vendor's STEP at feather 70 + double, CAPTURE009 §1.2).
    pub const fn effective_step(self) -> WeaveStep {
        match self.white {
            WhiteVolume::Double => WeaveStep::Fine,
            WhiteVolume::Normal => self.step,
        }
    }

    /// Rows the film advances per pass: 40 / 16 at 1440, 36 / 12 at 1080
    /// (the same film per pass, ±10 %; always a multiple of P).
    pub const fn step_rows(self) -> i64 {
        let r = self.effective_step().rows();
        if self.p() == 6 {
            match r {
                40 => 36,
                _ => 12,
            }
        } else {
            r
        }
    }

    /// `Y0 − lead()` is the row of nozzle 0 of pass 0 (K): `180·P + P/2 −
    /// STEP` (1444 − STEP = 1404 / 1428 at 1440, CAPTURE009 §1.1 for both
    /// steps; 1083 − STEP at 1080).
    pub const fn lead(self) -> i64 {
        180 * self.p() + self.p() / 2 - self.step_rows()
    }

    /// Sum of the feather weights covering any image row: `91 − STEP`
    /// (51 / 75).
    pub const fn weight_sum(self) -> u32 {
        (91 - self.step_rows()) as u32
    }

    /// Prints per white pixel per white head row (Wa, Wb each): 1 / 2.
    pub const fn white_prints(self) -> u32 {
        self.white.white_prints()
    }

    /// The direction pass `n` prints in.
    pub const fn pass_direction(self, n: u32) -> Direction {
        self.direction.pass_direction(n)
    }

    /// Passes per job relative to Standard/normal (for estimates): 1 / 2.5.
    pub fn pass_factor(self) -> f64 {
        40.0 / self.effective_step().rows() as f64
    }
}

// The smallest step decides how many passes can cover one row.
const _: () = assert!(MAX_COVERS as u32 >= 90u32.div_ceil(12));

/// Relative row of pass n (Y0 and the lead cancel in differences).
pub fn base(v: impl Into<WeaveParams>, n: u32) -> i64 {
    let v = v.into();
    v.step_rows() * n as i64 + v.d(n)
}

/// Absolute image row printed by nozzle `q` of head row `r` in pass `n`.
pub fn image_row(v: impl Into<WeaveParams>, n: u32, y0: u32, r: HeadRow, q: u32) -> i64 {
    let v = v.into();
    y0 as i64 - v.lead() + base(v, n) + v.p() * q as i64 + v.voff(r)
}

/// Feather weight of nozzle q (ramps of STEP rows at both ends of the range).
pub fn weight(v: impl Into<WeaveParams>, r: HeadRow, q: u32) -> u32 {
    let (q, step) = (q as i64, v.into().step_rows());
    let w = match r {
        HeadRow::WhiteA | HeadRow::WhiteB => (q + 1).min(step).min(90 - q),
        _ => (q - 89).min(step).min(180 - q),
    };
    w.max(0) as u32
}

/// One pass covering a given image row: pass n, nozzle q, weight w.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Cover {
    pub n: u32,
    pub q: u32,
    pub w: u32,
}

/// Passes covering relative row `yrel = y − Y0` of head row `r`, sorted by n
/// (2–3 in normal, 5–6 in double). Closed form of `raster_model.covering`.
pub fn covering(v: impl Into<WeaveParams>, r: HeadRow, yrel: i64) -> ([Cover; MAX_COVERS], usize) {
    let v = v.into();
    let mut out = [Cover::default(); MAX_COVERS];
    let mut len = 0;
    let step = v.step_rows();
    let p = v.p();
    let t = yrel + v.lead() - v.voff(r);
    let j = v.dinv(t);
    // t = P·STEP·m + STEP·j + D[j] + P·q with n = P·m + j (STEP is a
    // multiple of P), so s = STEP·m + q.
    let s = (t - step * j - v.d(j as u32)) / p;
    let nz = r.nozzles();
    let (lo, hi) = (nz.start as i64, nz.end as i64 - 1);
    let m_lo = (s - hi).div_euclid(step) + i64::from((s - hi).rem_euclid(step) != 0);
    let m_hi = (s - lo).div_euclid(step);
    for m in m_lo.max(0)..=m_hi {
        let q = (s - step * m) as u32;
        out[len] = Cover {
            n: (p * m + j) as u32,
            q,
            w: weight(v, r, q),
        };
        len += 1;
    }
    (out, len)
}

/// Our feather mask (clean room, not the vendor's table).
///
/// Every pixel gets a threshold `u` in `0..544`; the covering passes split
/// `0..544` into intervals proportional to their weights and the pixel goes
/// to the pass whose interval holds `u`.
///
/// `u` comes from a 544 × [`Feather::TILE_ROWS`] blue-noise tile
/// ([`Feather::tile`], void-and-cluster, built once at run time) laid on the
/// **pass-local lattice** of each head row: column x and nozzle step
/// `j = yrel div 8`. Rows `yrel` and `yrel + 8` are printed by the same
/// passes with adjacent nozzles, so they take adjacent tile rows; each of the
/// 8 row classes (`yrel mod 8`) and each head row gets its own pseudo-random
/// tile offset, so neighboring image rows (which always belong to other
/// passes) are uncorrelated. This is the structure of the vendor's mask
/// (`tools/banding/BANDING.md`): a fixed, image-independent table of period
/// 544 in x whose per-pass dots form an isotropic, noise-like (blue-noise)
/// pattern in (x, nozzle), with no correlation between row classes.
///
/// Each tile row holds every value `0..544` exactly once (the 2D blue-noise
/// ranks are re-ranked within each row), so over any 544 columns every pass
/// gets its weight share within ±1 pixel, as before.
///
/// The earlier mask (`u = (337·x + phase) mod 544`, a golden-ratio lattice per
/// row with an independent random phase) had the same shares but a
/// quasi-periodic, strongly tonal per-pass pattern whose spatial frequencies
/// change with the row's pass shares, i.e. along the 40-row feather cycle.
///
/// Double white volume: a white pixel is printed by the pass owning `u` and by
/// the pass owning `(u + 272) mod 544`. Every white interval is shorter than
/// 272 (weights ≤ 16 of 75), so those are always two different passes and
/// each pass prints `2w/75` of the row.
pub struct Feather;

impl Feather {
    /// Tile rows (nozzle steps) before the tile repeats: 256 image rows of
    /// one row class.
    pub const TILE_ROWS: usize = 32;

    /// Row key of (head row, relative row): `tile row · 544 + x shift`.
    pub fn phase(r: HeadRow, yrel: i64) -> u32 {
        Self::phase_p(r, yrel, 8)
    }

    /// [`Self::phase`] for a mode with `p` rows per nozzle pitch (8 at 1440,
    /// 6 at 1080): row classes are `yrel mod p`.
    pub fn phase_p(r: HeadRow, yrel: i64, p: i64) -> u32 {
        let class = yrel.rem_euclid(p) as u64;
        let key = ((r as u64) << 8) | class;
        let h = splitmix64(key ^ 0x0D7F_5EED_B1E5_0000);
        let rows = Self::TILE_ROWS as i64;
        let row = (yrel.div_euclid(p) + (h % rows as u64) as i64).rem_euclid(rows) as u32;
        let shift = ((h >> 32) % MASK_PERIOD as u64) as u32;
        row * MASK_PERIOD + shift
    }

    /// Threshold of pixel x in a row with the given key ([`Self::phase`]).
    #[inline]
    pub fn u(x: u32, phase: u32) -> u32 {
        Self::row(phase)[((x % MASK_PERIOD + phase % MASK_PERIOD) % MASK_PERIOD) as usize] as u32
    }

    /// The tile row a key ([`Self::phase`]) reads, indexed by column; the
    /// key's x shift is applied by [`Self::u`].
    #[inline]
    fn row(phase: u32) -> &'static [u16] {
        let r = (phase / MASK_PERIOD) as usize * MASK_PERIOD as usize;
        &Self::tile()[r..r + MASK_PERIOD as usize]
    }

    /// The blue-noise threshold tile, row-major, `TILE_ROWS` rows of 544:
    /// each row a permutation of `0..544`. Deterministic (integer energies).
    pub fn tile() -> &'static [u16] {
        static TILE: std::sync::OnceLock<Vec<u16>> = std::sync::OnceLock::new();
        TILE.get_or_init(|| blue_noise_tile(MASK_PERIOD as usize, Self::TILE_ROWS))
    }

    /// Second lattice probe of a double-white pixel: half a period away.
    #[inline]
    pub fn u2(u: u32) -> u32 {
        (u + MASK_PERIOD / 2) % MASK_PERIOD
    }

    /// Interval of `u` values owned by covering entry `k` (cumulative weights
    /// over `ws`, the mode's [`WhiteVolume::weight_sum`]).
    pub fn interval(cov: &[Cover], k: usize, ws: u32) -> (u32, u32) {
        let cum = |i: usize| cov[..i].iter().map(|c| c.w).sum::<u32>();
        let edge = |c: u32| (c * MASK_PERIOD).div_ceil(ws);
        (edge(cum(k)), edge(cum(k + 1)))
    }

    /// Index into `covering(v, r, yrel)` of the pass owning lattice value `u`.
    pub fn owner(v: impl Into<WeaveParams>, cov: &[Cover], u: u32) -> usize {
        let ws = v.into().weight_sum();
        (0..cov.len())
            .find(|&k| u < Self::interval(cov, k, ws).1)
            .unwrap_or(cov.len() - 1)
    }

    /// Index into `covering(v, r, yrel)` of the pass that prints pixel x
    /// (the first of the two passes for a double-white pixel).
    pub fn rank(v: impl Into<WeaveParams>, r: HeadRow, yrel: i64, x: u32) -> usize {
        let v = v.into();
        let (cov, len) = covering(v, r, yrel);
        Self::owner(v, &cov[..len], Self::u(x, Self::phase_p(r, yrel, v.p())))
    }

    /// Indices into `covering(v, r, yrel)` of every pass that prints pixel x
    /// of head row r: one, or two distinct ones for white in double mode.
    pub fn ranks(v: impl Into<WeaveParams>, r: HeadRow, yrel: i64, x: u32) -> ([usize; 2], usize) {
        let v = v.into();
        let (cov, len) = covering(v, r, yrel);
        let u = Self::u(x, Self::phase_p(r, yrel, v.p()));
        let a = Self::owner(v, &cov[..len], u);
        if prints(v, r) == 2 {
            ([a, Self::owner(v, &cov[..len], Self::u2(u))], 2)
        } else {
            ([a, a], 1)
        }
    }
}

/// Prints per inked pixel of head row r: [`WhiteVolume::white_prints`] for
/// Wa/Wb, 1 for color.
pub fn prints(v: impl Into<WeaveParams>, r: HeadRow) -> u32 {
    match r {
        HeadRow::WhiteA | HeadRow::WhiteB => v.into().white_prints(),
        _ => 1,
    }
}

/// Gaussian kernel exp(−d²/0.98) (σ = 0.7) × 10⁶ for d² = 0..=50, as
/// integers so the tile is identical on every platform. σ = 0.7 gives the
/// vendor's neighbor statistics (`tools/banding/BANDING.md` §2): adjacent
/// columns, and adjacent nozzles of one pass, share a pass about 40 % of the
/// time against about 58 % for independent choices.
const BLUE_KERNEL: [i64; 51] = [
    1000000, 360448, 129923, 46830, 16880, 6084, 2193, 790, 285, 103, 37, 13, 5, 2, 1, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];

/// Argmin tree over `n` leaves (ties go to the lowest index); a leaf holding
/// `i64::MAX` is not a candidate.
struct MinTree {
    size: usize,
    v: Vec<i64>,
    i: Vec<u32>,
}

impl MinTree {
    fn new(n: usize) -> Self {
        let size = n.next_power_of_two();
        let mut t = Self {
            size,
            v: vec![i64::MAX; 2 * size],
            i: vec![u32::MAX; 2 * size],
        };
        for k in 0..size {
            t.i[size + k] = k as u32;
        }
        for k in (1..size).rev() {
            t.pull(k);
        }
        t
    }

    fn pull(&mut self, k: usize) {
        let (a, b) = (2 * k, 2 * k + 1);
        let c = if self.v[b] < self.v[a] { b } else { a };
        self.v[k] = self.v[c];
        self.i[k] = self.i[c];
    }

    fn set(&mut self, p: usize, val: i64) {
        let mut k = self.size + p;
        self.v[k] = val;
        while k > 1 {
            k /= 2;
            self.pull(k);
        }
    }

    fn best(&self) -> Option<usize> {
        (self.v[1] != i64::MAX).then_some(self.i[1] as usize)
    }
}

/// Void-and-cluster blue noise (Ulichney 1993) on a `w × h` torus, ranked
/// within each row: returns `h` rows, each a permutation of `0..w`.
fn blue_noise_tile(w: usize, h: usize) -> Vec<u16> {
    let n = w * h;
    let mut kernel = Vec::new();
    for dy in -5i64..=5 {
        for dx in -5i64..=5 {
            let d2 = (dx * dx + dy * dy) as usize;
            if d2 <= 50 && BLUE_KERNEL[d2] > 0 {
                kernel.push((dx, dy, BLUE_KERNEL[d2]));
            }
        }
    }
    struct State {
        on: Vec<bool>,
        e: Vec<i64>,
        // Tightest cluster = max energy among 1s (stored negated), largest
        // void = min energy among 0s.
        ones: MinTree,
        zeros: MinTree,
    }
    let wrap = |p: usize, dx: i64, dy: i64| -> usize {
        let x = ((p % w) as i64 + dx).rem_euclid(w as i64) as usize;
        let y = ((p / w) as i64 + dy).rem_euclid(h as i64) as usize;
        y * w + x
    };
    let toggle = |s: &mut State, p: usize, on: bool| {
        s.on[p] = on;
        let sign = if on { 1 } else { -1 };
        for &(dx, dy, k) in &kernel {
            let q = wrap(p, dx, dy);
            s.e[q] += sign * k;
            if s.on[q] {
                s.ones.set(q, -s.e[q]);
                s.zeros.set(q, i64::MAX);
            } else {
                s.ones.set(q, i64::MAX);
                s.zeros.set(q, s.e[q]);
            }
        }
    };
    let mut s = State {
        on: vec![false; n],
        e: vec![0; n],
        ones: MinTree::new(n),
        zeros: MinTree::new(n),
    };
    for p in 0..n {
        s.zeros.set(p, 0);
    }
    // Initial pattern: 10 % of the cells from a fixed pseudo-random sequence,
    // then swap the tightest cluster into the largest void until stable.
    let m = n / 10;
    let mut z = 0x5EED_B1E5_u64;
    let mut placed = 0;
    while placed < m {
        z = splitmix64(z);
        let p = (z % n as u64) as usize;
        if !s.on[p] {
            toggle(&mut s, p, true);
            placed += 1;
        }
    }
    for _ in 0..4 * n {
        let c = s.ones.best().expect("ones");
        toggle(&mut s, c, false);
        let v = s.zeros.best().expect("zeros");
        if v == c {
            toggle(&mut s, c, true);
            break;
        }
        toggle(&mut s, v, true);
    }
    let mut rank = vec![0u32; n];
    // Phase 1: remove the tightest clusters of the initial pattern.
    let on0 = s.on.clone();
    let e0 = s.e.clone();
    for r in (0..m).rev() {
        let c = s.ones.best().expect("ones");
        rank[c] = r as u32;
        toggle(&mut s, c, false);
    }
    // Phases 2 and 3: from the initial pattern, fill the largest voids (with
    // a constant-sum kernel, the tightest cluster of 0s is the same cell).
    s.on = on0;
    s.e = e0;
    for p in 0..n {
        if s.on[p] {
            s.ones.set(p, -s.e[p]);
            s.zeros.set(p, i64::MAX);
        } else {
            s.ones.set(p, i64::MAX);
            s.zeros.set(p, s.e[p]);
        }
    }
    for r in m..n {
        let v = s.zeros.best().expect("zeros");
        rank[v] = r as u32;
        toggle(&mut s, v, true);
    }
    // Re-rank within each row.
    let mut out = vec![0u16; n];
    for y in 0..h {
        let mut xs: Vec<usize> = (0..w).collect();
        xs.sort_by_key(|&x| rank[y * w + x]);
        for (k, &x) in xs.iter().enumerate() {
            out[y * w + x] = k as u16;
        }
    }
    out
}

fn splitmix64(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// One printed pass: its weave index n, geometry and EP 0x01 buffer.
#[derive(Debug, Clone)]
pub struct WeavePass {
    pub n: u32,
    pub pass: Pass,
    pub buf: Vec<u8>,
}

/// First row with ink in any channel (`Y0`), or `None` for an empty job.
pub fn first_ink_row(job: &Job) -> Option<u32> {
    (0..job.header.rows).find(|&y| (0..job.header.channels).any(|c| has_ink(job.row(c, y))))
}

/// Last row with ink in any channel.
pub fn last_ink_row(job: &Job) -> Option<u32> {
    (0..job.header.rows)
        .rev()
        .find(|&y| (0..job.header.channels).any(|c| has_ink(job.row(c, y))))
}

fn has_ink(row: &[u8]) -> bool {
    row.iter().any(|&b| b != 0)
}

/// One nozzle that can print in a pass: what [`Weaver::encode_pass`] and
/// [`Weaver::pass_geometry`] both need per nozzle row.
struct NozzleRow {
    q: u32,
    ch: u32,
    y: u32,
    /// Owned lattice interval `lo..hi` (never empty).
    lo: u32,
    hi: u32,
    /// Double-white: also print where `u2(u)` falls in the interval.
    twice: bool,
    phase: u32,
}

/// The pass geometry for dots spanning image columns `xmin..=xmax`.
fn pass_for(v: WeaveParams, n: u32, xmin: u32, xmax: u32, width: u32) -> Pass {
    Pass {
        x0: xmin / 16 * 16,
        x1: (xmax + 1).div_ceil(16).saturating_mul(16).min(width) + E,
        direction: v.pass_direction(n),
        origin: crate::pass::DEFAULT_ORIGIN,
        speed: v.speed,
        home_adjust: v.home_adjust,
        model: v.model,
    }
}

/// Streaming encoder: yields the printed passes in order of n, one buffer at
/// a time (memory stays at one pass, so very large jobs are fine).
pub struct Weaver<'j, 'a> {
    job: &'j Job<'a>,
    volume: WeaveParams,
    y0: u32,
    y_last: u32,
    /// `inked[y * channels + c]`
    inked: Vec<bool>,
    n: u32,
    n_end: u32,
    dots: Vec<(u32, u8, u8, u8)>,
}

impl<'j, 'a> Weaver<'j, 'a> {
    /// Normal white volume. Panics unless the job is 2 bits per pixel.
    pub fn new(job: &'j Job<'a>) -> Self {
        Self::with_volume(job, WhiteVolume::Normal)
    }

    /// Panics unless the job is 2 bits per pixel (the only depth seen).
    /// Takes a [`WhiteVolume`] (Standard step, bidirectional) or the full
    /// [`WeaveParams`].
    pub fn with_volume(job: &'j Job<'a>, volume: impl Into<WeaveParams>) -> Self {
        let volume = volume.into();
        assert_eq!(job.header.bits, 2, "weave supports 2-bit jobs only");
        let h = &job.header;
        let mut inked = vec![false; h.rows as usize * h.channels as usize];
        for y in 0..h.rows {
            for c in 0..h.channels {
                inked[(y * h.channels + c) as usize] = has_ink(job.row(c, y));
            }
        }
        let rows_inked = |y: u32| (0..h.channels).any(|c| inked[(y * h.channels + c) as usize]);
        let y0 = (0..h.rows).find(|&y| rows_inked(y));
        let y_last = (0..h.rows).rev().find(|&y| rows_inked(y));
        let (y0, y_last, n_end) = match (y0, y_last) {
            (Some(a), Some(b)) => {
                // Lowest row any head row reaches in pass n: white q 0, VOFF −8
                // (−6 at 1080).
                let mut n = 0;
                let low = volume.voff(HeadRow::WhiteA);
                while a as i64 - volume.lead() + base(volume, n) + low <= b as i64 {
                    n += 1;
                }
                (a, b, n)
            }
            _ => (0, 0, 0),
        };
        Self {
            job,
            volume,
            y0,
            y_last,
            inked,
            n: 0,
            n_end,
            dots: Vec::new(),
        }
    }

    /// White ink volume this weave uses.
    pub fn volume(&self) -> WhiteVolume {
        self.volume.white
    }

    /// Feather step, white volume and direction of this weave.
    pub fn params(&self) -> WeaveParams {
        self.volume
    }

    /// First inked row (`Y0`); rows of every pass are relative to it.
    pub fn y0(&self) -> u32 {
        self.y0
    }

    /// Last inked row.
    pub fn y_last(&self) -> u32 {
        self.y_last
    }

    /// Passes n in `0..n_end()` are considered (empty ones are skipped).
    pub fn n_end(&self) -> u32 {
        self.n_end
    }

    /// The nozzles of head row `r` (index `ri`) that can print in pass n,
    /// with their image row and owned lattice interval, in nozzle order.
    fn nozzle_rows(&self, n: u32, ri: usize, r: HeadRow, out: &mut Vec<NozzleRow>) {
        let h = &self.job.header;
        let v = self.volume;
        out.clear();
        let ch = ROW_CHANNEL[ri];
        if ch >= h.channels {
            return;
        }
        for q in r.nozzles() {
            let y = image_row(v, n, self.y0, r, q);
            if y < self.y0 as i64 || y > self.y_last as i64 {
                continue;
            }
            let y = y as u32;
            if !self.inked[(y * h.channels + ch) as usize] {
                continue;
            }
            let yrel = (y - self.y0) as i64;
            let (cov, len) = covering(v, r, yrel);
            let cov = &cov[..len];
            let k = cov
                .iter()
                .position(|c| c.n == n)
                .expect("pass covers its own row");
            debug_assert_eq!(cov[k].q, q);
            let (lo, hi) = Feather::interval(cov, k, v.weight_sum());
            if lo == hi {
                continue;
            }
            out.push(NozzleRow {
                q,
                ch,
                y,
                lo,
                hi,
                twice: prints(v, r) == 2,
                phase: Feather::phase_p(r, yrel, v.p()),
            });
        }
    }

    /// Geometry of pass n without building its buffer: exactly the [`Pass`]
    /// [`Self::encode_pass`] returns (origin [`crate::pass::DEFAULT_ORIGIN`]),
    /// or `None` if it would print nothing. Only the leftmost and rightmost
    /// printed dot matter, so each nozzle row is scanned from both ends and
    /// stops as soon as it cannot widen the extent: much cheaper than
    /// encoding, and no pass buffer is allocated.
    pub fn pass_geometry(&self, n: u32) -> Option<Pass> {
        let width = self.job.header.width_px;
        let mut rows = Vec::with_capacity(180);
        let mut ext: Option<(u32, u32)> = None;
        for (ri, &r) in ROWS.iter().enumerate() {
            self.nozzle_rows(n, ri, r, &mut rows);
            for nr in &rows {
                let row = self.job.row(nr.ch, nr.y);
                let prints_at = |x: u32| -> bool {
                    let byte = row[(x / 4) as usize];
                    let val = (byte >> (6 - 2 * (x % 4))) & 3;
                    if val == 0 || x >= width {
                        return false;
                    }
                    let u = Feather::u(x, nr.phase);
                    let hit = |u: u32| u >= nr.lo && u < nr.hi;
                    hit(u) || (nr.twice && hit(Feather::u2(u)))
                };
                let xs = (row.len() as u32 * 4).min(width);
                // Leftmost printed dot, only while it could lower xmin.
                let stop = ext.map_or(xs, |e| e.0.min(xs));
                let mut x = 0;
                let mut first = None;
                while x < stop {
                    if row[(x / 4) as usize] == 0 {
                        x = (x / 4 + 1) * 4;
                        continue;
                    }
                    if prints_at(x) {
                        first = Some(x);
                        break;
                    }
                    x += 1;
                }
                // Rightmost printed dot, only while it could raise xmax.
                let floor = ext.map_or(0, |e| e.1 + 1);
                let mut last = None;
                let mut x = xs;
                while x > floor {
                    let xm = x - 1;
                    if row[(xm / 4) as usize] == 0 {
                        x = xm / 4 * 4;
                        continue;
                    }
                    if prints_at(xm) {
                        last = Some(xm);
                        break;
                    }
                    x = xm;
                }
                let lo = first.or(last);
                let hi = last.or(first);
                if let (Some(a), Some(b)) = (lo, hi) {
                    ext = Some(ext.map_or((a, b), |(e0, e1)| (e0.min(a), e1.max(b))));
                }
            }
        }
        let (xmin, xmax) = ext?;
        Some(pass_for(self.volume, n, xmin, xmax, width))
    }

    /// Geometry of every printed pass, in order of n (the passes this
    /// weave's iterator yields), without any pass buffer.
    pub fn geometry(&self) -> Vec<(u32, Pass)> {
        (0..self.n_end)
            .filter_map(|n| self.pass_geometry(n).map(|p| (n, p)))
            .collect()
    }

    /// Encode pass n, or `None` if it would print nothing.
    pub fn encode_pass(&mut self, n: u32) -> Option<WeavePass> {
        let width = self.job.header.width_px;
        let mut dots = std::mem::take(&mut self.dots);
        let mut rows = Vec::with_capacity(180);
        dots.clear();
        for (ri, &r) in ROWS.iter().enumerate() {
            self.nozzle_rows(n, ri, r, &mut rows);
            for nr in &rows {
                let (lo, hi, phase) = (nr.lo, nr.hi, nr.phase);
                let row = self.job.row(nr.ch, nr.y);
                for (bi, &byte) in row.iter().enumerate() {
                    if byte == 0 {
                        continue;
                    }
                    for k in 0..4u32 {
                        let v = (byte >> (6 - 2 * k)) & 3;
                        let x = bi as u32 * 4 + k;
                        if v == 0 || x >= width {
                            continue;
                        }
                        let u = Feather::u(x, phase);
                        let hit = |u: u32| u >= lo && u < hi;
                        // The large-drop bit rides with the dot (set_dot), so
                        // plane 1 always follows the plane-0 pass.
                        if hit(u) || (nr.twice && hit(Feather::u2(u))) {
                            dots.push((x, ri as u8, nr.q as u8, v));
                        }
                    }
                }
            }
        }
        self.dots = dots;
        if self.dots.is_empty() {
            return None;
        }
        let xmin = self.dots.iter().map(|d| d.0).min().unwrap();
        let xmax = self.dots.iter().map(|d| d.0).max().unwrap();
        let pass = pass_for(self.volume, n, xmin, xmax, width);
        let mut buf = pass.empty_buffer();
        for &(x, r, q, v) in &self.dots {
            // 1 = tiny (2.5 pl, the three-drop mode), 2 = small, 3 = large.
            let drop = match v {
                3 => Drop::Large,
                2 => Drop::Small,
                _ => Drop::Tiny,
            };
            pass.set_dot(&mut buf, x, ROWS[r as usize], q as u32, drop);
        }
        Some(WeavePass { n, pass, buf })
    }

    /// Film feeds after each pass, for the pass numbers this weave printed.
    pub fn feed_steps_for(&self, ns: &[u32]) -> Vec<u32> {
        feed_steps_for(self.volume, ns)
    }
}

impl Iterator for Weaver<'_, '_> {
    type Item = WeavePass;

    fn next(&mut self) -> Option<WeavePass> {
        while self.n < self.n_end {
            let n = self.n;
            self.n += 1;
            if let Some(p) = self.encode_pass(n) {
                return Some(p);
            }
        }
        None
    }
}

/// All printed passes of a job at normal white volume, sorted by n (empty
/// passes omitted). Holds every buffer in memory; use [`Weaver`] to stream
/// large jobs.
pub fn encode(job: &Job) -> Vec<WeavePass> {
    encode_with(job, WhiteVolume::Normal)
}

/// [`encode`] at the given white ink volume (or full [`WeaveParams`]).
pub fn encode_with(job: &Job, volume: impl Into<WeaveParams>) -> Vec<WeavePass> {
    Weaver::with_volume(job, volume).collect()
}

/// Film feed (Y motor steps) after each printed pass, PASS_SPEC §5:
/// `R_k = base(n_k) − base(n_first)` (with the mode's base),
/// `FEED_k = 2·(⌊c·R_{k+1}/2⌋ − ⌊c·R_k/2⌋)`, c = 286.65·25.4/1440,
/// and 0 after the last pass. Computed in exact integers. `v` must be the
/// volume the passes were encoded with.
pub fn feed_steps(v: impl Into<WeaveParams>, passes: &[WeavePass]) -> Vec<u32> {
    let ns: Vec<u32> = passes.iter().map(|p| p.n).collect();
    feed_steps_for(v, &ns)
}

/// [`feed_steps`] from the pass numbers alone.
pub fn feed_steps_for(v: impl Into<WeaveParams>, ns: &[u32]) -> Vec<u32> {
    let v = v.into();
    let Some(&first) = ns.first() else {
        return Vec::new();
    };
    let (num, den) = feed_ratio(v);
    let bases: Vec<i64> = ns.iter().map(|&n| base(v, n) - base(v, first)).collect();
    feeds_from_bases(num, den, &bases)
}

/// The feeds between rows at `bases` (from the first), at `num / den` feed
/// steps per row: each the difference of the cumulative steps rounded down
/// to an even count (the vendor's rounding), and 0 after the last.
pub fn feeds_from_bases(num: i64, den: i64, bases: &[i64]) -> Vec<u32> {
    let half = |b: i64| (num * b).div_euclid(2 * den);
    let mut out: Vec<u32> = bases
        .windows(2)
        .map(|w| (2 * (half(w[1]) - half(w[0]))) as u32)
        .collect();
    if !bases.is_empty() {
        out.push(0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The original M1630's feed scale, 6009 steps per 149 nozzles (its
    /// profile's `steps_per_nozzle`, Wellprint's CaliInfo_Step), with this
    /// rounding reproduces all 99 feeds of Ben's Wellprint job (720 × 1080,
    /// 6 passes: 37, 37, 37, 37, 37, 31 rows of 1/1080 in per band; capture
    /// ben-r4). The Pro's scale (728091/18000) does not.
    #[test]
    fn the_original_feed_reproduces_wellprints_captured_feeds() {
        const WELLPRINT: [u32; 99] = [
            248, 248, 250, 248, 248, 208, 250, 248, 248, 250, 248, 208, 250, 248, 248, 250, 248,
            208, 250, 248, 248, 250, 248, 208, 250, 248, 248, 250, 248, 208, 248, 250, 248, 248,
            250, 208, 248, 250, 248, 248, 250, 208, 248, 250, 248, 248, 250, 208, 248, 250, 248,
            248, 250, 208, 248, 248, 250, 248, 250, 208, 248, 248, 250, 248, 248, 210, 248, 248,
            250, 248, 248, 210, 248, 248, 250, 248, 248, 208, 250, 248, 248, 250, 248, 208, 250,
            248, 248, 250, 248, 208, 250, 248, 248, 250, 248, 208, 250, 248, 248,
        ];
        let rows = [37, 37, 37, 37, 37, 31];
        let bases: Vec<i64> = std::iter::once(0)
            .chain((0..99).scan(0, |b, k| {
                *b += rows[k % 6];
                Some(*b)
            }))
            .collect();
        // Steps per 1/1080 in row = steps per nozzle / 6.
        let got = feeds_from_bases(6009, 149 * 6, &bases);
        assert_eq!(&got[..99], &WELLPRINT[..]);
        let pro = feeds_from_bases(728_091, 18_000 * 6, &bases);
        assert_ne!(&pro[..99], &WELLPRINT[..]);
        // The profile carries it; the weave's per-1/1440-row ratio follows.
        let o = WeaveParams::white(WhiteVolume::Normal)
            .with_model(crate::model::PrinterModel::Original);
        assert_eq!(feed_ratio(o), (6009, 149 * 8));
        let p = WeaveParams::white(WhiteVolume::Normal);
        assert_eq!(feed_ratio(p), (FEED_NUM, FEED_DEN), "the Pro is unchanged");
    }

    /// The feed calibration scales the ratio (hundredths of a percent),
    /// clamped to ±1 %; 0 leaves the profile's exact ratio.
    #[test]
    fn the_feed_calibration_is_clamped_and_exact_at_zero() {
        let p = WeaveParams::white(WhiteVolume::Normal);
        assert_eq!(p.with_feed_adjust(0), p);
        assert_eq!(
            feed_ratio(p.with_feed_adjust(25)),
            (FEED_NUM * 10_025, FEED_DEN * 10_000)
        );
        assert_eq!(p.with_feed_adjust(500).feed_adjust, FEED_ADJUST_MAX);
        assert_eq!(p.with_feed_adjust(-500).feed_adjust, -FEED_ADJUST_MAX);
        // +1 % feeds 1 % more film over a long job.
        let ns: Vec<u32> = (0..200).collect();
        let base: u64 = feed_steps_for(p, &ns).iter().map(|&f| f as u64).sum();
        let more: u64 = feed_steps_for(p.with_feed_adjust(100), &ns)
            .iter()
            .map(|&f| f as u64)
            .sum();
        let r = more as f64 / base as f64;
        assert!((r - 1.01).abs() < 0.001, "{r}");
    }
    use crate::job::{JOB_HEADER_LEN, JobHeader};
    use std::collections::HashMap;

    /// Build a 5-channel 2-bit layer-A job; `f(ch, x, y)` gives the value.
    fn make_job(width: u32, rows: u32, f: impl Fn(u32, u32, u32) -> u8) -> Vec<u8> {
        let rb = JobHeader::row_bytes_for(width, 2);
        let h = JobHeader {
            dpi_x: 720,
            dpi_y: 1440,
            row_bytes: rb,
            rows,
            width_px: width,
            width_m: width as f32 / 720.0 * 0.0254,
            channels: 5,
            bits: 2,
            passes: 8,
            vsd: 2,
        };
        let mut b = h.encode().to_vec();
        b.resize(JOB_HEADER_LEN + h.data_len() as usize, 0);
        for y in 0..rows {
            for c in 0..5 {
                let o = JOB_HEADER_LEN + ((y * 5 + c) * rb) as usize;
                for x in 0..width {
                    let v = f(c, x, y) & 3;
                    b[o + (x / 4) as usize] |= v << (6 - 2 * (x % 4));
                }
            }
        }
        b
    }

    type JobMaker = (&'static str, fn() -> Vec<u8>);

    fn hash(a: u32, b: u32, c: u32) -> u64 {
        splitmix64(((a as u64) << 42) ^ ((b as u64) << 21) ^ c as u64)
    }

    fn k_square() -> Vec<u8> {
        // 1-inch solid K square (720 × 1440 px), large drops, with margins.
        make_job(760, 1500, |c, x, y| {
            (c == 0 && (20..740).contains(&x) && (30..1470).contains(&y)) as u8 * 3
        })
    }

    fn cmyk_white() -> Vec<u8> {
        // 0.5 × 0.5 in: C/M/Y/K gradients (dithered by a hash), white solid under.
        make_job(380, 740, |c, x, y| {
            if !(10..370).contains(&x) || !(10..730).contains(&y) {
                return 0;
            }
            if c == 4 {
                return 2 + (x / 40 % 2) as u8;
            }
            let level = (x - 10) * 255 / 360; // horizontal ramp
            let level = if c % 2 == 1 { 255 - level } else { level };
            let t = (hash(c, x, y) % 256) as u32;
            if t < level / 2 {
                3
            } else if t < level {
                2
            } else {
                0
            }
        })
    }

    fn diagonal() -> Vec<u8> {
        make_job(400, 800, |c, x, y| {
            (c == 0 && y >= 5 && y - 5 == 2 * x && x < 390) as u8 * 3
        })
    }

    fn big_white() -> Vec<u8> {
        // 2 × 2 in, all five channels, random 0/2/3.
        make_job(1440, 2880, |c, x, y| match hash(c, x, y) % 4 {
            0 => 0,
            1 => 2,
            _ => 3,
        })
    }

    /// Decode a pass buffer: (x, y, head row index, value bits) per set bit.
    fn decode(
        vol: impl Into<WeaveParams> + Copy,
        p: &WeavePass,
        y0: u32,
    ) -> Vec<(u32, i64, usize, u8)> {
        let mut out = Vec::new();
        let mut bits = HashMap::<(u32, i64, usize), u8>::new();
        for (i, &v) in p.buf.iter().enumerate() {
            if v == 0 {
                continue;
            }
            let mut col = (i / 720) as u32;
            let k = i % 720;
            let (g, kk) = (k / 16, k % 16);
            if kk >= 12 {
                continue;
            }
            let (r, b) = (kk / 2, kk % 2);
            let mut s = g + b;
            if g == 44 && b == 1 && col.is_multiple_of(2) {
                col += 1;
                s = 0;
            }
            for bit in 0..8 {
                if v >> bit & 1 == 1 {
                    let qq = (8 * s + bit) as u32;
                    let q = qq % 180;
                    let o = p.pass.speed.row_offset()[r];
                    let x = match p.pass.direction {
                        Direction::Away => col + p.pass.x0 - o,
                        Direction::Toward => p.pass.x1 + crate::pass::SPAN - o - col,
                    };
                    let y = image_row(vol, p.n, y0, ROWS[r], q);
                    *bits.entry((x, y, r)).or_default() |= if qq < 180 { 2 } else { 1 };
                }
            }
        }
        for ((x, y, r), v) in bits {
            out.push((x, y, r, v));
        }
        out
    }

    #[test]
    fn volume_parameters() {
        use WhiteVolume::*;
        assert_eq!(
            (Normal.step(), Normal.lead(), Normal.weight_sum()),
            (40, 1404, 51)
        );
        assert_eq!(
            (Double.step(), Double.lead(), Double.weight_sum()),
            (16, 1428, 75)
        );
        assert_eq!((LEAD, WEIGHT_SUM), (Normal.lead(), Normal.weight_sum()));
        assert_eq!("double".parse::<WhiteVolume>(), Ok(Double));
        assert_eq!("Normal".parse::<WhiteVolume>(), Ok(Normal));
        assert!("triple".parse::<WhiteVolume>().is_err());
        assert_eq!(WhiteVolume::default(), Normal);
    }

    #[test]
    fn weights_sum_to_mode_total_everywhere() {
        for v in WhiteVolume::ALL {
            let covers = match v {
                WhiteVolume::Normal => 2..=3,
                WhiteVolume::Double => 5..=6,
            };
            for &r in &ROWS {
                for yrel in 0..20_000 {
                    let (cov, len) = covering(v, r, yrel);
                    assert!(covers.contains(&len), "{v:?} {r:?} {yrel}: {len}");
                    assert_eq!(cov[..len].iter().map(|c| c.w).sum::<u32>(), v.weight_sum());
                    for c in &cov[..len] {
                        assert_eq!(image_row(v, c.n, 0, r, c.q), yrel);
                        assert!(r.nozzles().contains(&c.q));
                        assert!(c.w > 0);
                    }
                    assert!(cov[..len].windows(2).all(|w| w[0].n < w[1].n));
                }
            }
        }
    }

    #[test]
    fn covering_matches_brute_force() {
        // Every (n, q) that lands on the row, found by search, is a cover.
        for v in WhiteVolume::ALL {
            for &r in &ROWS {
                for yrel in [0i64, 1, 5, 77, 400, 1001, 4095] {
                    let mut want = Vec::new();
                    for n in 0..1000 {
                        for q in r.nozzles() {
                            if image_row(v, n, 0, r, q) == yrel {
                                want.push((n, q));
                            }
                        }
                    }
                    let (cov, len) = covering(v, r, yrel);
                    let got: Vec<_> = cov[..len].iter().map(|c| (c.n, c.q)).collect();
                    assert_eq!(got, want, "{v:?} {r:?} {yrel}");
                }
            }
        }
    }

    #[test]
    fn double_base_golden() {
        // DOUBLE_WHITE.md §4.6: pass k of B (Y0 = 144) has base row
        // Y0 − 1428 + 16k + D[k % 8]. Base row = image row of K nozzle 0.
        let v = WhiteVolume::Double;
        let got: Vec<i64> = (0..4)
            .map(|n| image_row(v, n, 144, HeadRow::K, 0))
            .collect();
        assert_eq!(got, vec![-1284, -1264, -1245, -1235]);
        // Normal is unchanged: Y0 − 1404 + 40n + D.
        assert_eq!(image_row(WhiteVolume::Normal, 1, 144, HeadRow::K, 0), -1216);
    }

    #[test]
    fn double_feeds_golden() {
        // B's first 9 feeds (DOUBLE_WHITE.md §1.3/§4.6).
        let ns: Vec<u32> = (0..10).collect();
        assert_eq!(
            feed_steps_for(WhiteVolume::Double, &ns),
            vec![100, 96, 50, 92, 90, 66, 102, 50, 102, 0]
        );
    }

    #[test]
    fn mask_shares_follow_weights() {
        for v in WhiteVolume::ALL {
            for &r in &ROWS {
                let m = prints(v, r);
                for yrel in [0, 7, 123, 999] {
                    let (cov, len) = covering(v, r, yrel);
                    let mut cnt = [0u32; MAX_COVERS];
                    for x in 0..MASK_PERIOD {
                        let (k, nk) = Feather::ranks(v, r, yrel, x);
                        assert_eq!(nk as u32, m);
                        if nk == 2 {
                            assert_ne!(k[0], k[1], "double white: two distinct passes");
                        }
                        for &k in &k[..nk] {
                            cnt[k] += 1;
                        }
                        assert_eq!(k[0], Feather::rank(v, r, yrel, x));
                    }
                    for k in 0..len {
                        let want = (m * cov[k].w) as f64 * 544.0 / v.weight_sum() as f64;
                        assert!(
                            (cnt[k] as f64 - want).abs() <= m as f64,
                            "{v:?} {cnt:?} {cov:?}"
                        );
                    }
                }
            }
        }
    }

    /// Every inked pixel of head row r is printed exactly `prints(v, r)`
    /// times with its value, by that many distinct passes; nothing else.
    fn check_counts(
        bytes: &[u8],
        v: impl Into<WeaveParams> + Copy + std::fmt::Debug,
    ) -> Vec<WeavePass> {
        let job = Job::parse(bytes).unwrap();
        let y0 = first_ink_row(&job).unwrap();
        let passes = encode_with(&job, v);
        let mut seen: HashMap<(u32, i64, usize), Vec<(u32, u8)>> = HashMap::new();
        for p in &passes {
            for (x, y, r, val) in decode(v, p, y0) {
                seen.entry((x, y, r)).or_default().push((p.n, val));
            }
        }
        let h = job.header;
        let mut inked = 0;
        for y in 0..h.rows {
            for (r, &ch) in ROW_CHANNEL.iter().enumerate() {
                let row = job.row(ch, y);
                let want = prints(v, ROWS[r]) as usize;
                for x in 0..h.width_px {
                    let val = crate::job::pixel(row, x, 2);
                    if val != 0 {
                        inked += 1;
                        let got = seen
                            .get(&(x, y as i64, r))
                            .unwrap_or_else(|| panic!("{v:?} ({x},{y}) r{r} never printed"));
                        assert_eq!(got.len(), want, "{v:?} ({x},{y}) r{r}: {got:?}");
                        assert!(got.iter().all(|g| g.1 == val), "{v:?} ({x},{y}) r{r}");
                        let mut ns: Vec<u32> = got.iter().map(|g| g.0).collect();
                        ns.dedup();
                        assert_eq!(ns.len(), want, "passes must differ");
                    }
                }
            }
        }
        assert_eq!(seen.len(), inked, "{v:?}: dots off ink");
        passes
    }

    fn check_exact_once(bytes: &[u8]) -> Vec<WeavePass> {
        check_counts(bytes, WhiteVolume::Normal)
    }

    #[test]
    fn solid_k_square_every_pixel_exactly_once() {
        let passes = check_exact_once(&k_square());
        // Rows 30..1470 → 1440 rows / 40 per pass + feather passes.
        assert!(passes.len() >= 36, "{}", passes.len());
        for p in &passes {
            let want = if p.n % 2 == 0 {
                Direction::Away
            } else {
                Direction::Toward
            };
            assert_eq!(p.pass.direction, want);
            assert_eq!(p.buf.len(), p.pass.columns() as usize * 720);
        }
        assert!(passes.windows(2).all(|w| w[0].n < w[1].n));
    }

    #[test]
    fn cmyk_white_and_diagonal_exactly_once() {
        check_exact_once(&cmyk_white());
        check_exact_once(&diagonal());
    }

    /// Every 720 × 1080 weave variant (both steps, both white volumes, both
    /// directions), for the Pro and the original.
    fn modes_1080() -> Vec<WeaveParams> {
        let mut out = Vec::new();
        for step in WeaveStep::ALL {
            for white in WhiteVolume::ALL {
                for dir in PrintDirection::ALL {
                    for model in [
                        crate::model::PrinterModel::Pro,
                        crate::model::PrinterModel::Original,
                    ] {
                        out.push(
                            WeaveParams::new(step, white, dir)
                                .with_model(model)
                                .with_mode(crate::mode::ML_720X1080),
                        );
                    }
                }
            }
        }
        out
    }

    /// The 6-pass 1080 weave's geometry: 36 / 12 rows a pass, lead
    /// 1083 − STEP, the feather weights summing to 91 − STEP, and the
    /// covering in closed form equal to a search.
    #[test]
    fn the_1080_weave_covers_every_row_with_its_weights() {
        for v in modes_1080() {
            let step = v.step_rows();
            assert!(step == 36 || step == 12, "{v:?}");
            assert_eq!(v.lead(), 1083 - step);
            assert_eq!(v.weight_sum(), (91 - step) as u32);
            let covers = if step == 36 { 2..=3 } else { 7..=8 };
            for &r in &ROWS {
                for yrel in 0..3_000 {
                    let (cov, len) = covering(v, r, yrel);
                    assert!(covers.contains(&len), "{v:?} {r:?} {yrel}: {len}");
                    assert_eq!(cov[..len].iter().map(|c| c.w).sum::<u32>(), v.weight_sum());
                    for c in &cov[..len] {
                        assert_eq!(image_row(v, c.n, 0, r, c.q), yrel);
                        assert!(r.nozzles().contains(&c.q) && c.w > 0);
                    }
                }
                for yrel in [0i64, 1, 5, 77, 401, 1001] {
                    let mut want = Vec::new();
                    for n in 0..700 {
                        for q in r.nozzles() {
                            if image_row(v, n, 0, r, q) == yrel {
                                want.push((n, q));
                            }
                        }
                    }
                    let (cov, len) = covering(v, r, yrel);
                    let got: Vec<_> = cov[..len].iter().map(|c| (c.n, c.q)).collect();
                    assert_eq!(got, want, "{v:?} {r:?} {yrel}");
                }
            }
        }
    }

    /// At 1080 every inked pixel prints exactly as often as at 1440 (color
    /// once, white once or twice), and the geometry pass matches the
    /// encoder.
    #[test]
    fn the_1080_weave_prints_every_pixel_exactly_once() {
        for v in modes_1080() {
            for bytes in [cmyk_white(), diagonal()] {
                check_counts(&bytes, v);
                let job = Job::parse(&bytes).unwrap();
                let geo = Weaver::with_volume(&job, v).geometry();
                let enc: Vec<(u32, Pass)> =
                    encode_with(&job, v).iter().map(|p| (p.n, p.pass)).collect();
                assert_eq!(geo, enc, "{v:?}");
            }
        }
    }

    /// The 1080 feeds are the captured ones: the Pro's in Colorbox's
    /// SML720x1080 job (capture 019: 248/250/250/248/250/210, repeating) and
    /// the original's in Wellprint (ben-r4: 37,37,37,37,37,31 rows).
    #[test]
    fn the_1080_feeds_are_the_captured_ones() {
        let ns: Vec<u32> = (0..13).collect();
        let pro = WeaveParams::white(WhiteVolume::Normal).with_mode(crate::mode::ML_720X1080);
        assert_eq!(
            feed_steps_for(pro, &ns),
            [
                248, 250, 250, 248, 250, 210, 248, 250, 250, 248, 250, 210, 0
            ]
        );
        let orig = pro.with_model(crate::model::PrinterModel::Original);
        let rows: Vec<i64> = ns
            .windows(2)
            .map(|w| base(orig, w[1]) - base(orig, w[0]))
            .collect();
        assert_eq!(&rows[..6], &[37, 37, 37, 37, 37, 31]);
        let got = feed_steps_for(orig, &ns);
        assert_eq!(
            &got[..6],
            &feeds_from_bases(6009, 149 * 6, &[0, 37, 74, 111, 148, 185, 216])[..6]
        );
        // 1440 is unchanged.
        assert_eq!(WeaveParams::default().mode, crate::mode::ML_720X1440);
        assert_eq!(feed_ratio(WeaveParams::default()), (FEED_NUM, FEED_DEN));
    }

    #[test]
    fn empty_job_has_no_passes() {
        let b = make_job(64, 16, |_, _, _| 0);
        assert!(encode(&Job::parse(&b).unwrap()).is_empty());
        assert!(encode_with(&Job::parse(&b).unwrap(), WhiteVolume::Double).is_empty());
    }

    #[test]
    fn feed_matches_pass_spec_examples() {
        // PASS_SPEC §5: t09 n 24→33 fed 1840; t10 n 1→9→17 fed 1616, 1618.
        let nv = WhiteVolume::Normal;
        assert_eq!(feed_steps_for(nv, &[24, 33]), vec![1840, 0]);
        assert_eq!(feed_steps_for(nv, &[1, 9, 17]), vec![1616, 1618, 0]);
        // Same as the float formula, always even.
        let ns: Vec<u32> = (3..300).collect();
        let c = 286.65 * 25.4 / 1440.0;
        for v in WhiteVolume::ALL {
            let f = feed_steps_for(v, &ns);
            for k in 0..ns.len() - 1 {
                let r = |n: u32| (base(v, n) - base(v, ns[0])) as f64;
                let want = 2.0 * ((c * r(ns[k + 1]) / 2.0).floor() - (c * r(ns[k]) / 2.0).floor());
                assert_eq!(f[k] as f64, want);
                assert_eq!(f[k] % 2, 0);
            }
            assert_eq!(*f.last().unwrap(), 0);
        }
    }

    /// FNV-1a over every pass (n, x0, x1, direction, buffer) and feed.
    fn passes_hash(passes: &[WeavePass], feeds: &[u32]) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut eat = |b: &[u8]| {
            for &x in b {
                h = (h ^ x as u64).wrapping_mul(0x0100_0000_01b3);
            }
        };
        for (p, f) in passes.iter().zip(feeds) {
            eat(&p.n.to_le_bytes());
            eat(&p.pass.x0.to_le_bytes());
            eat(&p.pass.x1.to_le_bytes());
            eat(&[(p.pass.direction == Direction::Away) as u8]);
            eat(&f.to_le_bytes());
            eat(&p.buf);
        }
        h
    }

    /// Normal-mode output is locked (hashes recorded at the blue-noise
    /// feather mask, branch fix/weave-mask; the lattice mask before it gave
    /// 0xe382_f4b8_18ad_faef, 0x75c3_d5d0_4807_179a, 0xe797_b3a5_a3fd_7c43).
    #[test]
    fn normal_mode_output_is_locked() {
        let jobs: [(JobMaker, u64); 3] = [
            (("k_square", k_square), 0xd411_d722_12fb_551f),
            (("cmyk_white", cmyk_white), 0xfe9b_3953_3f58_f78a),
            (("diagonal", diagonal), 0x4059_ef64_32f7_2b0f),
        ];
        for ((name, mk), want) in jobs {
            let bytes = mk();
            let job = Job::parse(&bytes).unwrap();
            let passes = encode(&job);
            let feeds = feed_steps(WhiteVolume::Normal, &passes);
            assert_eq!(
                passes_hash(&passes, &feeds),
                want,
                "{name}: normal output changed"
            );
            // The explicit Normal path and the streaming Weaver agree too.
            let again = encode_with(&job, WhiteVolume::Normal);
            assert_eq!(passes_hash(&again, &feeds), want);
        }
    }

    /// The buffer-free geometry is exactly the encoder's, pass for pass.
    #[test]
    fn geometry_matches_the_encoder() {
        let sparse = || {
            make_job(900, 700, |c, x, y| {
                (hash(c, x, y).is_multiple_of(997) || (c == 2 && x == 611 && y % 50 == 0)) as u8 * 3
            })
        };
        let makers: [fn() -> Vec<u8>; 5] = [k_square, cmyk_white, diagonal, sparse, || {
            make_job(64, 16, |_, _, _| 0)
        }];
        for mk in makers {
            let bytes = mk();
            let job = Job::parse(&bytes).unwrap();
            for v in WhiteVolume::ALL {
                let w = Weaver::with_volume(&job, v);
                let geo = w.geometry();
                let enc: Vec<(u32, Pass)> =
                    encode_with(&job, v).iter().map(|p| (p.n, p.pass)).collect();
                assert_eq!(geo, enc, "{v:?}");
            }
        }
    }

    #[test]
    fn double_white_per_nozzle_shares_on_solid_block() {
        // DOUBLE_WHITE.md §4.6: each covering nozzle prints m·w(q)/75 of a row.
        let v = WhiteVolume::Double;
        let (w, rows) = (1100, 400);
        let bytes = make_job(w, rows, |c, _, _| (c == 4) as u8 * 2);
        let job = Job::parse(&bytes).unwrap();
        let passes = encode_with(&job, v);
        let mut by: HashMap<(usize, i64, u32), u32> = HashMap::new();
        for p in &passes {
            for (_, y, r, _) in decode(v, p, 0) {
                *by.entry((r, y, p.n)).or_default() += 1;
            }
        }
        let mut worst = 0f64;
        for (ri, &r) in ROWS.iter().enumerate() {
            if !matches!(r, HeadRow::WhiteA | HeadRow::WhiteB) {
                continue;
            }
            for y in 0..rows as i64 {
                let (cov, len) = covering(v, r, y);
                for c in &cov[..len] {
                    let got = *by.get(&(ri, y, c.n)).unwrap_or(&0) as f64 / w as f64;
                    let want = 2.0 * c.w as f64 / 75.0;
                    worst = worst.max((got - want).abs());
                }
            }
        }
        assert!(worst <= 0.02, "worst share error {worst}");
    }

    #[test]
    fn double_white_counts_and_pass_ratio() {
        for mk in [k_square, cmyk_white, diagonal] {
            let bytes = mk();
            let normal = check_counts(&bytes, WhiteVolume::Normal);
            let double = check_counts(&bytes, WhiteVolume::Double);
            let ratio = double.len() as f64 / normal.len() as f64;
            // 40/16 = 2.5 asymptotically; short jobs add the ramp passes.
            assert!((2.2..=3.2).contains(&ratio), "{ratio}");
            let feeds = feed_steps(WhiteVolume::Double, &double);
            assert!(feeds.iter().all(|f| f % 2 == 0));
            for p in &double {
                let want = if p.n % 2 == 0 {
                    Direction::Away
                } else {
                    Direction::Toward
                };
                assert_eq!(p.pass.direction, want);
            }
        }
        // Tall job: the ratio approaches 40/16.
        let tall = make_job(64, 6000, |c, x, y| {
            (c == 4 && (8..56).contains(&x) && (10..5990).contains(&y)) as u8 * 2
        });
        let job = Job::parse(&tall).unwrap();
        let (n, d) = (
            encode(&job).len() as f64,
            encode_with(&job, WhiteVolume::Double).len() as f64,
        );
        assert!((d / n - 2.5).abs() < 0.15, "{n} {d}");
    }

    /// FNV-1a of [`Feather::tile`].
    const TILE_HASH: u64 = 0xadcb_b77c_cb71_d349;

    const FINE: WeaveParams = WeaveParams::new(
        WeaveStep::Fine,
        WhiteVolume::Normal,
        PrintDirection::Bidirectional,
    );
    const UNI: WeaveParams = WeaveParams::new(
        WeaveStep::Standard,
        WhiteVolume::Normal,
        PrintDirection::Unidirectional,
    );

    #[test]
    fn feather_step_parameters() {
        // CAPTURE009 §1.1 / §5.1: LEAD = 1444 − STEP, Σw = 91 − STEP.
        assert_eq!(
            (FINE.step_rows(), FINE.lead(), FINE.weight_sum()),
            (16, 1428, 75)
        );
        let std = WeaveParams::default();
        assert_eq!(
            (std.step_rows(), std.lead(), std.weight_sum()),
            (40, 1404, 51)
        );
        assert_eq!(FINE.white_prints(), 1);
        // Double white forces the Fine step whatever the feather.
        for step in WeaveStep::ALL {
            let d = WeaveParams::new(step, WhiteVolume::Double, PrintDirection::Bidirectional);
            assert_eq!((d.step_rows(), d.white_prints()), (16, 2));
        }
        // Only the decoded feather values exist.
        assert_eq!(WeaveStep::from_feather(70), Some(WeaveStep::Standard));
        assert_eq!(WeaveStep::from_feather(100), Some(WeaveStep::Fine));
        assert_eq!(WeaveStep::from_feather(85), None);
        assert_eq!("fine".parse::<WeaveStep>(), Ok(WeaveStep::Fine));
        assert_eq!("70".parse::<WeaveStep>(), Ok(WeaveStep::Standard));
        assert!("90".parse::<WeaveStep>().is_err());
        assert_eq!(
            "uni".parse::<PrintDirection>(),
            Ok(PrintDirection::Unidirectional)
        );
        assert!("sideways".parse::<PrintDirection>().is_err());
        // Burst 2's base rows equal burst 1's (DOUBLE_WHITE golden).
        let got: Vec<i64> = (0..4)
            .map(|n| image_row(FINE, n, 144, HeadRow::K, 0))
            .collect();
        assert_eq!(got, vec![-1284, -1264, -1245, -1235]);
    }

    #[test]
    fn fine_feeds_match_capture_009_burst_2() {
        let ns: Vec<u32> = (0..10).collect();
        assert_eq!(
            feed_steps_for(FINE, &ns),
            vec![100, 96, 50, 92, 90, 66, 102, 50, 102, 0]
        );
        // Standard keeps the PASS_SPEC feeds (CAPTURE009 §1.1 table).
        assert_eq!(
            &feed_steps_for(WeaveParams::default(), &ns)[..8],
            &[222, 216, 172, 214, 212, 186, 224, 170]
        );
        // Unidirectional changes nothing in the feeds (they follow n).
        assert_eq!(
            feed_steps_for(UNI, &ns),
            feed_steps_for(WhiteVolume::Normal, &ns)
        );
    }

    /// The CAPTURE009 job: 2559 × 855 px, 5 channels, inked rows 144..=710
    /// (10 mm patches from Y0 = 144).
    fn capture_009_job() -> Vec<u8> {
        make_job(2559, 855, |c, x, y| {
            if !(144..=710).contains(&y) || x >= 2400 {
                return 0;
            }
            // 10 mm (283 px) patches per channel, all channels across.
            if (x / 283 + c) % 2 == 0 || c == 4 {
                3
            } else {
                2
            }
        })
    }

    #[test]
    fn capture_009_pass_counts_for_both_feathers() {
        let bytes = capture_009_job();
        let job = Job::parse(&bytes).unwrap();
        assert_eq!(first_ink_row(&job), Some(144));
        let std = Weaver::with_volume(&job, WeaveParams::default()).geometry();
        let fine = Weaver::with_volume(&job, FINE).geometry();
        let dbl = Weaver::with_volume(&job, WhiteVolume::Double).geometry();
        // Bursts 3–6: 50 passes; bursts 1–2: 125 passes.
        assert_eq!(std.len(), 50);
        assert_eq!(fine.len(), 125);
        assert_eq!(dbl.len(), 125);
        // Fine and double share the geometry rows (same STEP); only white differs.
        let ns = |g: &[(u32, Pass)]| g.iter().map(|p| p.0).collect::<Vec<_>>();
        assert_eq!(ns(&fine), ns(&dbl));
        assert_eq!(ns(&fine), (0..125).collect::<Vec<_>>());
        let uni = Weaver::with_volume(&job, UNI).geometry();
        assert_eq!(ns(&uni), ns(&std), "uni: same passes, same order");
        assert!(uni.iter().all(|(_, p)| p.direction == Direction::Away));
    }

    #[test]
    fn fine_normal_white_prints_once_with_the_fine_shares() {
        // Every inked pixel once (white once per head row), 5–6 covers.
        for mk in [k_square, cmyk_white, diagonal] {
            let bytes = mk();
            let normal = check_counts(&bytes, WhiteVolume::Normal);
            let fine = check_counts(&bytes, FINE);
            let ratio = fine.len() as f64 / normal.len() as f64;
            assert!((2.2..=3.2).contains(&ratio), "{ratio}");
            assert!(feed_steps(FINE, &fine).iter().all(|f| f % 2 == 0));
        }
        // Per-nozzle shares m·w(q)/75 on a solid block (CAPTURE009 §1.1:
        // measured ≤ 0.03 on the printer; the model holds ±0.02).
        let (w, rows) = (1100, 400);
        let bytes = make_job(w, rows, |c, _, _| if c == 0 || c == 4 { 2 } else { 0 });
        let job = Job::parse(&bytes).unwrap();
        let passes = encode_with(&job, FINE);
        let mut by: HashMap<(usize, i64, u32), u32> = HashMap::new();
        for p in &passes {
            for (_, y, r, _) in decode(FINE, p, 0) {
                *by.entry((r, y, p.n)).or_default() += 1;
            }
        }
        let mut worst = 0f64;
        for (ri, &r) in ROWS.iter().enumerate() {
            if !matches!(r, HeadRow::K | HeadRow::WhiteA | HeadRow::WhiteB) {
                continue;
            }
            for y in 0..rows as i64 {
                let (cov, len) = covering(FINE, r, y);
                assert!((5..=6).contains(&len));
                for c in &cov[..len] {
                    let got = *by.get(&(ri, y, c.n)).unwrap_or(&0) as f64 / w as f64;
                    let want = c.w as f64 / 75.0;
                    worst = worst.max((got - want).abs());
                }
            }
        }
        assert!(worst <= 0.02, "worst share error {worst}");
    }

    #[test]
    fn unidirectional_prints_every_pass_away_with_the_same_dots() {
        for mk in [k_square, cmyk_white] {
            let bytes = mk();
            let job = Job::parse(&bytes).unwrap();
            let y0 = first_ink_row(&job).unwrap();
            let bi = encode_with(&job, WhiteVolume::Normal);
            let uni = encode_with(&job, UNI);
            assert_eq!(bi.len(), uni.len());
            for (b, u) in bi.iter().zip(&uni) {
                assert_eq!(b.n, u.n);
                assert_eq!(u.pass.direction, Direction::Away);
                assert_eq!((b.pass.x0, b.pass.x1), (u.pass.x0, u.pass.x1));
                // Same (x, y, row, value) set: only the column order differs.
                let mut db = decode(WhiteVolume::Normal, b, y0);
                let mut du = decode(UNI, u, y0);
                db.sort();
                du.sort();
                assert_eq!(db, du, "pass {}", b.n);
                if b.n % 2 == 0 {
                    assert_eq!(b.buf, u.buf, "even passes byte-identical");
                }
            }
            check_counts(&bytes, UNI);
        }
    }

    /// Correlation of the pass index n between pixel (yrel, x) and
    /// (yrel + dy, x + dx) of head row r, each row standardized, over
    /// `rows` relative rows and one 544-column period: no encoding needed.
    fn mask_corr(v: WeaveParams, r: HeadRow, rows: i64, dy: i64, dx: u32) -> f64 {
        let n_at = |y: i64, x: u32| {
            let (cov, _) = covering(v, r, y);
            cov[Feather::rank(v, r, y, x % MASK_PERIOD)].n as f64
        };
        let stats = |y: i64| {
            let xs: Vec<f64> = (0..MASK_PERIOD).map(|x| n_at(y, x)).collect();
            let m = xs.iter().sum::<f64>() / xs.len() as f64;
            let sd = (xs.iter().map(|a| (a - m) * (a - m)).sum::<f64>() / xs.len() as f64).sqrt();
            (m, sd.max(1e-9))
        };
        let (mut acc, mut k) = (0.0, 0);
        for y in 0..rows {
            let ((ma, sa), (mb, sb)) = (stats(y), stats(y + dy));
            for x in 0..MASK_PERIOD {
                acc += (n_at(y, x) - ma) / sa * (n_at(y + dy, x + dx) - mb) / sb;
                k += 1;
            }
        }
        acc / k as f64
    }

    /// Strongest DFT line (period ≥ 4 px) of the "printed by the first
    /// covering pass" indicator along one row, as a fraction of its variance;
    /// averaged over `rows` rows. Noise-like ≈ 0.012 (the vendor: 0.011).
    fn mask_tonal(v: WeaveParams, r: HeadRow, rows: i64) -> f64 {
        let w = MASK_PERIOD as usize;
        let mut sum = 0.0;
        for y in 0..rows {
            let s: Vec<f64> = (0..MASK_PERIOD)
                .map(|x| (Feather::rank(v, r, y, x) == 0) as u8 as f64)
                .collect();
            let m = s.iter().sum::<f64>() / w as f64;
            let var: f64 = s.iter().map(|a| (a - m) * (a - m)).sum();
            let mut best = 0f64;
            for k in 1..=w / 4 {
                let (mut re, mut im) = (0.0, 0.0);
                for (x, a) in s.iter().enumerate() {
                    let t = std::f64::consts::TAU * (k * x) as f64 / w as f64;
                    re += (a - m) * t.cos();
                    im += (a - m) * t.sin();
                }
                best = best.max(2.0 * (re * re + im * im) / w as f64);
            }
            sum += best / var;
        }
        sum / rows as f64
    }

    #[test]
    fn blue_noise_tile_rows_are_permutations_and_locked() {
        let t = Feather::tile();
        let w = MASK_PERIOD as usize;
        assert_eq!(t.len(), w * Feather::TILE_ROWS);
        for row in t.chunks(w) {
            let mut seen = vec![false; w];
            for &v in row {
                assert!(!seen[v as usize], "value {v} twice in a tile row");
                seen[v as usize] = true;
            }
        }
        // Deterministic on every platform (integer energies).
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for &v in t {
            for b in v.to_le_bytes() {
                h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
            }
        }
        assert_eq!(h, TILE_HASH, "blue-noise tile changed: {h:#x}");
    }

    /// The vendor's mask (capture 009, `tools/banding/BANDING.md`): in each
    /// row class, the pass choice is anti-correlated with the next column and
    /// with the next nozzle of the same passes (dy = 8), about −0.41 for
    /// both; rows of other classes are uncorrelated; and the pattern along a
    /// row is noise-like, not tonal. The lattice mask had −0.37 / 0.00 and a
    /// tonal strength of 0.16.
    #[test]
    fn feather_mask_is_noise_like_in_the_pass_lattice() {
        for (v, lag1) in [(WeaveParams::default(), -0.41), (FINE, -0.56)] {
            for r in [HeadRow::WhiteA, HeadRow::K] {
                let cx = mask_corr(v, r, 160, 0, 1);
                let cy = mask_corr(v, r, 160, 8, 0);
                assert!((cx - lag1).abs() < 0.06, "{v:?} {r:?} dx=1: {cx}");
                assert!((cy - lag1).abs() < 0.06, "{v:?} {r:?} dy=8: {cy}");
                for dy in 1..8 {
                    let c = mask_corr(v, r, 160, dy, 0);
                    assert!(c.abs() < 0.03, "{v:?} {r:?} dy={dy}: {c}");
                }
                let t = mask_tonal(v, r, 48);
                assert!(t < 0.03, "{v:?} {r:?}: tonal {t}");
            }
        }
    }

    /// The capture-009 RIP job itself (skipped unless `OPENDTF_CAPTURES`
    /// is set; nothing derived from it lives in the repo): 50 passes at
    /// Standard / 125 at Fine as the vendor printed, every pixel once.
    /// The per-dot choice cannot match the vendor's (a fixed table we only
    /// know where captures cover it); `tools/banding/verify.py` compares
    /// the statistics with the vendor's decoded passes.
    #[test]
    fn capture_009_job_encodes_like_the_vendor() {
        let Ok(dir) = std::env::var("OPENDTF_CAPTURES") else {
            eprintln!("OPENDTF_CAPTURES not set: skipped");
            return;
        };
        let path = std::path::Path::new(&dir).join("009/tap-9100/conn-3.c2s.bin");
        let Ok(bytes) = std::fs::read(&path) else {
            eprintln!("{} missing: skipped", path.display());
            return;
        };
        let std = check_counts(&bytes, WhiteVolume::Normal);
        assert_eq!(
            std.iter().map(|p| p.n).collect::<Vec<_>>(),
            (0..50).collect::<Vec<_>>()
        );
        let fine = check_counts(&bytes, FINE);
        assert_eq!(fine.len(), 125);
    }

    #[test]
    fn double_white_is_unchanged_by_the_feather_setting() {
        let bytes = cmyk_white();
        let job = Job::parse(&bytes).unwrap();
        let a = encode_with(&job, WhiteVolume::Double);
        let b = encode_with(
            &job,
            WeaveParams::new(
                WeaveStep::Fine,
                WhiteVolume::Double,
                PrintDirection::Bidirectional,
            ),
        );
        let fa = feed_steps(WhiteVolume::Double, &a);
        assert_eq!(
            passes_hash(&a, &fa),
            passes_hash(&b, &feed_steps(WhiteVolume::Double, &b))
        );
    }

    /// Dumps test jobs and their passes for `tools/weave_check/check.py`.
    /// Run: `WEAVE_DUMP_DIR=… cargo test --release -p opendtf-protocol dump_for_python -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn dump_for_python() {
        let dir = std::env::var("WEAVE_DUMP_DIR").expect("WEAVE_DUMP_DIR");
        let jobs: [JobMaker; 4] = [
            ("k_square", k_square),
            ("cmyk_white", cmyk_white),
            ("diagonal", diagonal),
            ("big_white", big_white),
        ];
        // <name>.passes = normal white volume, <name>.double.passes = double.
        for (name, mk) in jobs {
            let bytes = mk();
            let job = Job::parse(&bytes).unwrap();
            for vol in WhiteVolume::ALL {
                let t = std::time::Instant::now();
                let passes = encode_with(&job, vol);
                let dt = t.elapsed();
                let feeds = feed_steps(vol, &passes);
                println!(
                    "{name} [{vol}]: {}x{} px, {} passes, {} MB of buffers, encode {:.1} ms",
                    job.header.width_px,
                    job.header.rows,
                    passes.len(),
                    passes.iter().map(|p| p.buf.len()).sum::<usize>() / 1_000_000,
                    dt.as_secs_f64() * 1e3
                );
                if name == "big_white" {
                    continue; // timing only
                }
                std::fs::write(format!("{dir}/{name}.job"), &bytes).unwrap();
                let mut out = Vec::new();
                for (p, f) in passes.iter().zip(&feeds) {
                    for v in [p.n, p.pass.x0, p.pass.x1, *f, p.buf.len() as u32] {
                        out.extend_from_slice(&v.to_le_bytes());
                    }
                    out.extend_from_slice(&p.buf);
                }
                let ext = match vol {
                    WhiteVolume::Normal => "passes",
                    WhiteVolume::Double => "double.passes",
                };
                std::fs::write(format!("{dir}/{name}.{ext}"), out).unwrap();
            }
        }
        // 12 × 1 in, all channels, streamed one pass at a time.
        let bytes = make_job(8640, 1440, |c, x, y| {
            [0, 2, 3, 3][(hash(c, x, y) % 4) as usize]
        });
        let job = Job::parse(&bytes).unwrap();
        let t = std::time::Instant::now();
        let (mut np, mut mb) = (0, 0);
        for p in Weaver::new(&job) {
            np += 1;
            mb += p.buf.len();
        }
        println!(
            "wide_stream: 8640x1440 px, {np} passes, {} MB, {:.1} ms",
            mb / 1_000_000,
            t.elapsed().as_secs_f64() * 1e3
        );
    }

    /// Encode an arbitrary layer-A job file for the analysis scripts
    /// (`tools/banding/`): `WEAVE_JOB=<job> WEAVE_OUT=<file>
    /// [WEAVE_STEP=standard|fine WEAVE_WHITE=normal|double WEAVE_DIRECTION=bi|uni]
    /// cargo test --release -p opendtf-protocol dump_job_passes -- --ignored`.
    /// Output: per pass u32 n, x0, x1, direction (0 away, 1 toward home), len,
    /// then len buffer bytes.
    #[test]
    #[ignore]
    fn dump_job_passes() {
        let path = std::env::var("WEAVE_JOB").expect("WEAVE_JOB");
        let out_path = std::env::var("WEAVE_OUT").expect("WEAVE_OUT");
        let env = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| d.to_string());
        let params = WeaveParams::new(
            env("WEAVE_STEP", "standard").parse().unwrap(),
            env("WEAVE_WHITE", "normal").parse().unwrap(),
            env("WEAVE_DIRECTION", "bi").parse().unwrap(),
        );
        let bytes = std::fs::read(&path).unwrap();
        let job = Job::parse(&bytes).unwrap();
        let mut out = Vec::new();
        let mut np = 0;
        for p in Weaver::with_volume(&job, params) {
            let dir = u32::from(p.pass.direction != Direction::Away);
            for v in [p.n, p.pass.x0, p.pass.x1, dir, p.buf.len() as u32] {
                out.extend_from_slice(&v.to_le_bytes());
            }
            out.extend_from_slice(&p.buf);
            np += 1;
        }
        std::fs::write(&out_path, out).unwrap();
        println!("dump_job_passes: {params:?}: {np} passes -> {out_path}");
    }

    #[test]
    fn two_way_alignment_moves_only_the_home_ward_fire_start() {
        use crate::pass::{HOME_ADJUST_MAX, PrintSpeed};
        let bytes = cmyk_white();
        let job = Job::parse(&bytes).unwrap();
        for speed in PrintSpeed::ALL {
            let base = WeaveParams::white(WhiteVolume::Normal).with_speed(speed);
            let plain = encode_with(&job, base);
            for adj in [-7, 9, HOME_ADJUST_MAX, -HOME_ADJUST_MAX] {
                let moved = encode_with(&job, base.with_home_adjust(adj));
                assert_eq!(plain.len(), moved.len());
                let mut toward = 0;
                for (a, b) in plain.iter().zip(&moved) {
                    // The buffers are byte for byte the same: only where
                    // the home-ward pass fires moves.
                    assert_eq!(a.buf, b.buf, "{speed:?} {adj} pass {}", a.n);
                    let shift = match a.pass.direction {
                        Direction::Away => 0,
                        Direction::Toward => {
                            toward += 1;
                            adj
                        }
                    };
                    assert_eq!(b.pass.fire_start(), a.pass.fire_start() + shift);
                    assert_eq!(b.pass.fire_end(), a.pass.fire_end() + shift);
                    assert_eq!(b.pass.pre_roll(), a.pass.pre_roll() + shift);
                    assert_eq!(b.pass.run_out(), a.pass.run_out() + shift);
                }
                assert!(toward > 0);
            }
        }
    }

    #[test]
    fn two_way_alignment_is_clamped() {
        use crate::pass::{HOME_ADJUST_MAX, clamp_home_adjust};
        let v = WeaveParams::default();
        assert_eq!(v.home_adjust, 0);
        assert_eq!(v.with_home_adjust(55).home_adjust, HOME_ADJUST_MAX);
        assert_eq!(v.with_home_adjust(-55).home_adjust, -HOME_ADJUST_MAX);
        assert_eq!(v.with_home_adjust(-3).home_adjust, -3);
        assert_eq!(clamp_home_adjust(21), 20);
        // A pass carrying an out-of-range value still fires within range.
        let job_bytes = cmyk_white();
        let job = Job::parse(&job_bytes).unwrap();
        let p = encode_with(&job, v)
            .into_iter()
            .find(|p| p.pass.direction == Direction::Toward)
            .unwrap()
            .pass;
        let mut wild = p;
        wild.home_adjust = 500;
        assert_eq!(wild.fire_start(), p.fire_start() + HOME_ADJUST_MAX);
    }

    #[test]
    fn every_speed_prints_every_dot_in_both_directions() {
        use crate::pass::PrintSpeed;
        let bytes = cmyk_white();
        let job = Job::parse(&bytes).unwrap();
        let y0 = first_ink_row(&job).unwrap();
        let high = encode_with(&job, WeaveParams::white(WhiteVolume::Normal));
        for speed in PrintSpeed::ALL {
            for dir in PrintDirection::ALL {
                let v = WeaveParams::new(WeaveStep::Standard, WhiteVolume::Normal, dir)
                    .with_speed(speed);
                let passes = check_counts(&bytes, v);
                assert!(passes.iter().all(|p| p.pass.speed == speed));
                if dir == PrintDirection::Bidirectional {
                    // Same passes and dots as High; only the columns move.
                    assert_eq!(passes.len(), high.len());
                    for (a, b) in high.iter().zip(&passes) {
                        assert_eq!((a.n, a.pass.x0, a.pass.x1), (b.n, b.pass.x0, b.pass.x1));
                        let (mut da, mut db) = (decode(v, a, y0), decode(v, b, y0));
                        da.sort();
                        db.sort();
                        assert_eq!(da, db, "{speed:?} pass {}", a.n);
                        if speed != PrintSpeed::High && a.buf.iter().any(|x| *x != 0) {
                            assert_ne!(a.buf, b.buf, "{speed:?}: rows must shift");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn speed_values_are_the_captured_ones() {
        use crate::pass::{DEFAULT_ORIGIN, Pass, PrintSpeed};
        let pass = |speed, direction| Pass {
            x0: 0,
            x1: 21,
            direction,
            origin: DEFAULT_ORIGIN,
            speed,
            home_adjust: 0,
            model: crate::model::PrinterModel::Pro,
        };
        // Home-ward fire start X1 + 3550 / 3548 / 3546: the vendor's High and
        // Low (CAPTURE012 §1.1), Medium live-aligned (+9 on the vendor's 3539);
        // away X0 + 2976 at every speed.
        for (speed, f) in [
            (PrintSpeed::High, 3550),
            (PrintSpeed::Medium, 3548),
            (PrintSpeed::Low, 3546),
        ] {
            assert_eq!(pass(speed, Direction::Toward).fire_start(), 21 + f);
            assert_eq!(pass(speed, Direction::Away).fire_start(), 2976);
        }
        assert_eq!(
            PrintSpeed::ALL.map(|s| s.print_profile().divider),
            [16_058_228, 23_738_412, 34_123_869]
        );
        assert!(
            PrintSpeed::ALL
                .iter()
                .all(|s| s.print_profile().table_len == 1600)
        );
        assert_eq!(
            PrintSpeed::Medium.row_offset(),
            &[0, 65, 249, 499, 315, 564]
        );
        assert_eq!(
            PrintSpeed::Low.row_offset(),
            PrintSpeed::Medium.row_offset()
        );
        assert_eq!(
            PrintSpeed::from_divider(23_738_412),
            Some(PrintSpeed::Medium)
        );
        assert_eq!(PrintSpeed::from_divider(20_000_000), None);
        assert_eq!("Low".parse::<PrintSpeed>(), Ok(PrintSpeed::Low));
        assert!("fast".parse::<PrintSpeed>().is_err());
        assert_eq!(PrintSpeed::default(), PrintSpeed::High);
    }
}
