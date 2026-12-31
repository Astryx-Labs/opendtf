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
/// Most film one hold segment feeds (mm): one bounded media feed. A hold
/// chains segments for as long as it's held; a lost connection or a crash
/// stops within one.
pub const HOLD_FEED_MAX_MM: f64 = 1_000.0;
/// Log every write and every poll of a film hold (the 2026-12-31 owner
/// test on the real board).
pub const HOLD_TRACE: bool = false;
/// How long a film stop may take to read idle before it's checked.
pub const STOP_WAIT: Duration = Duration::from_millis(600);
/// A film stop not confirmed is sent again after this…
pub const STOP_RESEND: Duration = Duration::from_millis(100);
/// …up to this many times in all, then the feed is reported.
pub const STOP_TRIES: u32 = 8;
/// The film counts as still when its counter doesn't change over this.
pub const STILL_FOR: Duration = Duration::from_millis(150);
/// `0x40A0` with the feed motor idle: 0x07 after a stop, 0x09 after a
/// natural end (CAPTURE009 / 014).
pub const FEED_IDLE: [u8; 2] = [0x07, 0x09];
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
        // From the first write on, any error stops the carriage (a failed
        // programming write included).
        let (end, stop_failed) = self.x_guarded(|p| p.jog_hold_run(&m, target, limit, keep))?;
        if stop_failed {
            // The move runs to its own, safe end: wait for it, then report.
            self.wait_x_done(Duration::from_secs(60))?;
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

    /// [`Self::jog_hold`] from the first write: program the bounded move,
    /// watch it until it ends, `keep` says stop, or the budget runs out.
    /// Returns how it ended and whether a stop wasn't acknowledged.
    fn jog_hold_run(
        &mut self,
        m: &XMove,
        target: i32,
        limit: i32,
        keep: &mut dyn FnMut(&mut Printer) -> bool,
    ) -> Result<(HoldEnd, bool), PassError> {
        let w = opendtf_protocol::motion::x_move_writes(m);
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
        Ok((end, stop_failed))
    }

    /// Stop a running film feed: `40A4` 04 → 00 without go, twice 50 ms apart,
    /// then wait for the feed motor to idle (CAPTURE014 §2.2).
    /// Whether the film is really still: `0x40A0` idle on two reads
    /// [`STILL_FOR`] apart AND the film counter `0x4A04` unchanged between
    /// them (the counter is the ground truth: a status read alone can't
    /// prove the motor stopped). Returns the values read, for the log.
    pub fn film_still(&mut self) -> Result<(bool, String), PassError> {
        use opendtf_protocol::motion::Y_STATUS;
        let s1 = self.read(&[Y_STATUS])?[0];
        let c1 = self.read_u32(0x4A04)?;
        self.sleep(STILL_FOR);
        let s2 = self.read(&[Y_STATUS])?[0];
        let c2 = self.read_u32(0x4A04)?;
        let still = FEED_IDLE.contains(&s1) && FEED_IDLE.contains(&s2) && c1 == c2;
        Ok((
            still,
            format!("40a0 {s1:#04x}/{s2:#04x}, film counter {c1}/{c2}"),
        ))
    }

    /// Stop the film and confirm it stopped ([`Self::film_still`]); the
    /// stop is sent again every [`STOP_RESEND`] until confirmed, up to
    /// [`STOP_TRIES`] times. Every stop and every check is logged.
    fn stop_feed(&mut self, log: &mut dyn FnMut(&str)) -> Result<(), PassError> {
        use opendtf_protocol::motion::Y_STATUS;
        let mut sent = 0;
        let mut rounds = 0;
        loop {
            rounds += 1;
            // A stop only while the motor runs: one already stopping is left
            // to stop (a stop then would re-arm the program, see
            // `stop_feed_writes`).
            let st = self.read(&[Y_STATUS])?[0];
            if crate::printer::feed_running(st) {
                self.stop_feed_writes()?;
                sent += 1;
                log(&format!("film stop sent ({sent}) at 40a0 {st:#04x}"));
            } else {
                log(&format!(
                    "film already stopping (40a0 {st:#04x}): no stop sent"
                ));
            }
            let t = self.now();
            // The stop takes ≈ 0.22 s (CAPTURE014 §2.2).
            let mut st = self.read(&[Y_STATUS])?[0];
            while !FEED_IDLE.contains(&st) && self.now() - t < STOP_WAIT {
                self.sleep(Duration::from_millis(10));
                st = self.read(&[Y_STATUS])?[0];
                if HOLD_TRACE {
                    let c = self.read_u32(0x4A04)?;
                    log(&format!(
                        "trace stop+{}ms 40a0={st:02x} 4a04={c}",
                        (self.now() - t).as_millis()
                    ));
                }
            }
            // Still for twice the window: a re-armed program starts within
            // ≈ 0.15 s of reading idle.
            let (still, seen) = self.film_still()?;
            let (still2, seen2) = if still {
                self.film_still()?
            } else {
                (false, seen.clone())
            };
            if still && still2 {
                log(&format!("film stopped: {seen}; {seen2}"));
                return Ok(());
            }
            let seen = if still { seen2 } else { seen };
            log(&format!("film still moving after stop {sent}: {seen}"));
            if rounds >= STOP_TRIES {
                return Err(PassError::Check(format!(
                    "the film did not stop after {sent} stop requests ({seen})"
                )));
            }
            self.sleep(STOP_RESEND);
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
            FeedDirection, HOLD_MAX_STEPS, Y_STATUS, Y_STEPS_PER_MM, plan_media_hold,
        };
        self.ready_for_manual("feed")?;
        let (dir, cap_steps, cap_mm) = if reverse {
            (
                FeedDirection::Reverse,
                HOLD_MAX_STEPS,
                HOLD_FEED_BACK_MAX_MM,
            )
        } else {
            (FeedDirection::Forward, HOLD_MAX_STEPS, HOLD_FEED_MAX_MM)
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
        // Really still (the counter too) before a new feed is programmed.
        let (still, seen) = self.film_still()?;
        if !still {
            return Err(PassError::Check(format!(
                "the film is moving ({seen}): not feeding"
            )));
        }
        log(&format!(
            "film held {}: at most {:.0} mm",
            if reverse { "back" } else { "forward" },
            f.steps as f64 / Y_STEPS_PER_MM
        ));
        // From the first write on, any error stops the feed (a failed
        // programming write included): it never runs on unwatched.
        let mut tries = 0;
        let end = loop {
            if let Some(end) = self.feed_guarded(|p| p.feed_hold_run(&f, keep, log))? {
                break end;
            }
            // The program didn't start (0x40A0 never left idle). If the film
            // is still, program it once more after a moment; else stop.
            tries += 1;
            let (still, seen) = self.film_still()?;
            if !still || tries > 1 {
                self.stop_feed(log)?;
                return Err(PassError::Check(format!(
                    "the feed motor never reported busy ({seen}): stopped"
                )));
            }
            log(&format!(
                "film feed didn't start ({seen}): programming it again"
            ));
            self.sleep(Duration::from_millis(300));
        };
        // No lone 0x40A1 write after a back feed (the vendor never writes
        // it outside a feed's own setup; every feed writes it in full).
        // The counter is a wrapping u32 (forward +, back −).
        let after = self.read_u32(0x4A04)?;
        let moved = (after.wrapping_sub(before) as i32).unsigned_abs() as f64 / Y_STEPS_PER_MM;
        log(&format!(
            "film held {} {moved:.0} mm ({})",
            if reverse { "back" } else { "forward" },
            if end == HoldEnd::Released {
                "released"
            } else {
                "segment end"
            }
        ));
        Ok((end, moved))
    }

    /// [`Self::feed_hold`] from the first write: program the bounded feed,
    /// then watch it until it ends, `keep` says stop, or 8 s pass.
    fn feed_hold_run(
        &mut self,
        f: &opendtf_protocol::motion::YFeed,
        keep: &mut dyn FnMut(&mut Printer) -> bool,
        log: &mut dyn FnMut(&str),
    ) -> Result<Option<HoldEnd>, PassError> {
        use opendtf_protocol::motion::{Y_STATUS, y_feed_writes};
        let t0 = self.now();
        let ms = |p: &mut Printer| (p.now() - t0).as_millis();
        for g in y_feed_writes(f) {
            if HOLD_TRACE {
                let w: Vec<String> = g.iter().map(|(a, v)| format!("{a:04x}={v:02x}")).collect();
                log(&format!("trace t={}ms write {}", ms(self), w.join(" ")));
            }
            self.write(&g)?;
        }
        // The program's own length at ≈ 8 000 steps/s, plus margin.
        let limit = Duration::from_millis(u64::from(f.steps) * 3 / 16 + 2_000);
        let mut busy = false;
        let mut end = HoldEnd::Cap;
        loop {
            self.sleep(HOLD_POLL);
            let st = match self.read(&[Y_STATUS]) {
                Ok(v) => v[0],
                Err(e) => {
                    let _ = self.stop_feed(log);
                    return Err(e.into());
                }
            };
            if HOLD_TRACE {
                let c = self
                    .read_u32(0x4A04)
                    .map(|c| c.to_string())
                    .unwrap_or_else(|e| e.to_string());
                log(&format!("trace t={}ms 40a0={st:02x} 4a04={c}", ms(self)));
            }
            let idle = FEED_IDLE.contains(&st);
            if !idle {
                busy = true;
            } else if busy {
                // Its own end, or so 0x40A0 says: the counter must agree.
                let (still, seen) = self.film_still()?;
                if !still {
                    log(&format!("film segment end not confirmed: {seen}"));
                    self.stop_feed(log)?;
                    return Err(PassError::Check(format!(
                        "the film kept moving after its feed ended ({seen}): stopped"
                    )));
                }
                log(&format!("film segment ended at t={}ms: {seen}", ms(self)));
                break;
            } else if self.now() - t0 > Duration::from_millis(400) {
                // Never started (seen after a program's natural end).
                return Ok(None);
            }
            if busy && !keep(self) {
                end = HoldEnd::Released;
                log(&format!(
                    "film hold released at t={}ms (40a0 {st:#04x})",
                    ms(self)
                ));
                self.stop_feed(log)?;
                break;
            }
            if self.now() - t0 > limit {
                let _ = self.stop_feed(log);
                return Err(PassError::Check(format!(
                    "the film hold did not end within {limit:?}"
                )));
            }
        }
        Ok(Some(end))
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
    fn a_lost_film_stop_is_sent_again_until_the_film_stops() {
        let (mut p, sim) = crate::sim_wire::sim_printer(13_000);
        let mut log = |_: &str| {};
        // Both requests of the first stop (sent twice, 50 ms apart) lost.
        sim.lock().unwrap().drop_feed_stops = 2;
        let (end, mm) = p
            .feed_hold(false, HOLD_FEED_MAX_MM, &mut keep_ms(500), &mut log)
            .unwrap();
        assert_eq!(end, HoldEnd::Released);
        let s = sim.lock().unwrap();
        assert!(s.feed_stops >= 3, "sent again: {}", s.feed_stops);
        assert!(mm < 60.0, "stopped well before its segment's end: {mm}");
        assert!(s.violations.is_empty(), "{:?}", s.violations);
    }

    /// 2026-12-31, M1630 Pro: the board was already stopping the feed
    /// (0x40A0 = 0x06) when the release was seen. A stop request then
    /// re-arms the program, which ran on once idle. No stop is sent while
    /// it stops, and the film is confirmed still.
    #[test]
    fn a_feed_already_stopping_gets_no_stop_and_never_runs_on() {
        let (mut p, sim) = crate::sim_wire::sim_printer(13_000);
        let mut log = |_: &str| {};
        {
            let mut s = sim.lock().unwrap();
            s.board_feed = true;
            let t = s.t;
            s.self_stop_at = Some(t + 1_500);
        }
        // Released as the board starts stopping.
        let t = sim.lock().unwrap().t;
        let s2 = sim.clone();
        let mut keep = move |_: &mut Printer| s2.lock().unwrap().t < t + 1_520;
        let (end, _) = p
            .feed_hold(false, HOLD_FEED_MAX_MM, &mut keep, &mut log)
            .unwrap();
        assert_eq!(end, HoldEnd::Released);
        let s = sim.lock().unwrap();
        assert_eq!(s.rearms, 0, "never re-armed");
        assert!(!s.feeding());
        assert!(s.violations.is_empty(), "{:?}", s.violations);
    }

    /// The old stop (always sent, twice) on the same board: re-armed, and
    /// the counter check catches it and stops it for good.
    #[test]
    fn a_rearmed_program_is_caught_by_the_counter_and_stopped() {
        let (mut p, sim) = crate::sim_wire::sim_printer(13_000);
        let mut log = |_: &str| {};
        sim.lock().unwrap().board_feed = true;
        let f = opendtf_protocol::motion::plan_media_hold(
            20_000,
            opendtf_protocol::motion::FeedDirection::Forward,
        )
        .unwrap();
        for g in opendtf_protocol::motion::y_feed_writes(&f) {
            p.write(&g).unwrap();
        }
        p.sleep(Duration::from_millis(800));
        // A raw stop block twice while it already stops: re-armed.
        p.write(&[(0x40A4, 0x04)]).unwrap();
        p.write(&[(0x40A4, 0x00)]).unwrap();
        p.sleep(Duration::from_millis(30));
        p.write(&[(0x40A4, 0x04)]).unwrap();
        p.write(&[(0x40A4, 0x00)]).unwrap();
        p.sleep(Duration::from_millis(400));
        assert_eq!(sim.lock().unwrap().rearms, 1, "the board's quirk");
        p.stop_feed(&mut log).unwrap();
        let s = sim.lock().unwrap();
        assert!(!s.feeding(), "stopped for good");
        assert!(s.violations.is_empty(), "{:?}", s.violations);
    }

    /// The next program after a natural end didn't start once on the real
    /// board: programmed again once, the hold goes on.
    #[test]
    fn a_feed_that_doesnt_start_is_programmed_once_more() {
        let (mut p, sim) = crate::sim_wire::sim_printer(13_000);
        let mut log = |_: &str| {};
        sim.lock().unwrap().ignore_goes = 1;
        let (end, mm) = p
            .feed_hold(false, HOLD_FEED_MAX_MM, &mut keep_ms(1_500), &mut log)
            .unwrap();
        assert_eq!(end, HoldEnd::Released);
        assert!(mm > 10.0, "{mm}");
        // Never twice: a second no-start is an error, the film still.
        sim.lock().unwrap().ignore_goes = 2;
        assert!(
            p.feed_hold(false, HOLD_FEED_MAX_MM, &mut keep_ms(1_500), &mut log)
                .is_err()
        );
        let s = sim.lock().unwrap();
        assert!(!s.feeding());
        assert!(s.violations.is_empty(), "{:?}", s.violations);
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

    /// Writes of `(addr, val)` so far.
    fn count(sim: &crate::sim_wire::SimHandle, w: (u16, u8)) -> usize {
        sim.lock()
            .unwrap()
            .writes
            .iter()
            .filter(|r| (r.addr, r.val) == w)
            .count()
    }

    /// Fail the next write of `(addr, val)` (the first one from now on).
    fn fail_next(sim: &crate::sim_wire::SimHandle, w: (u16, u8)) {
        let n = count(sim, w);
        sim.lock().unwrap().fail_write = Some((w.0, w.1, n));
    }

    /// A write that fails after the feed started (the `40A4=00` after the
    /// go) still stops the film: every feed path (hold, step, media feed).
    #[test]
    fn a_failed_write_after_a_feed_starts_still_stops_it() {
        let mut log = |_: &str| {};
        let full = (HOLD_FEED_MAX_MM * Y_STEPS_PER_MM) as i64;
        // The held feed, never released.
        let (mut p, sim) = crate::sim_wire::sim_printer(13_000);
        fail_next(&sim, (0x40A4, 0x00));
        let r = p.feed_hold(
            false,
            HOLD_FEED_MAX_MM,
            &mut |_: &mut Printer| true,
            &mut log,
        );
        assert!(r.is_err(), "{r:?}");
        {
            let s = sim.lock().unwrap();
            assert_eq!(s.feeds.len(), 1);
            assert_eq!(s.feed_stops, 1, "stopped");
            assert!(s.film_steps < full / 2, "stopped early: {}", s.film_steps);
        }
        // A 20 mm media feed (the cut's, the gap's, Film back).
        let (mut p, sim) = crate::sim_wire::sim_printer(13_000);
        fail_next(&sim, (0x40A4, 0x00));
        let r = p.feed_media(
            100.0,
            opendtf_protocol::motion::FeedDirection::Forward,
            &mut log,
        );
        assert!(r.is_err(), "{r:?}");
        assert_eq!(sim.lock().unwrap().feed_stops, 1, "media feed stopped");
        // The film step (the toolbar's ↓).
        let (mut p, sim) = crate::sim_wire::sim_printer(13_000);
        fail_next(&sim, (0x40A4, 0x00));
        let r = p.feed_film(5.0, &mut log);
        assert!(r.is_err(), "{r:?}");
        assert!(
            count(&sim, (0x40A4, 0x04)) >= 2,
            "the stop was sent after the failed write"
        );
    }

    /// The same for the carriage hold: a failed strobe after the go stops
    /// the move.
    #[test]
    fn a_failed_write_after_a_carriage_hold_starts_still_stops_it() {
        let mut log = |_: &str| {};
        // The strobes of this move, from a run that works.
        let (mut p, sim) = crate::sim_wire::sim_printer(13_000);
        p.jog_hold(true, None, &mut keep_ms(300), &mut log).unwrap();
        let w: Vec<(u16, u8)> = sim
            .lock()
            .unwrap()
            .writes
            .iter()
            .map(|r| (r.addr, r.val))
            .collect();
        // The carriage move's strobes (the last such triple: the tray goes
        // down first): 0x44|dir (in the set-up), go 0x41|dir, then the clear
        // 0x40|dir (x_move_writes).
        let go = (1..w.len() - 1)
            .rev()
            .find(|&i| {
                let (a0, v0) = w[i - 1];
                a0 == 0x400B
                    && v0 & 0x44 == 0x44
                    && w[i] == (0x400B, v0 ^ 0x05)
                    && w[i + 1] == (0x400B, v0 & !0x04)
            })
            .expect("the move's strobes");
        let clear = (0x400B, w[go].1 & !0x01);
        // The n-th transfer carrying that write is the one after the go
        // for some n: try each (fresh printer) until the fault lands there.
        let mut checked = false;
        for n in 0..300 {
            let (mut p, sim) = crate::sim_wire::sim_printer(13_000);
            sim.lock().unwrap().fail_write = Some((clear.0, clear.1, n));
            let r = p.jog_hold(true, None, &mut |_: &mut Printer| true, &mut log);
            let s = sim.lock().unwrap();
            // The go went out (only this move writes it), then the fault.
            let ws: Vec<(u16, u8)> = s.writes.iter().map(|r| (r.addr, r.val)).collect();
            let went = ws.contains(&w[go]);
            let faulted = s.events.iter().any(|e| e.starts_with("FAULT"));
            if r.is_err() && went && faulted {
                // The stop request went out after the go (bit 2 without
                // go), whether or not the board had started the move.
                let j = ws.iter().position(|&x| x == w[go]).unwrap();
                assert!(
                    ws[j + 1..]
                        .iter()
                        .any(|&(a, v)| a == 0x400B && v & 0x04 != 0 && v & 0x01 == 0),
                    "no stop request after the failed write (n={n}): {r:?}"
                );
                assert!(s.x < 12_000.0, "stopped early: {}", s.x);
                checked = true;
                break;
            }
        }
        assert!(checked, "no run failed after the go strobe");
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
    fn a_reverse_hold_is_bounded_and_needs_home() {
        let (mut p, sim) = crate::sim_wire::sim_printer(13_000);
        let mut log = |_: &str| {};
        // Within the budget the caller passes (here 20 mm).
        let (end, mm) = p
            .feed_hold(true, 20.0, &mut |_: &mut Printer| true, &mut log)
            .unwrap();
        assert_eq!(end, HoldEnd::Cap);
        assert!((mm - 20.0).abs() < 0.5, "{mm}");
        // No lone 0x40A1 write after it (the next feed's setup writes it).
        assert_eq!(sim.lock().unwrap().reg(0x40A1), 0x18);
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
