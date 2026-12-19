//! Manual carriage jog, film feed and "home & cap", for the app's toolbar
//! arrows and `opendtf jog` / `opendtf feed`.
//!
//! Every action is a checked, computed move (never replayed):
//!
//! * **Jog**: pump off and head disarmed first; refused while a motor is busy
//!   or the printer reports a blocking state; planned from the latched,
//!   settled position, which must be plausible; the target is clamped to the
//!   printer's travel limits (from the printer profile) in the requested
//!   direction only; the cap tray goes down to its sensor and is verified
//!   there before the carriage moves; the arrival is checked.
//! * **Feed**: forward only (reverse feeding was never captured), split into
//!   moves of at most [`Y_MAX_FEED_MM`] each, every one confirmed busy → idle
//!   on `0x40A0` before the next starts.
//! * **Home & cap**: tray down if the carriage is out, computed return toward
//!   home, slow park, cap.

use std::time::Duration;

use opendtf_protocol::motion::{
    Direction, Limits, PROFILE_SLOW, XMove, Y_MAX_FEED_MM, YFeed, plan_feed, plan_x_with,
};

use crate::one_pass::PassError;
use crate::printer::Printer;

/// Encoder counts per millimetre (720 counts per inch, PASS_SPEC §3.1).
pub const COUNTS_PER_MM: f64 = 720.0 / 25.4;
/// Jog step choices offered by the app (mm).
pub const JOG_STEPS_MM: [f64; 3] = [5.0, 20.0, 50.0];
/// Longest single jog (mm).
pub const JOG_MAX_MM: f64 = 100.0;
/// Film feed choices offered by the app (mm).
pub const FEED_STEPS_MM: [f64; 3] = [1.0, 5.0, 20.0];
/// Most film one feed action may move (mm).
pub const FEED_MAX_MM: f64 = 200.0;

pub fn mm_to_counts(mm: f64) -> i32 {
    (mm * COUNTS_PER_MM).round() as i32
}

/// Plan a jog of `delta` counts (positive = away from home) from the live
/// position `from`. The target is clamped to `limits` without ever reversing
/// the requested direction; a start outside `limits.plausible` is refused.
pub fn plan_jog(from: i32, delta: i32, limits: &Limits) -> Result<XMove, String> {
    if delta == 0 {
        return Err("jog of 0 mm: nothing to do".into());
    }
    let max = mm_to_counts(JOG_MAX_MM);
    if delta.abs() > max {
        return Err(format!(
            "jog of {:.0} mm: at most {JOG_MAX_MM:.0} mm per move",
            delta.abs() as f64 / COUNTS_PER_MM
        ));
    }
    if from < limits.plausible.0 || from > limits.plausible.1 {
        return Err(format!(
            "carriage position {from} is not plausible ({:?}): is the printer started up? Not moving.",
            limits.plausible
        ));
    }
    let to = (from + delta).clamp(limits.min_target, limits.max_target);
    let same_way = if delta > 0 { to > from } else { to < from };
    if !same_way {
        return Err(format!(
            "the carriage is at {from}, already at the {} limit ({}..={})",
            if delta > 0 { "far" } else { "home-side" },
            limits.min_target,
            limits.max_target
        ));
    }
    let l = Limits {
        max_step: max,
        ..*limits
    };
    plan_x_with(from, to, &l, PROFILE_SLOW).map_err(|e| e.to_string())
}

/// Split a forward feed of `mm` into planned moves of at most
/// [`Y_MAX_FEED_MM`] each (the last one shorter).
pub fn plan_feed_moves(mm: f64) -> Result<Vec<YFeed>, String> {
    if !mm.is_finite() || mm < 0.1 {
        return Err(format!(
            "feed of {mm} mm: forward feeds of 0.1 mm or more only (reverse feeding is not decoded)"
        ));
    }
    if mm > FEED_MAX_MM {
        return Err(format!(
            "feed of {mm} mm: at most {FEED_MAX_MM:.0} mm per action"
        ));
    }
    let mut out = Vec::new();
    let mut left = mm;
    while left > 1e-9 {
        let step = left.min(Y_MAX_FEED_MM);
        // A tail under 0.1 mm joins the previous move's remainder.
        let step = if left - step < 0.1 && left - step > 1e-9 {
            left / 2.0
        } else {
            step
        };
        out.push(plan_feed(step).map_err(|e| e.to_string())?);
        left -= step;
    }
    Ok(out)
}

impl Printer {
    fn ready_for_manual(&mut self, what: &str) -> Result<(), PassError> {
        self.pump_off()?;
        let st = self.read(&[0x400F, 0x40A0])?;
        if st[0] & 0x24 != 0 {
            return Err(PassError::Check(format!(
                "{what} refused: the printer reports a blocking state (400f={:#04x}); cover open?",
                st[0]
            )));
        }
        if st[0] & 0x01 == 0 {
            return Err(PassError::Check(format!(
                "{what} refused: a motor is busy (400f={:#04x})",
                st[0]
            )));
        }
        if st[1] != 0x09 && st[1] != 0x07 {
            return Err(PassError::Check(format!(
                "{what} refused: the feed motor is busy (40a0={:#04x})",
                st[1]
            )));
        }
        Ok(())
    }

    /// Lower the cap tray to its sensor if it is not there, and verify it.
    pub(crate) fn tray_down_verified(
        &mut self,
        log: &mut dyn FnMut(&str),
    ) -> Result<(), PassError> {
        let f = self.read(&[0x400F])?[0];
        let off = self.read(&[0x4A0C])?[0] & 0x02 != 0;
        if off || f & 0x02 == 0 {
            log("lowering the cap tray to its sensor first");
            self.tray_down()?;
        }
        if self.read(&[0x4A0C])?[0] & 0x02 != 0 {
            return Err(PassError::Check(
                "the cap tray is not on its sensor: not moving the carriage".into(),
            ));
        }
        Ok(())
    }

