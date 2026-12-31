//! Carriage (X) motion: planning and register encoding. Pure, no I/O.
//!
//! Decoded from capture 005 (docs/protocol/PROTOCOL.md §2b). Every move is
//! planned from a **live** position read and refused if the start looks wrong
//! or the target is outside the safe range. Replaying recorded move lengths
//! crashed the carriage into the home end on 2026-12-18; this module exists so
//! that can't happen again.

use thiserror::Error;

/// Signed 32-bit carriage position, little-endian across these four registers.
pub const POSITION_REGS: [u16; 4] = [0x417C, 0x417D, 0x417E, 0x417F];
/// Motor steps per position count ("X gear rate" in the vendor settings file;
/// confirmed in capture 005: 8,314 steps moved the carriage ≈ 4,347 counts).
pub const X_STEPS_PER_COUNT: f64 = 1.8829;

/// Where the carriage may be told to go. The capture saw −9…10,800, with home
/// ≈ 5 and print passes ≤ 6,915. Until the far end is understood, we stay well
/// inside the printing range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Lowest allowed target (keeps clear of the home end stop).
    pub min_target: i32,
    /// Highest allowed target.
    pub max_target: i32,
    /// A start position outside this range means the position is not trusted
    /// (not homed, counter wrapped, board not initialised): refuse to move.
    pub plausible: (i32, i32),
    /// Largest single move, in counts.
    pub max_step: i32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            min_target: 40,
            max_target: 6_500,
            plausible: (-50, 11_000),
            max_step: 600,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Away from home: the position counter increases.
    Away,
    /// Toward home: the position counter decreases.
    Toward,
}

/// Speed profile: acceleration table length (`0x4050`) and divider (`0x405C`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Profile {
    pub table_len: u16,
    pub divider: u32,
}

/// The slowest print-mode profile seen in capture 005 (first move of a job).
pub const PROFILE_SLOW: Profile = Profile {
    table_len: 0x0640,
    divider: 0x024B_C3DC,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct XMove {
    pub from: i32,
    pub to: i32,
    pub direction: Direction,
    pub steps: u32,
    pub profile: Profile,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum MoveError {
    #[error(
        "start position {0} is outside the plausible range {1:?}: is the printer started up and homed? Not moving."
    )]
    ImplausibleStart(i32, (i32, i32)),
    #[error("target {0} is outside the safe range {1}..={2}. Not moving.")]
    TargetOutOfRange(i32, i32, i32),
    #[error("move of {0} counts exceeds the {1}-count single-move limit. Not moving.")]
    TooFar(i32, i32),
    #[error("target equals the current position: nothing to do")]
    NoMove,
}

/// Plan a move from the live position `from` to `to`.
pub fn plan_x(from: i32, to: i32, limits: &Limits) -> Result<XMove, MoveError> {
    plan_x_with(from, to, limits, PROFILE_SLOW)
}

/// Hard compile-time ceiling for any print-job carriage target; no
/// calibration can raise a target above this. On the M1630 Pro the travel
/// ends at ≈ 14 055 counts (`opendtf end-probe`, 2026-12-25: 14 051 cleared,
/// the step to 14 060 bounced back to 13 990 with 0x400F still 0x19). The
/// board then refuses every move until it's switched off, and the carriage
/// must be slid home by hand before switching it on (the "latch" seen near
/// 13 966 on 2026-12-18). 13 900 keeps ≈ 5 mm from that end.
pub const TRAVEL_CEILING: i32 = 13_900;

/// Highest position proven safe on 2026-12-18 (status normal): the default
/// carriage travel until `opendtf travel-test` has calibrated the printer.
pub const PROVEN_MAX_TRAVEL: i32 = 13_000;

/// Default carriage travel when no calibration has been saved: 13 600.
/// The user prints 12.5–12.75 in at the 105 mm margin with Colorbox on this
/// printer, which needs targets up to ≈ 13 595, so the vendor routinely
/// reaches this without the far-end stop (≈ 13 966) tripping. A full 13 in
/// (≈ 13 775) still needs `opendtf travel-test`.
pub const DEFAULT_MAX_TRAVEL: i32 = 13_600;

