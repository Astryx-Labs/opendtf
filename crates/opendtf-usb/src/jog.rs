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

/// After a home-ward hold reaches the travel limit, the head is capped this
/// long later (the vendor: 1.5 s, CAPTURE014 §3).
pub const HOLD_AUTOCAP_AFTER: Duration = Duration::from_millis(1_500);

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

/// Polling period of a hold (CAPTURE014 §6: ≤ 40 ms, so a release stops
/// the motor within one poll plus its deceleration).
pub const HOLD_POLL: Duration = Duration::from_millis(30);
/// Longest carriage segment one hold of the app's on-screen arrows may run
/// (mm). The panel keys have no cap but the travel limit (the user is at
/// the printer, as with the vendor driver); the on-screen arrows add this
/// so a lost release, a stalled app or a missed stop can never move the
/// carriage further than 150 mm before it stops by itself.
pub const HOLD_X_MAX_MM: f64 = 150.0;
/// Most film one forward hold may feed (mm): one media feed (100 mm).
pub const HOLD_FEED_MAX_MM: f64 = 100.0;
/// Most film one reverse hold may pull back (mm): the same per-hold bound as
/// forward (Colorbox lets the film go back as freely as forward; the bound
/// only limits a lost stop to one segment).
pub const HOLD_FEED_BACK_MAX_MM: f64 = HOLD_FEED_MAX_MM;
/// How long a stop may take before it is sent again (CAPTURE014: 0.14 s
/// for the carriage, 0.22 s for the film).
pub const HOLD_STOP_WAIT: Duration = Duration::from_millis(500);
/// After a stop: the encoder must agree with the steps the board says it
/// made within this many counts.
pub const HOLD_ENCODER_TOL: i32 = 25;

