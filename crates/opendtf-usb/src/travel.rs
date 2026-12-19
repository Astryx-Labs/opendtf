//! Carriage travel calibration (`opendtf travel-test`).
//!
//! The far end of carriage travel has a stop sensor that **latches the
//! printer until a power cycle** somewhere between 13 001 and 13 966 counts
//! (2026-12-18). The test walks the carriage out in small checked steps,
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
/// Position tolerance after a step (counts).
pub const ARRIVE_TOL: i32 = 15;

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

/// What the test needs from the printer.
pub trait TravelIo {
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
    let mut last_clear = None;
    let mut stopped = None;
    for &t in &targets {
        let got = match io.move_to(t) {
            Ok(p) => p,
            Err(e) => {
                stopped = Some(format!("move to {t} failed: {e}"));
                break;
            }
        };
        let st = match io.status() {
            Ok(v) => v,
            Err(e) => {
                stopped = Some(format!("status read at {got} failed: {e}"));
                break;
            }
        };
        if !status_clear(st) {
            stopped = Some(format!("end sensor: 400f={st:#04x} at {got} (target {t})"));
            break;
        }
        if (got - t).abs() > ARRIVE_TOL {
            stopped = Some(format!("carriage stopped at {got}, target {t}"));
            break;
        }
        log(&format!("clear at {got} (400f={st:#04x})"));
        last_clear = Some(got.min(t));
    }
    if let Some(s) = &stopped {
        log(&format!("stopped: {s}"));
    }
    log("bringing the carriage home");
    let returned = io.home_and_cap(log);
    Ok(TravelOutcome {
        last_clear,
        max_travel: last_clear.map(travel_for),
        stopped,
        returned,
    })
}

impl TravelIo for Printer {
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
    }

    impl SimCarriage {
        pub fn at_home(sensor_at: Option<i32>) -> Self {
            Self {
                pos: 4,
                sensor_at,
                latched: false,
                moves: Vec::new(),
                homed: false,
            }
        }
    }

    impl TravelIo for SimCarriage {
        fn position(&mut self) -> Result<i32, String> {
            Ok(self.pos)
        }
        fn status(&mut self) -> Result<u8, String> {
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
            // A small lag past the target, as on the printer.
            let reach = to + 7;
            match self.sensor_at {
                Some(s) if reach >= s => {
                    self.pos = s;
                    self.latched = true;
                }
                _ => self.pos = to + 3,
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
}

#[cfg(test)]
mod tests {
    use super::sim::SimCarriage;
    use super::*;

    #[test]
    fn targets_step_out_and_land_on_to() {
        assert_eq!(
            travel_targets(5, Some(12_900), 13_816, 100).unwrap(),
            vec![
                12_900, 13_000, 13_100, 13_200, 13_300, 13_400, 13_500, 13_600, 13_700, 13_800,
                13_816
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
}