/// The **ceiling** for print jobs: whole-job moves are allowed, but every
/// target must stay inside it. Do not plan or check a job against it
/// directly: use [`print_limits`] with the printer's calibrated travel
/// (`opendtf_protocol::profile`), which defaults to [`PROVEN_MAX_TRAVEL`].
pub const PRINT_LIMITS: Limits = Limits {
    min_target: 40,
    max_target: TRAVEL_CEILING,
    plausible: (-50, 14_000),
    max_step: TRAVEL_CEILING,
};

/// Print-job limits for a calibrated carriage travel: [`PRINT_LIMITS`] with
/// `max_target = min(max_travel, TRAVEL_CEILING)` (and never below
/// `min_target`, so a bad value can only make the range smaller).
pub fn print_limits(max_travel: i32) -> Limits {
    Limits {
        max_target: max_travel.clamp(PRINT_LIMITS.min_target, TRAVEL_CEILING),
        ..PRINT_LIMITS
    }
}

/// As [`plan_x`], with an explicit speed profile.
pub fn plan_x_with(
    from: i32,
    to: i32,
    limits: &Limits,
    profile: Profile,
) -> Result<XMove, MoveError> {
    if from < limits.plausible.0 || from > limits.plausible.1 {
        return Err(MoveError::ImplausibleStart(from, limits.plausible));
    }
    if to < limits.min_target || to > limits.max_target {
        return Err(MoveError::TargetOutOfRange(
            to,
            limits.min_target,
            limits.max_target,
        ));
    }
    let delta = to - from;
    if delta == 0 {
        return Err(MoveError::NoMove);
    }
    if delta.abs() > limits.max_step {
        return Err(MoveError::TooFar(delta.abs(), limits.max_step));
    }
    Ok(XMove {
        from,
        to,
        direction: if delta > 0 {
            Direction::Away
        } else {
            Direction::Toward
        },
        steps: (delta.unsigned_abs() as f64 * X_STEPS_PER_COUNT).round() as u32,
        profile,
    })
}

const MAIN_CTRL_3: u16 = 0x400B;
const MOTOR_0_CTRL: u16 = 0x40C0;

/// The register writes for a print-mode X move, in the driver's order:
/// profile + length, then `0x400B` = load (bit 2) → start (bit 0) → idle,
/// with bit 1 = away from home and bit 6 = print mode.
pub fn x_move_writes(m: &XMove) -> Vec<(u16, u8)> {
    let dir: u8 = match m.direction {
        Direction::Away => 0x02,
        Direction::Toward => 0x00,
    };
    let mut w = Vec::new();
    w.extend(
        m.profile
            .table_len
            .to_le_bytes()
            .iter()
            .enumerate()
            .map(|(i, b)| (0x4050 + i as u16, *b)),
    );
    w.extend(
        m.profile
            .divider
            .to_le_bytes()
            .iter()
            .enumerate()
            .map(|(i, b)| (0x405C + i as u16, *b)),
    );
    w.extend(
        m.steps
            .to_le_bytes()
            .iter()
            .enumerate()
            .map(|(i, b)| (0x4054 + i as u16, *b)),
    );
    // Motor enable (bit 1 clear). The board powers up with 0x3A (disabled); the
    // driver writes 0x38 in the same transfer as the move (capture 005, 13:32:56).
    w.push((MOTOR_0_CTRL, 0x38));
    w.push((MAIN_CTRL_3, 0x40 | 0x04 | dir));
    w.push((MAIN_CTRL_3, 0x40 | 0x01 | dir));
    w.push((MAIN_CTRL_3, 0x40 | dir));
    w
}

/// How far from its target a carriage move may stop, counts: 15 for short
/// moves (the encoder settles a few counts off; the capture shows ±10), and
/// 0.3 % of the distance for long ones, at most 60. The original M1630 stops
/// 0.12–0.20 % short on long moves, Wellprint's own moves too (Ben's
/// capture: 9 984 for a move to 10 000).
pub fn arrive_tolerance(from: i32, to: i32) -> i32 {
    let d = (to as i64 - from as i64).unsigned_abs() as f64;
    ((0.003 * d).ceil() as i32).clamp(15, 60)
}