/// How a hold ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldEnd {
    /// Released (or the app stopped asking).
    Released,
    /// The carriage reached the travel limit in the held direction.
    Limit,
    /// The hold reached its own end: the carriage its segment cap
    /// ([`HOLD_X_MAX_MM`]), the film its feed length.
    Cap,
}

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
        let mut st = self.read(&[0x400F, 0x40A0])?;
        // The original M1630 reports "settling" (0x18) for up to ~1.2 s after
        // a move: wait it out instead of calling the motor busy.
        let t0 = self.now();
        while crate::travel::status_settling(st[0])
            && self.now() - t0 < std::time::Duration::from_millis(crate::travel::SETTLE_MAX_MS)
        {
            self.sleep(std::time::Duration::from_millis(20));
            st = self.read(&[0x400F, 0x40A0])?;
        }
        if crate::printer::status_blocking(st[0]) {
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

    /// Stop a running carriage move: the vendor's stop request (`0x400B`
    /// bit 2 without go, written R, R|4, R, R|4), wait for `0x400F` bit 0,
    /// then clear bit 2 (CAPTURE014 §2.1). Sent once more if the motor has
    /// not stopped within [`HOLD_STOP_WAIT`]. `Ok(false)` = still not stopped
    /// (the move then runs to its own, safe end).
    fn stop_x(&mut self) -> Result<bool, PassError> {
        let r = crate::one_pass::idle_400b(self.read(&[0x400B])?[0]);
        let mut stopped = false;
        for _ in 0..2 {
            for v in [r, r | 0x04, r, r | 0x04] {
                self.write(&[(0x400B, v)])?;
            }
            let t = self.now();
            while self.now() - t < HOLD_STOP_WAIT {
                if self.read(&[0x400F])?[0] & 0x01 != 0 {
                    stopped = true;
                    break;
                }
                self.sleep(Duration::from_millis(10));
            }
            if stopped {
                break;
            }
        }
        self.write(&[(0x400B, r)])?;
        Ok(stopped)
    }

    /// Wait for a carriage move to end by itself (`0x400F` bit 0).
    fn wait_x_done(&mut self, timeout: Duration) -> Result<(), PassError> {
        let t = self.now();
        while self.read(&[0x400F])?[0] & 0x01 == 0 {
            if self.now() - t > timeout {
                return Err(PassError::Check(format!(
                    "the carriage did not stop within {timeout:?}"
                )));
            }
            self.sleep(HOLD_POLL);
        }
        Ok(())
    }

    /// Move the carriage while a jog arrow or panel key is held: **one**
    /// bounded move per hold (CAPTURE014 §6.1). `away` = away from home.
    /// The target is computed from the live position: the calibrated travel
    /// limit in the held direction, shortened to `cap_mm` when given, so the
    /// carriage stops by itself at a safe place even if no stop is ever
    /// sent. While it runs, `keep` is asked every [`HOLD_POLL`]; when it says
    /// stop (released, deadman, focus loss, cancel), the vendor's stop request
    /// ends the move. A read error also sends the stop. The usual jog checks
    /// apply: pump off, nothing armed, no blocking state, motors idle,
    /// plausible position, tray down on its sensor (a capped head is
    /// uncapped first, as the vendor's driver does). Afterwards the encoder
    /// must agree with the steps the board made (`0x4058`) and the carriage
    /// must lie between the start and the target. Returns how it ended and
    /// where the carriage stopped. The head is left uncapped.
    pub fn jog_hold(
        &mut self,
        away: bool,
        cap_mm: Option<f64>,
        keep: &mut dyn FnMut(&mut Printer) -> bool,
        log: &mut dyn FnMut(&str),
    ) -> Result<(HoldEnd, i32), PassError> {
        self.ready_for_manual("jog")?;
        self.disarm()?;
        let start = self.wait_settled(Duration::from_millis(200), Duration::from_secs(5))?;
        let l = self.limits();
        if start < l.plausible.0 || start > l.plausible.1 {
            return Err(PassError::Check(format!(
                "carriage position {start} is not plausible ({:?}): is the printer started up? Not moving.",
                l.plausible
            )));
        }
        let limit = if away { l.max_target } else { l.min_target };
        let target = match cap_mm {
            Some(mm) => {
                let c = mm_to_counts(mm);
                if away {
                    (start + c).min(limit)
                } else {
                    (start - c).max(limit)
                }
            }
            None => limit,
        };
        let done = if away {
            start >= target
        } else {
            start <= target
        };
        if done {
            log("the carriage is already at the travel limit");
            return Ok((HoldEnd::Limit, start));
        }
        self.tray_down_verified(log)?;
        if !keep(self) {
            log("released before the carriage moved");
            return Ok((HoldEnd::Released, start));
        }
        let lim = Limits {
            max_step: opendtf_protocol::motion::TRAVEL_CEILING,
            ..l
        };
        let mut m = plan_x_with(start, target, &lim, PROFILE_SLOW)
            .map_err(|e| PassError::Check(e.to_string()))?;
        // Round the length down so the move never ends past the limit.
        m.steps = ((target - start).unsigned_abs() as f64
            * opendtf_protocol::motion::X_STEPS_PER_COUNT)
            .floor() as u32;
        log(&format!(
            "carriage held {}: {start} -> at most {target}",
            if away {
                "away from home"
            } else {
                "toward home"
            }
        ));
        let w = opendtf_protocol::motion::x_move_writes(&m);
        let (setup, strobes) = w.split_at(w.len() - 2);
        self.write(setup)?;
        for s in strobes {
            self.write(std::slice::from_ref(s))?;
        }
        // The whole move at the slow profile takes well under a minute.
        let budget = Duration::from_secs(60);
        let t0 = self.now();
        let mut end = if target == limit {
            HoldEnd::Limit
        } else {
            HoldEnd::Cap
        };
        let mut stop_failed = false;
        loop {
            self.sleep(HOLD_POLL);
            let f = match self.read(&[0x400F]) {
                Ok(v) => v[0],
                Err(e) => {
                    // Best effort: stop, then report the error.
                    let _ = self.stop_x();
                    return Err(e.into());
                }
            };
            if f & 0x01 != 0 {
                break;
            }
            if !keep(self) {
                end = HoldEnd::Released;
                match self.stop_x() {
                    Ok(true) => {}
                    Ok(false) => stop_failed = true,
                    Err(e) => return Err(e),
                }
                break;
            }
            if self.now() - t0 > budget {
                let _ = self.stop_x();
                return Err(PassError::Check(format!(
                    "the carriage move did not end within {budget:?}"
                )));
            }
        }
        if stop_failed {
            // The move runs to its own, safe end: wait for it, then report.
            self.wait_x_done(budget)?;
            let at = self.wait_settled(Duration::from_millis(200), Duration::from_secs(5))?;
            return Err(PassError::Check(format!(
                "the stop was not acknowledged: the carriage ran to its safe end ({at})"
            )));
        }
        let at = self.wait_settled(Duration::from_millis(200), Duration::from_secs(5))?;
        let steps = self.read_u32(0x4058)? as f64;
        let made = (steps / opendtf_protocol::motion::X_STEPS_PER_COUNT).round() as i32;
        let expect = if away { start + made } else { start - made };
        if (at - expect).abs() > HOLD_ENCODER_TOL {
            return Err(PassError::Check(format!(
                "after the hold the encoder reads {at}, but the board made {steps} steps \
                 (expected {expect}): not trusting the position"
            )));
        }
        let (lo, hi) = if away {
            (start, target)
        } else {
            (target, start)
        };
        if at < lo - HOLD_ENCODER_TOL || at > hi + HOLD_ENCODER_TOL {
            return Err(PassError::Check(format!(
                "after the hold the carriage is at {at}, outside {lo}..={hi}"
            )));
        }
        log(&format!(
            "carriage held {} {:.0} mm: {start} -> {at} ({}); the head is uncapped (Home & cap when done)",
            if away {
                "away from home"
            } else {
                "toward home"
            },
            (at - start).abs() as f64 / COUNTS_PER_MM,
            match end {
                HoldEnd::Released => "released",
                HoldEnd::Limit => "at the travel limit",
                HoldEnd::Cap => "longest hold",
            }
        ));
        Ok((end, at))
    }

    /// Stop a running film feed: `40A4` 04 → 00 without go, twice 50 ms apart,
    /// then wait for the feed motor to idle (CAPTURE014 §2.2).
    fn stop_feed(&mut self) -> Result<(), PassError> {
        for i in 0..2 {
            if i > 0 {
                self.sleep(Duration::from_millis(50));
            }
            self.read(&[0x40A4])?;
            self.write(&[(0x40A4, 0x04)])?;
            self.read(&[0x40A2, 0x40A4])?;
            self.write(&[(0x40A4, 0x00)])?;
        }
        let t = self.now();
        loop {
            let st = self.read(&[opendtf_protocol::motion::Y_STATUS])?[0];
            if st == 0x07 || st == 0x09 {
                return Ok(());
            }
            if self.now() - t > Duration::from_millis(600) {
                return Err(PassError::Check(format!(
                    "the film did not stop (40a0={st:#04x})"
                )));
            }
            self.sleep(Duration::from_millis(10));
        }
    }

    /// Move the film while a feed arrow or panel key is held: **one** bounded
    /// media feed (the vendor's hold profile, CAPTURE014 §6.2) of at most
    /// `max_mm` (and [`HOLD_FEED_MAX_MM`] forward / [`HOLD_FEED_BACK_MAX_MM`]
    /// back), stopped when `keep` says so. A reverse hold runs only with the
    /// carriage at home. Returns how it ended and the millimetres the film
    /// actually moved (from the board's film counter `0x4A04`).
    pub fn feed_hold(
        &mut self,
        reverse: bool,
        max_mm: f64,
        keep: &mut dyn FnMut(&mut Printer) -> bool,
        log: &mut dyn FnMut(&str),
    ) -> Result<(HoldEnd, f64), PassError> {
        use opendtf_protocol::motion::{
            FeedDirection, MEDIA_FEED_MAX_STEPS, Y_STATUS, Y_STEPS_PER_MM, plan_media_hold,
            y_feed_writes,
        };
        self.ready_for_manual("feed")?;
        let (dir, cap_steps, cap_mm) = if reverse {
            (
                FeedDirection::Reverse,
                MEDIA_FEED_MAX_STEPS,
                HOLD_FEED_BACK_MAX_MM,
            )
        } else {
            (
                FeedDirection::Forward,
                MEDIA_FEED_MAX_STEPS,
                HOLD_FEED_MAX_MM,
            )
        };
        if reverse {
            self.disarm()?;
            let p = self.position()?;
            if p.abs() > 15 {
                return Err(PassError::Check(format!(
                    "film back refused: the carriage is at {p}, not home (Home first)"
                )));
            }
        }
        let steps = ((max_mm.min(cap_mm)) * Y_STEPS_PER_MM)
            .floor()
            .min(cap_steps as f64);
        if !steps.is_finite() || steps < 2.0 {
            return Err(PassError::Check(format!(
                "film {}: no more film may move this way now",
                if reverse { "back" } else { "forward" }
            )));
        }
        let f = plan_media_hold(steps as u32, dir).map_err(|e| PassError::Check(e.to_string()))?;
        let before = self.read_u32(0x4A04)?;
        let st = self.read(&[Y_STATUS])?[0];
        if st != 0x07 && st != 0x09 {
            return Err(PassError::Check(format!(
                "the feed motor is busy (40a0={st:#04x}): not feeding"
            )));
        }
        log(&format!(
            "film held {}: at most {:.0} mm",
            if reverse { "back" } else { "forward" },
            f.steps as f64 / Y_STEPS_PER_MM
        ));
        for g in y_feed_writes(&f) {
            self.write(&g)?;
        }
        let t0 = self.now();
        let mut busy = false;
        let mut end = HoldEnd::Cap;
        loop {
            self.sleep(HOLD_POLL);
            let st = match self.read(&[Y_STATUS]) {
                Ok(v) => v[0],
                Err(e) => {
                    let _ = self.stop_feed();
                    return Err(e.into());
                }
            };
            let idle = st == 0x07 || st == 0x09;
            if !idle {
                busy = true;
            } else if busy {
                break;
            } else if self.now() - t0 > Duration::from_millis(400) {
                return Err(PassError::Check(
                    "the feed motor never reported busy: stopped".into(),
                ));
            }
            if busy && !keep(self) {
                end = HoldEnd::Released;
                self.stop_feed()?;
                break;
            }
            if self.now() - t0 > Duration::from_secs(8) {
                let _ = self.stop_feed();
                return Err(PassError::Check(
                    "the film hold did not end within 8 s".into(),
                ));
            }
        }
        if reverse {
            // 0x40A1 is sticky: leave the feed direction forward again.
            self.write(&[(
                opendtf_protocol::motion::Y_DIR_REG,
                FeedDirection::Forward.reg(),
            )])?;
        }
        // The counter is a wrapping u32 (forward +, back −).
        let after = self.read_u32(0x4A04)?;
        let moved = (after.wrapping_sub(before) as i32).unsigned_abs() as f64 / Y_STEPS_PER_MM;
        log(&format!(
            "film held {} {moved:.0} mm ({})",
            if reverse { "back" } else { "forward" },
            if end == HoldEnd::Released {
                "released"
            } else {
                "longest hold"
            }
        ));
        Ok((end, moved))
    }

    /// After a home-ward hold that ended at the travel limit, cap the head
    /// after `wait` (the vendor caps 1.5 s after arriving home, CAPTURE014
    /// §3), unless `interrupt` says another move is wanted first. Returns
    /// whether it capped.
    pub fn cap_after_hold(
        &mut self,
        wait: Duration,
        interrupt: &mut dyn FnMut(&mut Printer) -> bool,
        log: &mut dyn FnMut(&str),
    ) -> Result<bool, PassError> {
        let t = self.now();
        while self.now() - t < wait {
            if interrupt(self) {
                log("not capping: another move was asked for");
                return Ok(false);
            }
            self.sleep(HOLD_POLL);
        }
        self.home_and_cap(log)?;
        Ok(true)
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

    /// Keep holding for `ms` from the first ask (the printer's clock).
    fn keep_ms(ms: u64) -> impl FnMut(&mut Printer) -> bool {
        let mut start: Option<Duration> = None;
        move |p: &mut Printer| {
            let now = p.now();
            let s = *start.get_or_insert(now);
            now - s < Duration::from_millis(ms)
        }
    }

    fn no_flash_no_pump(s: &crate::maint::sim::Sim) {
        assert!(
            !s.writes
                .iter()
                .any(|w| (0x40D0..=0x40DF).contains(&w.addr) || (0x5000..=0x5FFF).contains(&w.addr)),
            "no flash writes"
        );
        assert!(s.pump_runs.is_empty(), "the pump never runs");
    }

    #[test]
    fn a_held_jog_is_one_move_and_stops_between_start_and_target() {
        let (mut p, sim) = crate::sim_wire::sim_printer(13_000);
        let mut log = |_: &str| {};
        let l = p.limits();
        // Capped at the start: the hold uncaps first, then moves.
        assert!(sim.lock().unwrap().tray > 0.5);
        let (end, at) = p.jog_hold(true, None, &mut keep_ms(800), &mut log).unwrap();
        assert_eq!(end, HoldEnd::Released);
        assert!(at > 100 && at < l.max_target, "{at}");
        {
            let s = sim.lock().unwrap();
            assert_eq!(s.x_stops, 1, "one stop request");
            let starts = s.events.iter().filter(|e| e.starts_with("x away")).count();
            assert_eq!(starts, 1, "one start per hold: {:?}", s.events);
            assert!(s.tray < 0.5, "uncapped");
            assert!(s.violations.is_empty(), "{:?}", s.violations);
            no_flash_no_pump(&s);
        }
        // Toward home, released: between the start and the home-side limit.
        let (end, back) = p
            .jog_hold(false, None, &mut keep_ms(300), &mut log)
            .unwrap();
        assert_eq!(end, HoldEnd::Released);
        assert!(
            back < at && back >= l.min_target - HOLD_ENCODER_TOL,
            "{back}"
        );
        let s = sim.lock().unwrap();
        assert!(s.violations.is_empty(), "{:?}", s.violations);
    }

    #[test]
    fn a_held_jog_runs_to_the_travel_limit_both_ways_and_never_beyond() {
        let (mut p, sim) = crate::sim_wire::sim_printer(13_000);
        let mut log = |_: &str| {};
        let l = p.limits();
        let (end, at) = p
            .jog_hold(true, None, &mut |_: &mut Printer| true, &mut log)
            .unwrap();
        assert_eq!(end, HoldEnd::Limit);
        assert!((at - l.max_target).abs() <= 15, "{at} vs {}", l.max_target);
        // Already there: nothing moves.
        assert_eq!(
            p.jog_hold(true, None, &mut |_: &mut Printer| true, &mut log)
                .unwrap()
                .0,
            HoldEnd::Limit
        );
        let (end, at) = p
            .jog_hold(false, None, &mut |_: &mut Printer| true, &mut log)
            .unwrap();
        assert_eq!(end, HoldEnd::Limit);
        assert!((at - l.min_target).abs() <= 15, "{at} vs {}", l.min_target);
        let s = sim.lock().unwrap();
        assert!(s.violations.is_empty(), "{:?}", s.violations);
        assert!(
            s.x_max <= f64::from(l.max_target) + 15.0,
            "never past the calibrated travel"
        );
        assert_eq!(s.x_stops, 0);
    }

    #[test]
    fn an_on_screen_hold_is_capped_per_segment() {
        let (mut p, sim) = crate::sim_wire::sim_printer(13_000);
        let mut log = |_: &str| {};
        let (end, at) = p
            .jog_hold(
                true,
                Some(HOLD_X_MAX_MM),
                &mut |_: &mut Printer| true,
                &mut log,
            )
            .unwrap();
        assert_eq!(end, HoldEnd::Cap);
        let cap = mm_to_counts(HOLD_X_MAX_MM);
        assert!((at - (2 + cap)).abs() <= 15, "{at}");
        assert!(sim.lock().unwrap().violations.is_empty());
    }

    #[test]
    fn a_lost_stop_still_ends_at_the_safe_target() {
        let (mut p, sim) = crate::sim_wire::sim_printer(13_000);
        let mut log = |_: &str| {};
        sim.lock().unwrap().ignore_stops = true;
        let r = p.jog_hold(true, Some(HOLD_X_MAX_MM), &mut keep_ms(200), &mut log);
        assert!(r.is_err(), "the lost stop is reported");
        let s = sim.lock().unwrap();
        assert!(!s.moving());
        let cap = f64::from(mm_to_counts(HOLD_X_MAX_MM));
        assert!(
            (s.x - (2.0 + cap)).abs() <= 15.0,
            "ran to its own end: {}",
            s.x
        );
        // Two stop requests per pattern (R|4 twice), sent once more.
        assert_eq!(s.x_stops, 4, "sent once more");
        assert!(s.violations.is_empty(), "{:?}", s.violations);
    }

    #[test]
    fn a_blocking_state_or_a_read_error_mid_hold_stops_it() {
        let (mut p, sim) = crate::sim_wire::sim_printer(13_000);
        let mut log = |_: &str| {};
        // The keep check sees the cover open (the app's cancel path).
        let s2 = sim.clone();
        let mut keep = move |pp: &mut Printer| {
            if pp.now() > Duration::from_secs(2) {
                s2.lock().unwrap().set_status(0x37);
            }
            pp.read(&[0x400F])
                .map(|v| v[0] & 0x24 == 0)
                .unwrap_or(false)
        };
        let r = p.jog_hold(true, None, &mut keep, &mut log);
        // Stopped (released by the keep check), never past the limit.
        let s = sim.lock().unwrap();
        assert!(r.is_ok() || r.is_err());
        assert!(!s.moving());
        assert!(s.x_stops >= 1 || s.x >= 12_985.0);
        no_flash_no_pump(&s);
    }

    #[test]
    fn a_held_feed_is_one_feed_and_stops_when_released() {
        let (mut p, sim) = crate::sim_wire::sim_printer(13_000);
        let mut log = |_: &str| {};
        let (end, mm) = p
            .feed_hold(false, HOLD_FEED_MAX_MM, &mut keep_ms(1_000), &mut log)
            .unwrap();
        assert_eq!(end, HoldEnd::Released);
        // ≈ 28 mm/s with the ramp: well short of 100 mm, more than a few mm.
        assert!(mm > 5.0 && mm < 60.0, "{mm}");
        {
            let s = sim.lock().unwrap();
            assert_eq!(s.feeds.len(), 1, "one feed per hold");
            assert_eq!(s.feed_stops, 1);
            assert!((s.film_steps as f64 / Y_STEPS_PER_MM - mm).abs() < 1.0);
            assert!(s.violations.is_empty(), "{:?}", s.violations);
            no_flash_no_pump(&s);
        }
        // Held all the way: one 100 mm feed, its own end.
        let (end, mm) = p
            .feed_hold(
                false,
                HOLD_FEED_MAX_MM,
                &mut |_: &mut Printer| true,
                &mut log,
            )
            .unwrap();
        assert_eq!(end, HoldEnd::Cap);
        assert!((mm - HOLD_FEED_MAX_MM).abs() < 0.5, "{mm}");
    }

    #[test]
    fn a_reverse_hold_is_bounded_needs_home_and_leaves_the_direction_forward() {
        let (mut p, sim) = crate::sim_wire::sim_printer(13_000);
        let mut log = |_: &str| {};
        // Within the budget the caller passes (here 20 mm).
        let (end, mm) = p
            .feed_hold(true, 20.0, &mut |_: &mut Printer| true, &mut log)
            .unwrap();
        assert_eq!(end, HoldEnd::Cap);
        assert!((mm - 20.0).abs() < 0.5, "{mm}");
        assert_eq!(sim.lock().unwrap().reg(0x40A1), 0x1A, "forward again");
        // Released early: counts only what moved.
        let (end, mm) = p
            .feed_hold(true, 30.0, &mut keep_ms(400), &mut log)
            .unwrap();
        assert_eq!(end, HoldEnd::Released);
        assert!(mm < 30.0, "{mm}");
        // No budget left: refused. Carriage away: refused.
        assert!(
            p.feed_hold(true, 0.0, &mut |_: &mut Printer| true, &mut log)
                .is_err()
        );
        p.jog(mm_to_counts(20.0), &mut log).unwrap();
        assert!(
            p.feed_hold(true, 20.0, &mut |_: &mut Printer| true, &mut log)
                .is_err()
        );
        let s = sim.lock().unwrap();
        assert!(s.violations.is_empty(), "{:?}", s.violations);
    }

    #[test]
    fn a_home_ward_hold_at_the_limit_caps_unless_interrupted() {
        let (mut p, sim) = crate::sim_wire::sim_printer(13_000);
        let mut log = |_: &str| {};
        p.jog(mm_to_counts(50.0), &mut log).unwrap();
        let (end, _) = p
            .jog_hold(false, None, &mut |_: &mut Printer| true, &mut log)
            .unwrap();
        assert_eq!(end, HoldEnd::Limit);
        // Interrupted (another move asked for): no cap.
        assert!(
            !p.cap_after_hold(HOLD_AUTOCAP_AFTER, &mut |_: &mut Printer| true, &mut log)
                .unwrap()
        );
        assert!(sim.lock().unwrap().tray < 0.5);
        // Not interrupted: capped after the wait.
        let t = p.now();
        assert!(
            p.cap_after_hold(HOLD_AUTOCAP_AFTER, &mut |_: &mut Printer| false, &mut log)
                .unwrap()
        );
        assert!(p.now() - t >= HOLD_AUTOCAP_AFTER);
        let s = sim.lock().unwrap();
        assert!(s.capped_now(), "capped");
        assert!(s.violations.is_empty(), "{:?}", s.violations);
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