    /// Nudge the carriage by `delta` counts (positive = away from home); see
    /// the module docs. Returns where it stopped. The head is left uncapped:
    /// use [`Printer::home_and_cap`] when done.
    pub fn jog(&mut self, delta: i32, log: &mut dyn FnMut(&str)) -> Result<i32, PassError> {
        self.ready_for_manual("jog")?;
        // Nothing may fire: head drive and fire enables off (no-op when idle).
        self.disarm()?;
        let from = self.wait_settled(Duration::from_millis(200), Duration::from_secs(5))?;
        let m = plan_jog(from, delta, &self.limits()).map_err(PassError::Check)?;
        if m.to != from + delta {
            log(&format!(
                "target {} is outside the travel limits: stopping at {}",
                from + delta,
                m.to
            ));
        }
        self.tray_down_verified(log)?;
        log(&format!(
            "carriage {} {:.1} mm: {from} -> {}",
            if m.direction == Direction::Away {
                "away from home"
            } else {
                "toward home"
            },
            (m.to - from).abs() as f64 / COUNTS_PER_MM,
            m.to
        ));
        let got = self.execute_x(&m)?;
        log(&format!(
            "carriage at {got}; the head is uncapped (Home & cap when done)"
        ));
        Ok(got)
    }

    /// Feed the film forward by `mm` (see the module docs). Returns the motor
    /// steps fed.
    pub fn feed_film(&mut self, mm: f64, log: &mut dyn FnMut(&str)) -> Result<u32, PassError> {
        let moves = plan_feed_moves(mm).map_err(PassError::Check)?;
        self.ready_for_manual("feed")?;
        let mut steps = 0;
        for (i, f) in moves.iter().enumerate() {
            log(&format!(
                "feed {}/{}: {} steps ({:.2} mm)",
                i + 1,
                moves.len(),
                f.steps,
                f.steps as f64 / opendtf_protocol::motion::Y_STEPS_PER_MM
            ));
            if !self.execute_feed(f)? {
                return Err(PassError::Check(format!(
                    "feed {}/{}: the feed motor never reported busy; stopped",
                    i + 1,
                    moves.len()
                )));
            }
            steps += f.steps;
        }
        log(&format!("fed {mm:.1} mm ({steps} steps)"));
        Ok(steps)
    }

    /// Carriage home, parked and capped from wherever a jog left it; pump
    /// off and nothing armed.
    pub fn home_and_cap(&mut self, log: &mut dyn FnMut(&str)) -> Result<i32, PassError> {
        self.ready_for_manual("home & cap")?;
        self.disarm()?;
        let p = self.wait_settled(Duration::from_millis(200), Duration::from_secs(5))?;
        let l = self.limits();
        if p < l.plausible.0 || p > l.plausible.1 {
            return Err(PassError::Check(format!(
                "carriage position {p} is not plausible: not moving"
            )));
        }
        if p.abs() > 15 {
            self.tray_down_verified(log)?;
        }
        self.return_home_and_cap(log)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opendtf_protocol::motion::{Y_STEPS_PER_MM, print_limits};

    #[test]
    fn jog_plans_clamp_in_the_requested_direction_only() {
        let l = print_limits(13_000);
        let m = plan_jog(2, mm_to_counts(50.0), &l).unwrap();
        assert_eq!((m.to, m.direction), (2 + 1417, Direction::Away));
        // Toward home from home: refused, never turned into a move away.
        assert!(plan_jog(2, -mm_to_counts(5.0), &l).is_err());
        assert!(plan_jog(40, -mm_to_counts(5.0), &l).is_err());
        // Clamped at the travel limit, either end.
        assert_eq!(plan_jog(12_900, 1417, &l).unwrap().to, 13_000);
        assert_eq!(plan_jog(100, -1417, &l).unwrap().to, l.min_target);
        assert!(plan_jog(13_000, 142, &l).is_err());
        // Implausible start and oversize jogs.
        assert!(plan_jog(20_000, -142, &l).is_err());
        assert!(plan_jog(-200, 142, &l).is_err());
        assert!(plan_jog(2, mm_to_counts(150.0), &l).is_err());
        assert!(plan_jog(2, 0, &l).is_err());
    }

    #[test]
    fn feeds_are_split_into_moves_of_at_most_5_mm() {
        let m = plan_feed_moves(12.0).unwrap();
        assert_eq!(m.len(), 3);
        assert!(
            m.iter()
                .all(|f| f.steps as f64 <= 5.0 * Y_STEPS_PER_MM + 1.0)
        );
        let total: u32 = m.iter().map(|f| f.steps).sum();
        assert!(
            (total as f64 - 12.0 * Y_STEPS_PER_MM).abs() < 3.0,
            "{total}"
        );
        assert_eq!(plan_feed_moves(5.0).unwrap().len(), 1);
        // 5.05 mm: no 0.05 mm tail move.
        let m = plan_feed_moves(5.05).unwrap();
        assert!(m.iter().all(|f| f.steps as f64 >= 0.1 * Y_STEPS_PER_MM));
        assert!(plan_feed_moves(-1.0).is_err());
        assert!(plan_feed_moves(0.0).is_err());
        assert!(plan_feed_moves(f64::NAN).is_err());
        assert!(plan_feed_moves(FEED_MAX_MM + 1.0).is_err());
    }
}