/// A positioning move for a printer whose pre-roll moves must be at least
/// `min` counts long (the original M1630: a 280-count move to a pre-roll
/// never ran, ben-r7; Wellprint's shortest pre-roll move is ~900 counts).
///
/// The move from `at` to a pre-roll `to` always goes in the direction that
/// adds run-up (more run-up is harmless: firing is encoder-locked), so the
/// target may go further that way. Returns `(detour, target)`:
/// - the target `to` moved further in the travel direction, so the move
///   (and with `max`, its last hop of at most `max`) is at least `min`
///   long, when that stays inside the limits;
/// - otherwise a detour first, `min` counts the other way (inside the
///   limits), then the target from there;
/// - `(None, to)` when neither fits (or nothing to move).
pub fn short_move_plan(
    at: i32,
    to: i32,
    min: i32,
    max: Option<i32>,
    limits: &Limits,
) -> (Option<i32>, i32) {
    let d = to - at;
    if d == 0 || min <= 0 {
        return (None, to);
    }
    let s = d.signum();
    let inside = |p: i32| (limits.min_target..=limits.max_target).contains(&p);
    // The distance to travel so that every move (and the last hop) is at
    // least `min`.
    let need = |dist: i32| -> i32 {
        let mut dist = dist.max(min);
        if let Some(max) = max.filter(|&m| m > 0)
            && dist > max
        {
            let n = (dist + max - 1) / max;
            let last = dist - (n - 1) * max;
            if last < min {
                dist += min - last;
            }
        }
        dist
    };
    let t = at + s * need(d.abs());
    if inside(t) {
        return (None, t);
    }
    let back = at - s * min;
    if inside(back) {
        let t2 = back + s * need((to - back).abs());
        return (Some(back), if inside(t2) { t2 } else { to });
    }
    (None, to)
}

/// Is `got` close enough to the planned target? See [`arrive_tolerance`].
pub fn arrived(m: &XMove, got: i32) -> bool {
    (got - m.to).abs() <= arrive_tolerance(m.from, m.to)
}

#[cfg(test)]
mod arrive_tests {
    use super::*;

    fn mv(from: i32, to: i32) -> XMove {
        XMove {
            from,
            to,
            direction: if to >= from {
                Direction::Away
            } else {
                Direction::Toward
            },
            steps: 0,
            profile: PROFILE_SLOW,
        }
    }

    #[test]
    fn the_tolerance_scales_with_the_distance() {
        assert_eq!(arrive_tolerance(0, 100), 15, "short moves keep 15");
        assert_eq!(arrive_tolerance(0, 5_000), 15);
        assert_eq!(arrive_tolerance(0, 10_000), 30);
        assert_eq!(arrive_tolerance(10_000, 0), 30, "both directions");
        assert_eq!(arrive_tolerance(0, 30_000), 60, "at most 60");
        // Ben's Measure: 9 984 for a move to 10 000 now arrives…
        assert!(arrived(&mv(4, 10_000), 9_984));
        // …a real miss still doesn't.
        assert!(!arrived(&mv(4, 10_000), 9_960));
        // A short move keeps the old ±15.
        assert!(arrived(&mv(1_000, 1_100), 1_115));
        assert!(!arrived(&mv(1_000, 1_100), 1_084));
    }
}

// ── Film feed (Y) ─────────────────────────────────────────────────────

/// Feed motor steps per millimetre of film ("Y gear rate" in the vendor
/// settings file; the 8-pass weave feeds in capture 005 give ≈5.03 steps per
/// 1/1440-inch row). The settings file says 285.8, but only 286.65 reproduces
/// all 85 weave feeds in capture 005 (tools/pass_analysis).
pub const Y_STEPS_PER_MM: f64 = 286.65;
/// Feed speed divider = this × √steps (every feed in capture 005 matches to
/// within 0.002 %: a constant-acceleration ramp).
pub const Y_DIVIDER_PER_SQRT_STEP: f64 = 1_135_807.6;
/// Longest single feed allowed for now.
pub const Y_MAX_FEED_MM: f64 = 5.0;

