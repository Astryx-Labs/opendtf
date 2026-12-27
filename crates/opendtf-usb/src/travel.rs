//! Carriage travel calibration (`opendtf travel-test`).
//!
//! The far end of carriage travel: on the M1630 Pro at ≈ 14 055 counts,
//! where the carriage meets the end, bounces back ≈ 60 counts and the board
//! **refuses every move until it's switched off** (the carriage then has to
//! be slid home by hand). 0x400F stayed 0x19 there (`opendtf end-probe`,
//! 2026-12-25); on 2026-12-18 the same lock was seen near 13 966. The test walks the carriage out in small checked steps,
//! reads `0x400F` after every step and stops at the first sign of the end
//! sensor (any value but the resting 0x19 / 0x13; 0x17 was seen at the end)
//! or of a missed target. It then brings the carriage home, parks and caps,
//! and the new travel is `last clear position − TRAVEL_MARGIN`, never above
//! [`TRAVEL_CEILING`].
//!
//! The stepping logic is written against [`TravelIo`] so it runs on the
//! simulator in the tests and the CLI's dry run.

use opendtf_protocol::motion::{
    Limits, PROFILE_SLOW, PROVEN_MAX_TRAVEL, TRAVEL_CEILING, plan_x_with,
};

use crate::printer::Printer;

/// Backed off from the last clear position (the carriage can lag up to
/// ~17 counts past a target).
pub const TRAVEL_MARGIN: i32 = 30;
/// Highest `--to`: the last clear position may be up to here, so the saved
/// travel can reach the ceiling.
pub const TRAVEL_TEST_MAX: i32 = TRAVEL_CEILING + TRAVEL_MARGIN;
/// Step sizes allowed.
pub const STEP_RANGE: (i32, i32) = (10, 500);
/// Default step.
pub const DEFAULT_STEP: i32 = 100;
/// Position tolerance after a short step (counts); longer moves get more
/// ([`opendtf_protocol::motion::arrive_tolerance`]).
pub const ARRIVE_TOL: i32 = 15;
/// The longest hop of the initial approach: each hop is planned from the
/// carriage's live position, so a move that stops short is caught early.
pub const APPROACH_HOP: i32 = 2_000;

/// Moves the test may make: outward steps up to [`TRAVEL_TEST_MAX`], an
/// initial approach no further than the proven-safe 13 000.
pub const TRAVEL_LIMITS: Limits = Limits {
    min_target: 40,
    max_target: TRAVEL_TEST_MAX,
    plausible: (-50, 14_000),
    max_step: PROVEN_MAX_TRAVEL,
};

/// `0x400F` values of a carriage at rest with nothing wrong.
pub fn status_clear(v: u8) -> bool {
    v == 0x19 || v == 0x13
}

/// `0x400F` while the carriage is still moving (0x10) or settling (0x18)
/// after a move. The original M1630 reports 0x18 for 0.08–1.2 s after its
/// carriage stops (Wellprint capture, 2026-12-26) before 0x19 (at rest).
pub fn status_settling(v: u8) -> bool {
    v == 0x10 || v == 0x18
}

/// Longest wait for the settling state to end after a move.
pub const SETTLE_MAX_MS: u64 = 2_000;
const SETTLE_POLL_MS: u64 = 20;

/// `0x400F` once the carriage has settled: read again while it reports
/// moving or settling, up to [`SETTLE_MAX_MS`]. Returns the last value
/// (still a settling one if it never ended; the caller then stops).
pub fn settled_status(io: &mut dyn TravelIo) -> Result<u8, String> {
    let mut v = io.status()?;
    let mut waited = 0;
    while status_settling(v) && waited < SETTLE_MAX_MS {
        io.pause(SETTLE_POLL_MS);
        waited += SETTLE_POLL_MS;
        v = io.status()?;
    }
    Ok(v)
}