/// Film feed direction: `0x40A1` = 0x1A forward, 0x18 reverse (bit 1;
/// CAPTURE009 §3.2: one reverse sample, medium confidence). The register is
/// sticky across jobs, so every feed writes it explicitly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FeedDirection {
    #[default]
    Forward,
    Reverse,
}

impl FeedDirection {
    /// The `0x40A1` value for this direction.
    pub const fn reg(self) -> u8 {
        match self {
            FeedDirection::Forward => 0x1A,
            FeedDirection::Reverse => 0x18,
        }
    }
}

/// `0x40A1` register (feed mode; bit 1 = direction).
pub const Y_DIR_REG: u16 = 0x40A1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct YFeed {
    pub steps: u32,
    pub table_len: u16,
    pub divider: u32,
    pub direction: FeedDirection,
}

#[derive(Debug, Error, PartialEq)]
pub enum FeedError {
    #[error(
        "feed of {0} mm is not allowed: forward feeds between 0.1 and {Y_MAX_FEED_MM} mm only (reverse feeds only as media feeds of at most 60 mm)"
    )]
    OutOfRange(f64),
    #[error(
        "media feed of {0:.2} mm {1:?} is not allowed: forward at most 100 mm, reverse at most 60 mm"
    )]
    MediaOutOfRange(f64, FeedDirection),
}

/// Longest feed between two weave passes (skipped passes can make one feed
/// span several pass heights; the vendor's largest was 1 840 steps).
pub const Y_MAX_PASS_FEED_STEPS: u32 = 3_000;

/// Plan a forward feed of exactly `steps` motor steps (weave feeds).
pub fn plan_feed_steps(steps: u32) -> Result<YFeed, FeedError> {
    if !(2..=Y_MAX_PASS_FEED_STEPS).contains(&steps) {
        return Err(FeedError::OutOfRange(steps as f64 / Y_STEPS_PER_MM));
    }
    let table = (steps / 2).min(600);
    Ok(YFeed {
        steps,
        table_len: table as u16,
        divider: (Y_DIVIDER_PER_SQRT_STEP * (2.0 * table as f64).sqrt()) as u32,
        direction: FeedDirection::Forward,
    })
}

/// Plan a forward film feed of `mm` millimetres.
pub fn plan_feed(mm: f64) -> Result<YFeed, FeedError> {
    if !(0.1..=Y_MAX_FEED_MM).contains(&mm) {
        return Err(FeedError::OutOfRange(mm));
    }
    let steps = (mm * Y_STEPS_PER_MM).round().max(2.0) as u32;
    Ok(YFeed {
        steps,
        table_len: (steps / 2).min(600) as u16,
        // The ramp is sized from the (capped) table, not the length: 11/11 feeds.
        divider: (Y_DIVIDER_PER_SQRT_STEP * (2.0 * (steps / 2).min(600) as f64).sqrt()) as u32,
        direction: FeedDirection::Forward,
    })
}

/// The vendor's feed-divider constant, exactly (CAPTURE009 §4: it lies in
/// [1 135 807.5981, 1 135 807.6); this value fits all 18 (table, divider)
/// pairs). Used for the long media feeds, whose tables (800) make
/// `2·table` a perfect square where 1 135 807.6 gives one too many. The
/// weave feeds keep [`Y_DIVIDER_PER_SQRT_STEP`] so they stay byte-exact
/// with what has been printed so far.
pub const Y_DIVIDER_EXACT: f64 = 1_135_807.599;
/// Longest forward media feed: 100.00 mm = 28 665 steps (the cut's feed,
/// CAPTURE009 §3.1).
pub const MEDIA_FEED_MAX_STEPS: u32 = 28_665;
/// Longest reverse feed: 60.00 mm = 17 199 steps (the cut's pull-back).
pub const MEDIA_RETRACT_MAX_STEPS: u32 = 17_199;
/// Acceleration table cap of media feeds (the vendor's 100 / 60 mm feeds
/// used 800; weave feeds cap at 600).
pub const MEDIA_TABLE_MAX: u32 = 800;

/// Plan a long media feed (the cutter's 100 mm advance and 60 mm pull-back,
/// `opendtf feed --reverse`): table `min(steps/2, 800)`, divider
/// `⌊1 135 807.599 · √(2·table)⌋`. Forward at most [`MEDIA_FEED_MAX_STEPS`],
/// reverse at most [`MEDIA_RETRACT_MAX_STEPS`]. The caller must also keep a
/// reverse feed within what it fed forward (see `opendtf_usb::cutter`).
pub fn plan_media_feed(steps: u32, direction: FeedDirection) -> Result<YFeed, FeedError> {
    let max = match direction {
        FeedDirection::Forward => MEDIA_FEED_MAX_STEPS,
        FeedDirection::Reverse => MEDIA_RETRACT_MAX_STEPS,
    };
    if !(2..=max).contains(&steps) {
        return Err(FeedError::MediaOutOfRange(
            steps as f64 / Y_STEPS_PER_MM,
            direction,
        ));
    }
    let table = (steps / 2).min(MEDIA_TABLE_MAX);
    Ok(YFeed {
        steps,
        table_len: table as u16,
        divider: (Y_DIVIDER_EXACT * (2.0 * table as f64).sqrt()) as u32,
        direction,
    })
}

/// Longest held-arrow film program: 1 000 mm (≈ 36 s at the hold speed).
/// The vendor's is open-ended; this bounds a lost stop.
pub const HOLD_MAX_STEPS: u32 = 286_650;

/// Plan one held-arrow film move (CAPTURE014 §4: the vendor's hold is ONE
/// program, the media profile with an open length, stopped on release; the
/// same both ways). The same single smooth program here, but bounded at
/// [`HOLD_MAX_STEPS`] (1 000 mm) in either direction, so a lost stop ends at
/// the program's end.
pub fn plan_media_hold(steps: u32, direction: FeedDirection) -> Result<YFeed, FeedError> {
    if !(2..=HOLD_MAX_STEPS).contains(&steps) {
        return Err(FeedError::MediaOutOfRange(
            steps as f64 / Y_STEPS_PER_MM,
            direction,
        ));
    }
    let table = (steps / 2).min(MEDIA_TABLE_MAX);
    Ok(YFeed {
        steps,
        table_len: table as u16,
        divider: (Y_DIVIDER_EXACT * (2.0 * table as f64).sqrt()) as u32,
        direction,
    })
}

/// Register writes for a feed, grouped as the driver sends them: settings with
/// load (`0x40A4` = 04) in one transfer, then go (01), then idle (00).
pub fn y_feed_writes(f: &YFeed) -> [Vec<(u16, u8)>; 3] {
    // 0x40A1 is sticky: always written in full (forward 0x1A, reverse 0x18).
    let mut setup = vec![(0x40A4, 0x04), (Y_DIR_REG, f.direction.reg())];
    setup.extend(
        f.table_len
            .to_le_bytes()
            .iter()
            .enumerate()
            .map(|(i, b)| (0x4080 + i as u16, *b)),
    );
    setup.extend(
        f.steps
            .to_le_bytes()
            .iter()
            .enumerate()
            .map(|(i, b)| (0x4084 + i as u16, *b)),
    );
    setup.extend(
        f.divider
            .to_le_bytes()
            .iter()
            .enumerate()
            .map(|(i, b)| (0x408C + i as u16, *b)),
    );
    [setup, vec![(0x40A4, 0x01)], vec![(0x40A4, 0x00)]]
}