/// What the test needs from the printer.
pub trait TravelIo {
    /// Plain wait (between status polls).
    fn pause(&mut self, _ms: u64) {}
    /// Latched carriage position at rest.
    fn position(&mut self) -> Result<i32, String>;
    /// `0x400F`.
    fn status(&mut self) -> Result<u8, String>;
    /// Checked slow move to `to` (tray down first); the settled position.
    fn move_to(&mut self, to: i32) -> Result<i32, String>;
    /// Carriage home, parked, capped; pump off, nothing armed.
    fn home_and_cap(&mut self, log: &mut dyn FnMut(&str)) -> Result<(), String>;
}

/// The positions the test visits, in order: an optional approach to
/// `from` (≤ 13 000), then `step` increments up to `to` (the last step is
/// shortened to land on `to`).
pub fn travel_targets(
    current: i32,
    from: Option<i32>,
    to: i32,
    step: i32,
) -> Result<Vec<i32>, String> {
    if !(STEP_RANGE.0..=STEP_RANGE.1).contains(&step) {
        return Err(format!(
            "--step must be {}..={} counts",
            STEP_RANGE.0, STEP_RANGE.1
        ));
    }
    if !(TRAVEL_LIMITS.min_target..=TRAVEL_TEST_MAX).contains(&to) {
        return Err(format!(
            "--to must be {}..={TRAVEL_TEST_MAX}",
            TRAVEL_LIMITS.min_target
        ));
    }
    if current < TRAVEL_LIMITS.plausible.0 || current > TRAVEL_LIMITS.plausible.1 {
        return Err(format!(
            "carriage at {current}: position not trusted (is the printer started up?)"
        ));
    }
    let mut out = Vec::new();
    let mut at = current;
    if let Some(f) = from {
        if f > PROVEN_MAX_TRAVEL {
            return Err(format!(
                "--from must be at most {PROVEN_MAX_TRAVEL} (the travel proven safe)"
            ));
        }
        if f < TRAVEL_LIMITS.min_target {
            return Err(format!(
                "--from must be at least {}",
                TRAVEL_LIMITS.min_target
            ));
        }
        // The approach in hops of at most APPROACH_HOP (each move is
        // planned from the live position when it runs).
        while f - at > APPROACH_HOP {
            at += APPROACH_HOP;
            out.push(at);
        }
        if f > at {
            out.push(f);
            at = f;
        }
    }
    if to <= at {
        return Err(format!("--to {to} is not beyond the start position {at}"));
    }
    while at < to {
        at = (at + step).min(to);
        out.push(at);
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TravelOutcome {
    /// Furthest position reached with a clear status.
    pub last_clear: Option<i32>,
    /// What stopped the walk early (end sensor, missed target, error).
    pub stopped: Option<String>,
    /// The travel to save, if any position was cleared.
    pub max_travel: Option<i32>,
    /// Result of bringing the carriage home and capping.
    pub returned: Result<(), String>,
}

/// The travel to save for a last clear position.
pub fn travel_for(last_clear: i32) -> i32 {
    (last_clear - TRAVEL_MARGIN).min(TRAVEL_CEILING)
}

/// Walk the carriage out (see the module docs). Always tries to bring it
/// home and cap at the end, whatever happened.
pub fn run_travel_test(
    io: &mut dyn TravelIo,
    from: Option<i32>,
    to: i32,
    step: i32,
    log: &mut dyn FnMut(&str),
) -> Result<TravelOutcome, String> {
    let st = io.status()?;
    if !status_clear(st) {
        return Err(format!(
            "printer is not at rest normally (400f={st:#04x}); run `opendtf init` / power-cycle first"
        ));
    }
    let current = io.position()?;
    let targets = travel_targets(current, from, to, step)?;
    log(&format!(
        "carriage at {current}; {} moves to {to} in {step}-count steps",
        targets.len()
    ));
    Ok(walk(io, current, from.unwrap_or(i32::MIN), &targets, log))
}

/// The in-app walk: one move to `from`, `coarse` steps up to `fine_from`,
/// then `fine` steps to `to`, so a short printer meets its end at most one
/// fine step into a move.
pub fn run_travel_walk(
    io: &mut dyn TravelIo,
    from: i32,
    fine_from: i32,
    coarse: i32,
    fine: i32,
    to: i32,
    log: &mut dyn FnMut(&str),
) -> Result<TravelOutcome, String> {
    if !(STEP_RANGE.0..=STEP_RANGE.1).contains(&fine) || to > TRAVEL_TEST_MAX || fine_from <= from {
        return Err("bad walk: steps or end out of range".into());
    }
    let st = io.status()?;
    if !status_clear(st) {
        return Err(format!(
            "printer is not at rest normally (400f={st:#04x}); switch it off and on first"
        ));
    }
    let current = io.position()?;
    let mut targets = travel_targets(current, Some(from), fine_from, coarse)?;
    let mut at = targets.last().copied().unwrap_or(current);
    while at < to {
        at = (at + fine).min(to);
        targets.push(at);
    }
    log(&format!(
        "carriage at {current}; to {from}, {coarse}-count steps to {fine_from}, then {fine}-count steps to {to}"
    ));
    Ok(walk(io, current, from, &targets, log))
}

/// `clear_from`: positions before it are the approach's hops, not the
/// measurement (a stop there saves nothing, as before the hops).
fn walk(
    io: &mut dyn TravelIo,
    start: i32,
    clear_from: i32,
    targets: &[i32],
    log: &mut dyn FnMut(&str),
) -> TravelOutcome {
    let mut last_clear = None;
    let mut stopped = None;
    // Where the carriage stood before each move (the tolerance scales with
    // the distance).
    let mut prev = start;
    for &t in targets {
        let got = match io.move_to(t) {
            Ok(p) => p,
            Err(e) => {
                stopped = Some(format!("move to {t} failed: {e}"));
                break;
            }
        };
        let st = match settled_status(io) {
            Ok(v) => v,
            Err(e) => {
                stopped = Some(format!("status read at {got} failed: {e}"));
                break;
            }
        };
        if status_settling(st) {
            stopped = Some(format!(
                "the carriage didn't settle within {SETTLE_MAX_MS} ms at {got} (400f={st:#04x})"
            ));
            break;
        }
        if !status_clear(st) {
            stopped = Some(format!("end sensor: 400f={st:#04x} at {got} (target {t})"));
            break;
        }
        let tol = opendtf_protocol::motion::arrive_tolerance(prev, t);
        if (got - t).abs() > tol {
            stopped = Some(format!(
                "carriage stopped at {got}, target {t} (more than {tol} counts off)"
            ));
            break;
        }
        log(&format!("clear at {got} (400f={st:#04x})"));
        if t >= clear_from {
            last_clear = Some(got.min(t));
        }
        prev = got;
    }
    if let Some(s) = &stopped {
        log(&format!("stopped: {s}"));
    }
    log("bringing the carriage home");
    let returned = io.home_and_cap(log);
    TravelOutcome {
        last_clear,
        max_travel: last_clear.map(travel_for),
        stopped,
        returned,
    }
}

impl TravelIo for Printer {
    fn pause(&mut self, ms: u64) {
        self.sleep(std::time::Duration::from_millis(ms));
    }
    fn position(&mut self) -> Result<i32, String> {
        self.wait_settled(
            std::time::Duration::from_millis(200),
            std::time::Duration::from_secs(5),
        )
        .map_err(|e| e.to_string())
    }
    fn status(&mut self) -> Result<u8, String> {
        Ok(self.read(&[0x400F]).map_err(|e| e.to_string())?[0])
    }
    fn move_to(&mut self, to: i32) -> Result<i32, String> {
        self.pump_off().map_err(|e| e.to_string())?;
        let from = TravelIo::position(self)?;
        let m = plan_x_with(from, to, &TRAVEL_LIMITS, PROFILE_SLOW).map_err(|e| e.to_string())?;
        // execute_x lowers the tray first and checks the arrival.
        self.execute_x(&m).map_err(|e| e.to_string())
    }
    fn home_and_cap(&mut self, log: &mut dyn FnMut(&str)) -> Result<(), String> {
        self.return_home_and_cap(log)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

/// `opendtf end-probe`: find where the carriage's travel ends (a sensor or
/// the frame) in tiny checked steps. Its default end: 14 000 was cleared
/// with nothing tripping on 2026-12-25.
pub const PROBE_MAX: i32 = 14_000;
/// The furthest `--to` allowed (≈ 21 mm past 14 000).
pub const PROBE_HARD_MAX: i32 = 14_600;
/// The probe starts here (cleared by the in-app walk on 2026-12-25).
pub const PROBE_FROM: i32 = 13_900;
/// Its step: 5 counts (0.18 mm).
pub const PROBE_STEP: i32 = 5;
/// Moves the probe may make.
pub const PROBE_LIMITS: Limits = Limits {
    min_target: 40,
    max_target: PROBE_HARD_MAX,
    plausible: (-50, PROBE_HARD_MAX + 100),
    max_step: PROBE_HARD_MAX,
};

/// What the end probe needs: [`TravelIo`] plus a move allowed up to
/// [`PROBE_HARD_MAX`].
pub trait ProbeIo: TravelIo {
    fn probe_move_to(&mut self, to: i32) -> Result<i32, String>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeOutcome {
    /// The last position reached with a clear status.
    pub last_clear: Option<i32>,
    /// Where it stopped and why (the sensor, a missed step, an error), or
    /// `None` if it reached its end with nothing tripping.
    pub tripped: Option<(i32, String)>,
    /// `0x400F` after the stop, if it could be read.
    pub status_after: Option<u8>,
    /// Bringing the carriage home and capping.
    pub returned: Result<(), String>,
}

/// [`run_end_probe_to`] from [`PROBE_FROM`] to [`PROBE_MAX`].
pub fn run_end_probe(
    io: &mut dyn ProbeIo,
    log: &mut dyn FnMut(&str),
) -> Result<ProbeOutcome, String> {
    run_end_probe_to(io, PROBE_FROM, PROBE_MAX, log)
}

/// One move to `from` (10 000..=14 000, the distance cleared), then
/// [`PROBE_STEP`] steps to `to` (at most [`PROBE_HARD_MAX`]), reading
/// `0x400F` after each and stopping at the first sign of a sensor or a
/// missed step (the frame); then home and cap. Saves nothing.
pub fn run_end_probe_to(
    io: &mut dyn ProbeIo,
    from: i32,
    to: i32,
    log: &mut dyn FnMut(&str),
) -> Result<ProbeOutcome, String> {
    if !(10_000..=PROBE_MAX).contains(&from) {
        return Err(format!(
            "--from must be 10000..={PROBE_MAX} (the distance cleared)"
        ));
    }
    if to <= from || to > PROBE_HARD_MAX {
        return Err(format!(
            "--to must be above --from and at most {PROBE_HARD_MAX}"
        ));
    }
    let st = io.status()?;
    if !status_clear(st) {
        return Err(format!(
            "printer is not at rest normally (400f={st:#04x}); power-cycle first"
        ));
    }
    let current = io.position()?;
    if current < PROBE_LIMITS.plausible.0 || current > PROBE_LIMITS.plausible.1 {
        return Err(format!("carriage at {current}: position not trusted"));
    }
    let mut targets = Vec::new();
    if current < from {
        targets.push(from);
    }
    let mut at = from.max(current);
    while at < to {
        at = (at + PROBE_STEP).min(to);
        targets.push(at);
    }
    log(&format!(
        "carriage at {current}; to {from}, then {PROBE_STEP}-count steps up to {to}"
    ));
    let mut last_clear = None;
    let mut tripped = None;
    let mut prev = current;
    for &t in &targets {
        let got = match io.probe_move_to(t) {
            Ok(p) => p,
            Err(e) => {
                tripped = Some((t, format!("move to {t} failed: {e}")));
                break;
            }
        };
        let st = match io.status() {
            Ok(v) => v,
            Err(e) => {
                tripped = Some((got, format!("status read failed: {e}")));
                break;
            }
        };
        if !status_clear(st) {
            tripped = Some((
                got,
                format!("end sensor: 400f={st:#04x} at {got} (target {t})"),
            ));
            break;
        }
        let tol = opendtf_protocol::motion::arrive_tolerance(prev, t);
        if (got - t).abs() > tol {
            tripped = Some((got, format!("carriage stopped at {got}, target {t}")));
            break;
        }
        log(&format!("clear at {got} (400f={st:#04x})"));
        last_clear = Some(got.min(t));
        prev = got;
    }
    let status_after = io.status().ok();
    match &tripped {
        Some((_, why)) => log(&format!("stopped: {why}")),
        None => log(&format!("reached {to} with nothing tripping")),
    }
    log("bringing the carriage home and capping");
    let returned = io.home_and_cap(log);
    Ok(ProbeOutcome {
        last_clear,
        tripped,
        status_after,
        returned,
    })
}

impl ProbeIo for Printer {
    fn probe_move_to(&mut self, to: i32) -> Result<i32, String> {
        self.pump_off().map_err(|e| e.to_string())?;
        let from = TravelIo::position(self)?;
        let m = plan_x_with(from, to, &PROBE_LIMITS, PROFILE_SLOW).map_err(|e| e.to_string())?;
        self.execute_x(&m).map_err(|e| e.to_string())
    }
}

/// Simulated carriage with an end sensor (tests and the CLI dry run).
pub mod sim {
    use super::*;

    pub struct SimCarriage {
        pub pos: i32,
        /// The end sensor trips at or beyond this (None = never).
        pub sensor_at: Option<i32>,
        pub latched: bool,
        pub moves: Vec<i32>,
        pub homed: bool,
        /// Status reads after each move that report 0x18 (settling), as the
        /// original M1630 does.
        pub settle_reads: u32,
        settling_left: u32,
        /// How far short a move stops, in millionths of its distance (the
        /// original M1630 stops 0.12–0.20 % short on long moves).
        pub short_ppm: i64,
    }

    impl SimCarriage {
        pub fn at_home(sensor_at: Option<i32>) -> Self {
            Self {
                pos: 4,
                sensor_at,
                latched: false,
                moves: Vec::new(),
                homed: false,
                settle_reads: 0,
                settling_left: 0,
                short_ppm: 0,
            }
        }
    }

    impl TravelIo for SimCarriage {
        fn position(&mut self) -> Result<i32, String> {
            Ok(self.pos)
        }
        fn status(&mut self) -> Result<u8, String> {
            if self.settling_left > 0 && !self.latched {
                self.settling_left -= 1;
                return Ok(0x18);
            }
            Ok(if self.latched {
                0x17
            } else if self.pos <= 15 {
                0x13
            } else {
                0x19
            })
        }
        fn move_to(&mut self, to: i32) -> Result<i32, String> {
            if self.latched {
                return Err("board refuses moves (latched)".into());
            }
            let m = plan_x_with(self.pos, to, &TRAVEL_LIMITS, PROFILE_SLOW)
                .map_err(|e| e.to_string())?;
            self.moves.push(m.to);
            self.settling_left = self.settle_reads;
            // A small lag past the target, as on the printer.
            let reach = to + 7;
            match self.sensor_at {
                Some(s) if reach >= s => {
                    self.pos = s;
                    self.latched = true;
                }
                _ => {
                    let short = ((to - self.pos).abs() as i64 * self.short_ppm / 1_000_000) as i32;
                    self.pos = to + 3 - short * (to - self.pos).signum();
                }
            }
            Ok(self.pos)
        }
        fn home_and_cap(&mut self, _log: &mut dyn FnMut(&str)) -> Result<(), String> {
            if self.latched {
                return Err("board refuses moves: power-cycle the printer".into());
            }
            self.pos = 2;
            self.homed = true;
            Ok(())
        }
    }

    impl ProbeIo for SimCarriage {
        fn probe_move_to(&mut self, to: i32) -> Result<i32, String> {
            if self.latched {
                return Err("board refuses moves (latched)".into());
            }
            let m = plan_x_with(self.pos, to, &PROBE_LIMITS, PROFILE_SLOW)
                .map_err(|e| e.to_string())?;
            self.moves.push(m.to);
            match self.sensor_at {
                Some(s) if to + 7 >= s => {
                    self.pos = s;
                    self.latched = true;
                }
                _ => self.pos = to + 3,
            }
            Ok(self.pos)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::sim::SimCarriage;
    use super::*;

    #[test]
    fn targets_step_out_and_land_on_to() {
        // The approach to 12 900 in hops of at most 2 000, then the steps.
        assert_eq!(
            travel_targets(5, Some(12_900), 13_816, 100).unwrap(),
            vec![
                2_005, 4_005, 6_005, 8_005, 10_005, 12_005, 12_900, 13_000, 13_100, 13_200, 13_300,
                13_400, 13_500, 13_600, 13_700, 13_800, 13_816
            ]
        );
        assert_eq!(
            travel_targets(5, None, 305, 100).unwrap(),
            vec![105, 205, 305]
        );
        // Refusals.
        assert!(
            travel_targets(5, Some(13_100), 13_800, 100).is_err(),
            "from beyond 13 000"
        );
        assert!(
            travel_targets(5, None, 14_000, 100).is_err(),
            "to beyond 13 930"
        );
        assert!(
            travel_targets(5, None, 13_000, 5).is_err(),
            "step too small"
        );
        assert!(
            travel_targets(5, None, 13_000, 900).is_err(),
            "step too big"
        );
        assert!(
            travel_targets(13_200, Some(12_900), 13_100, 100).is_err(),
            "to behind start"
        );
        assert!(
            travel_targets(20_000, None, 13_100, 100).is_err(),
            "implausible start"
        );
    }

    /// Ben's original M1630 stops ~0.16 % short on long moves: the hopped
    /// approach and the scaled tolerance measure it; a real stop (the end)
    /// still ends the walk.
    #[test]
    fn a_printer_that_stops_slightly_short_still_measures() {
        let mut sim = SimCarriage::at_home(None);
        sim.short_ppm = 1_600;
        let mut log = Vec::new();
        let out = run_travel_walk(&mut sim, 10_000, 13_000, 500, 100, 13_600, &mut |l| {
            log.push(l.to_string())
        })
        .unwrap();
        assert!(
            out.stopped.is_none(),
            "{:?}\n{}",
            out.stopped,
            log.join("\n")
        );
        assert!(out.last_clear.unwrap() >= 13_590);
        // No hop of the approach is longer than 2 000 counts.
        let mut at = 4;
        for &m in sim.moves.iter().take_while(|m| **m <= 10_000) {
            assert!(m - at <= APPROACH_HOP, "{at} -> {m}");
            at = m;
        }
        // A carriage stuck halfway is still a stop.
        let mut stuck = SimCarriage::at_home(Some(11_000));
        let out =
            run_travel_walk(&mut stuck, 10_000, 13_000, 500, 100, 13_600, &mut |_| {}).unwrap();
        assert!(out.stopped.is_some());
        assert!(out.last_clear.unwrap() < 11_000);
    }

    #[test]
    fn stops_at_the_first_sign_of_the_end_sensor() {
        let mut sim = SimCarriage::at_home(Some(13_450));
        let mut log = |_: &str| {};
        let out = run_travel_test(&mut sim, Some(12_900), 13_900, 100, &mut log).unwrap();
        // 13 400 is clear (+7 lag = 13 407 < 13 450); 13 500 trips.
        assert_eq!(out.last_clear, Some(13_400));
        assert_eq!(out.max_travel, Some(13_370));
        assert!(out.stopped.unwrap().contains("0x17"));
        assert_eq!(
            *sim.moves.last().unwrap(),
            13_500,
            "no move after the sensor"
        );
        assert!(
            out.returned.is_err(),
            "latched: return is reported, not hidden"
        );
    }

    #[test]
    fn a_settling_carriage_is_waited_for_not_taken_for_the_end() {
        // The original M1630: 0x18 for a while after every move.
        let mut sim = SimCarriage::at_home(None);
        sim.settle_reads = 30; // 30 × 20 ms = 0.6 s
        let mut log = |_: &str| {};
        let out = run_travel_walk(&mut sim, 10_000, 11_500, 100, 30, 11_600, &mut log).unwrap();
        assert!(out.stopped.is_none(), "{:?}", out.stopped);
        assert!(out.last_clear.is_some());
        // Settling that never ends stops the walk with a reason, nothing saved
        // past it.
        let mut sim = SimCarriage::at_home(None);
        sim.settle_reads = 1_000;
        let out = run_travel_walk(&mut sim, 10_000, 11_500, 100, 30, 11_600, &mut log).unwrap();
        assert_eq!(out.last_clear, None);
        assert!(out.stopped.unwrap().contains("didn't settle"));
    }

    #[test]
    fn clean_run_saves_last_clear_minus_margin_and_returns_home() {
        let mut sim = SimCarriage::at_home(None);
        let mut log = |_: &str| {};
        let out = run_travel_test(&mut sim, Some(12_900), 13_816, 100, &mut log).unwrap();
        assert_eq!(out.last_clear, Some(13_816));
        assert_eq!(out.max_travel, Some(13_786));
        assert!(out.stopped.is_none());
        assert!(out.returned.is_ok() && sim.homed);
        // Never above the ceiling.
        let mut sim = SimCarriage::at_home(None);
        let out = run_travel_test(&mut sim, Some(13_000), TRAVEL_TEST_MAX, 100, &mut log).unwrap();
        assert_eq!(out.max_travel, Some(TRAVEL_CEILING));
        assert_eq!(travel_for(20_000), TRAVEL_CEILING);
    }

    #[test]
    fn first_step_failure_saves_nothing_and_bad_start_is_refused() {
        let mut sim = SimCarriage::at_home(Some(12_850));
        let mut log = |_: &str| {};
        let out = run_travel_test(&mut sim, Some(12_900), 13_500, 100, &mut log).unwrap();
        assert_eq!(out.last_clear, None);
        assert_eq!(out.max_travel, None);
        // Latched before the test: refused, nothing moves.
        let mut sim = SimCarriage::at_home(None);
        sim.latched = true;
        assert!(run_travel_test(&mut sim, None, 13_000, 100, &mut log).is_err());
        assert!(sim.moves.is_empty());
    }

    #[test]
    fn the_end_probe_finds_the_sensor_and_never_passes_14_000() {
        let mut c = sim::SimCarriage::at_home(Some(13_950));
        let out = run_end_probe(&mut c, &mut |_| {}).unwrap();
        assert_eq!(c.moves[0], PROBE_FROM);
        assert!(c.moves.iter().all(|m| *m <= PROBE_MAX));
        assert_eq!(out.tripped.as_ref().map(|t| t.0), Some(13_950));
        assert!(out.returned.is_err(), "latched: power-cycle");
        let mut free = sim::SimCarriage::at_home(None);
        let out = run_end_probe(&mut free, &mut |_| {}).unwrap();
        assert_eq!(out.tripped, None);
        assert_eq!(free.moves.iter().max(), Some(&PROBE_MAX));
        assert!(out.returned.is_ok() && free.homed);
    }
}