/// `0x40A0` reads `0x09` when the feed motor is idle and `0x00` while feeding.
pub const Y_STATUS: u16 = 0x40A0;
pub const Y_IDLE: u8 = 0x09;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_pre_roll_moves_grow_to_the_minimum() {
        let l = Limits {
            min_target: 40,
            max_target: 13_500,
            plausible: (-50, 14_000),
            max_step: 600,
        };
        // ben-r7: at 11 789, pre-roll 12 069 (280 away): goes 900 away.
        assert_eq!(
            short_move_plan(11_789, 12_069, 900, Some(1_000), &l),
            (None, 12_689)
        );
        // Toward home the same way.
        assert_eq!(
            short_move_plan(5_000, 4_800, 900, Some(1_000), &l),
            (None, 4_100)
        );
        // Long enough already: unchanged.
        assert_eq!(
            short_move_plan(1_000, 1_950, 900, Some(1_000), &l),
            (None, 1_950)
        );
        assert_eq!(
            short_move_plan(1_000, 4_000, 900, Some(1_000), &l),
            (None, 4_000)
        );
        // In hops of 1 000: 1 500 would leave a 500 hop; it becomes 1 900.
        assert_eq!(
            short_move_plan(1_000, 2_500, 900, Some(1_000), &l),
            (None, 2_900)
        );
        // No room past the target at the far end: a detour home-ward first.
        assert_eq!(
            short_move_plan(13_200, 13_400, 900, Some(1_000), &l),
            (Some(12_300), 13_400)
        );
        // Nor at the home end.
        assert_eq!(
            short_move_plan(600, 400, 900, Some(1_000), &l),
            (Some(1_500), 400)
        );
        // Nothing to do, or no minimum.
        assert_eq!(short_move_plan(700, 700, 900, None, &l), (None, 700));
        assert_eq!(short_move_plan(700, 750, 0, None, &l), (None, 750));
        // Every planned move is at least the minimum, inside the limits.
        for at in (100..13_400).step_by(397) {
            for to in (100..13_400).step_by(211) {
                let (det, t) = short_move_plan(at, to, 900, Some(1_000), &l);
                let legs: Vec<(i32, i32)> = match det {
                    Some(p) => vec![(at, p), (p, t)],
                    None => vec![(at, t)],
                };
                for (a, b) in legs {
                    assert!((l.min_target..=l.max_target).contains(&b));
                    if a != b {
                        assert!((b - a).abs() >= 900 || to == t, "{at}->{to}: {a}->{b}");
                    }
                }
                // The target never moves against the travel direction.
                if to != at && det.is_none() {
                    assert_eq!((t - at).signum(), (to - at).signum());
                    assert!((t - at).abs() >= (to - at).abs());
                }
            }
        }
    }

    #[test]
    fn plans_a_small_move_away_from_home() {
        let m = plan_x(5, 200, &Limits::default()).unwrap();
        assert_eq!(m.direction, Direction::Away);
        assert_eq!(m.steps, 367); // 195 × 1.8829
    }

    #[test]
    fn refuses_everything_unsafe() {
        let l = Limits::default();
        assert!(matches!(
            plan_x(-500, 200, &l),
            Err(MoveError::ImplausibleStart(..))
        ));
        assert!(
            matches!(plan_x(5, 0, &l), Err(MoveError::TargetOutOfRange(..))),
            "too close to home"
        );
        assert!(matches!(
            plan_x(5, 9_000, &l),
            Err(MoveError::TargetOutOfRange(..))
        ));
        assert!(matches!(
            plan_x(100, 900, &l),
            Err(MoveError::TooFar(800, 600))
        ));
        assert_eq!(plan_x(200, 200, &l), Err(MoveError::NoMove));
    }

    #[test]
    fn feed_matches_the_driver() {
        // Capture 005: len 222 → table 111 (0x6f), divider 0x01023a10.
        let f = YFeed {
            steps: 222,
            table_len: 111,
            divider: (Y_DIVIDER_PER_SQRT_STEP * 222f64.sqrt()).round() as u32,
            direction: FeedDirection::Forward,
        };
        assert!(
            (f.divider as i64 - 0x0102_3A10).abs() < 50,
            "divider {:#x}",
            f.divider
        );
        let [setup, go, idle] = y_feed_writes(&f);
        assert_eq!(&setup[..2], &[(0x40A4, 0x04), (0x40A1, 0x1A)]);
        assert_eq!(&setup[2..4], &[(0x4080, 0x6F), (0x4081, 0x00)]);
        assert_eq!(&setup[4..6], &[(0x4084, 0xDE), (0x4085, 0x00)]);
        assert_eq!((go, idle), (vec![(0x40A4, 0x01)], vec![(0x40A4, 0x00)]));
        // 1 mm ≈ 287 steps; refuses reverse and big feeds.
        assert_eq!(plan_feed(1.0).unwrap().steps, 287);
        assert!(plan_feed(-1.0).is_err() && plan_feed(20.0).is_err());
    }

    #[test]
    fn media_feeds_match_capture_009() {
        // §3.1: +28 665 steps (100.00 mm) and −17 199 (60.00 mm), table 800,
        // divider 45 432 303, 40A1 = 1A / 18.
        let f = plan_media_feed(28_665, FeedDirection::Forward).unwrap();
        assert_eq!((f.table_len, f.divider), (800, 45_432_303));
        let [setup, go, idle] = y_feed_writes(&f);
        assert_eq!(&setup[..2], &[(0x40A4, 0x04), (0x40A1, 0x1A)]);
        assert_eq!(&setup[2..4], &[(0x4080, 0x20), (0x4081, 0x03)]);
        assert_eq!(
            &setup[4..8],
            &[(0x4084, 0xF9), (0x4085, 0x6F), (0x4086, 0), (0x4087, 0)]
        );
        assert_eq!(
            u32::from_le_bytes([setup[8].1, setup[9].1, setup[10].1, setup[11].1]),
            45_432_303
        );
        assert_eq!((go, idle), (vec![(0x40A4, 0x01)], vec![(0x40A4, 0x00)]));
        let r = plan_media_feed(17_199, FeedDirection::Reverse).unwrap();
        assert_eq!((r.table_len, r.divider), (800, 45_432_303));
        assert_eq!(y_feed_writes(&r)[0][1], (0x40A1, 0x18));
        // Limits: 100 mm forward, 60 mm reverse.
        assert!(plan_media_feed(28_666, FeedDirection::Forward).is_err());
        assert!(plan_media_feed(17_200, FeedDirection::Reverse).is_err());
        assert!(plan_media_feed(0, FeedDirection::Reverse).is_err());
        // Table 50 (2·50 = 100, a perfect square): the exact constant.
        let s = plan_media_feed(100, FeedDirection::Forward).unwrap();
        assert_eq!((s.table_len, s.divider), (50, 11_358_075));
        // Print feeds still write 0x1A and keep their dividers.
        assert_eq!(
            y_feed_writes(&plan_feed_steps(222).unwrap())[0][1],
            (0x40A1, 0x1A)
        );
    }

    #[test]
    fn encodes_like_the_driver() {
        // Capture 005, t11: "4050=40 4051=06 405c=dc 405d=c3 405e=4b 405f=02 4054=7a 4055=20 … 400b=46, 43, 42".
        let m = XMove {
            from: 5,
            to: 4_420,
            direction: Direction::Away,
            steps: 0x207A,
            profile: PROFILE_SLOW,
        };
        let w = x_move_writes(&m);
        assert_eq!(&w[..2], &[(0x4050, 0x40), (0x4051, 0x06)]);
        assert_eq!(
            &w[2..6],
            &[
                (0x405C, 0xDC),
                (0x405D, 0xC3),
                (0x405E, 0x4B),
                (0x405F, 0x02)
            ]
        );
        assert_eq!(
            &w[6..10],
            &[
                (0x4054, 0x7A),
                (0x4055, 0x20),
                (0x4056, 0x00),
                (0x4057, 0x00)
            ]
        );
        assert_eq!(
            &w[10..],
            &[
                (0x40C0, 0x38),
                (0x400B, 0x46),
                (0x400B, 0x43),
                (0x400B, 0x42)
            ]
        );
        let back = XMove {
            direction: Direction::Toward,
            ..m
        };
        assert_eq!(
            &x_move_writes(&back)[11..],
            &[(0x400B, 0x44), (0x400B, 0x41), (0x400B, 0x40)]
        );
    }
}
