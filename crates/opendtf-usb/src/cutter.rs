//! The automatic cutter and long media feeds (`tools/capture009/CAPTURE009.md`
//! §3, §5.3). Medium confidence: `0x401E` bit 4 = cutter and `0x40A1`
//! bit 1 = feed direction are each inferred from ONE captured cut (burst 5)
//! plus the user's report that the film was cut (CAPTURE009, user report).
//! The capture-proven sequence lives in exactly one place,
//! [`Printer::cut`]; nothing here replays captured traffic: every move is
//! computed from the latched or commanded position and checked.
//!
//! Safety rules (each enforced in code, not just documented):
//!
//! * Only from home (`|count| ≤ 15`), idle, no blocking state, tray at its
//!   sensor (`4A0C` bit 1 clear, `4A0E = 0`, `40C0 = 0x38`) before every X
//!   move, pump verified off.
//! * Its own carriage limit: the commanded end of the traverse must stay
//!   within [`cut_limit`] = min([`CUT_HARD_LIMIT`] 12 000, the profile's
//!   travel, `TRAVEL_CEILING`), checked before anything moves.
//! * The cutter bit is cleared on EVERY exit path: the success path, the
//!   error path ([`Printer::cut`] writes `401E=00, 401F=00` whatever
//!   happened, then the normal abort), and `Drop for Printer` (which writes
//!   `401E=00`). The cutter is on only during the away traverse, at most
//!   [`CUTTER_MAX_ON`]; it is switched off and read back before any
//!   home-ward move.
//! * `401E` is shared with the cap pump (bit 1): the cutter is switched on
//!   only after reading `401E` with the pump bit clear, with the documented
//!   whole-byte value `0x10` (pump off); off is the documented `0x00`.
//! * The reverse feed never exceeds the forward feed just made in the same
//!   operation, nor [`MEDIA_RETRACT_MAX_STEPS`] (60 mm); after an error the
//!   film is never pulled back. The feed direction is restored to forward.

use std::time::Duration;

use opendtf_protocol::motion::{
    Direction, FeedDirection, Limits, MEDIA_FEED_MAX_STEPS, MEDIA_RETRACT_MAX_STEPS, Profile,
    TRAVEL_CEILING, X_STEPS_PER_COUNT, XMove, Y_DIR_REG, Y_STATUS, Y_STEPS_PER_MM, YFeed,
    plan_media_feed, x_move_writes,
};

use crate::control::JobControl;
use crate::keys::{KEY_IDLE, is_key_code};
use crate::one_pass::{
    FEED_IDLE, IDLE_STOP, PassError, RETURN_TO, TOLERANCE, cmd_counts, idle_400b,
};
use crate::printer::Printer;

/// Film advanced before the cut: 28 665 steps = 100.00 mm (CAPTURE009 §3.1).
pub const CUT_FEED_STEPS: u32 = MEDIA_FEED_MAX_STEPS;
/// Film pulled back after the cut: 17 199 steps = 60.00 mm.
pub const CUT_RETRACT_STEPS: u32 = MEDIA_RETRACT_MAX_STEPS;
/// First, short away move before the cutter goes on (26 steps).
pub const CUT_APPROACH_STEPS: u32 = 26;
/// The away traverse with the cutter on (22 417 steps ≈ 11 906 counts).
pub const CUT_TRAVERSE_STEPS: u32 = 22_417;
/// Hard ceiling for any cutter traverse (the vendor's ended at 11 951).
pub const CUT_HARD_LIMIT: i32 = 12_000;
/// Cutter X profile: table 850, divider 77 743 178 (≈ 4 400 steps/s).
pub const PROFILE_CUT: Profile = Profile {
    table_len: 850,
    divider: 77_743_178,
};
/// `0x401E` bit 4: the cutter (shares the register with the pump, bit 1).
pub const CUTTER_BIT: u8 = 0x10;
/// Encoder at rest vs commanded after a cutter move. Wider than the print
/// tolerance: the vendor's traverse, commanded to 11 922, latched 11 951
/// (+29) and then 11 938 (CAPTURE009 §3.1).
const CUT_TOL: i32 = 60;
/// Longest the cutter may stay on (vendor: 5.165 s).
pub const CUTTER_MAX_ON: Duration = Duration::from_secs(8);
/// Longest the traverse may take before the cut is stopped (vendor 5.05 s).
const TRAVERSE_TIMEOUT: Duration = Duration::from_secs(7);
/// Longest a media feed may take (vendor: 100 mm in 3.8 s).
const MEDIA_FEED_TIMEOUT: Duration = Duration::from_secs(6);
/// Longest the whole cut may take (vendor ≈ 21 s from the park).
pub const CUT_MAX: Duration = Duration::from_secs(90);
/// Estimated time the cut adds to a job (for the print plan).
pub const CUT_SECS: f64 = 25.0;
/// Net film the cut adds after the print: +100 − 60 = 40 mm.
pub const CUT_NET_MM: f64 = 40.0;

/// The carriage limit for the cut: never above [`CUT_HARD_LIMIT`], the
/// printer's calibrated travel or `TRAVEL_CEILING`.
pub fn cut_limit(limits: &Limits) -> i32 {
    CUT_HARD_LIMIT.min(limits.max_target).min(TRAVEL_CEILING)
}

/// Which cut: the automatic cut after a job (and "Cut film now") feeds
/// 100 mm first and pulls 60 mm back after; the manual cut (the Film
/// Cutting Switch) does neither (CAPTURE010 §4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CutKind {
    Auto,
    Manual,
}

impl CutKind {
    pub fn feeds(self) -> bool {
        self == CutKind::Auto
    }
}

/// What a finished cut did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CutReport {
    pub fed_steps: u32,
    pub retracted_steps: u32,
    /// Latched position at the end of the traverse.
    pub far_count: i32,
    pub cutter_ms: u64,
}

impl Printer {
    /// Cutter (and pump) off: the documented `401E=00, 401F=00`, then read
    /// back. Safe at any time.
    pub fn cutter_off(&mut self) -> Result<(), PassError> {
        self.write(&[(0x401E, 0x00)])?;
        self.write(&[(0x401F, 0x00)])?;
        let v = self.read(&[0x401E])?[0];
        if v & (CUTTER_BIT | 0x02) != 0 {
            return Err(PassError::Check(format!(
                "cutter or pump still on after the off write (401E={v:#04x})"
            )));
        }
        Ok(())
    }

    /// The tray-down interlock before every cutter X move (the vendor reads
    /// the same three registers, CAPTURE009 §3.5).
    fn cut_tray_check(&mut self) -> Result<(), PassError> {
        let r = self.read(&[0x4A0C, 0x4A0E, 0x40C0])?;
        if r[0] & 0x02 != 0 || r[1] != 0 || r[2] != 0x38 {
            return Err(PassError::Check(format!(
                "cut: the tray is not down (4a0c={:#04x} 4a0e={:#04x} 40c0={:#04x}): not moving",
                r[0], r[1], r[2]
            )));
        }
        Ok(())
    }

    /// One cutter X move of exactly `steps`, planned from the commanded
    /// counter `cmd` (checked against the latched encoder at rest first),
    /// refused if its commanded end leaves `-50..=limit`, and checked at
    /// rest after it.
    fn cut_move(
        &mut self,
        cmd: &mut i64,
        steps: u32,
        direction: Direction,
        limit: i32,
        timeout: Duration,
    ) -> Result<i32, PassError> {
        self.wait_profile_done()?;
        let enc = self.wait_settled(Duration::from_millis(150), Duration::from_secs(5))?;
        if (enc - cmd_counts(*cmd)).abs() > CUT_TOL {
            return Err(PassError::Check(format!(
                "cut: carriage at {enc}, commanded {}",
                cmd_counts(*cmd)
            )));
        }
        let target = match direction {
            Direction::Away => *cmd + steps as i64,
            Direction::Toward => *cmd - steps as i64,
        };
        let to = cmd_counts(target);
        if !(-50..=limit).contains(&to) {
            return Err(PassError::Check(format!(
                "cut: target {to} outside -50..={limit}: not moving"
            )));
        }
        self.cut_tray_check()?;
        let m = XMove {
            from: cmd_counts(*cmd),
            to,
            direction,
            steps,
            profile: PROFILE_CUT,
        };
        let w = x_move_writes(&m);
        let b = idle_400b(self.read(&[0x400B])?[0]);
        self.write(&[(0x400B, b)])?;
        let (setup, strobes) = w.split_at(w.len() - 2);
        self.write(setup)?;
        for s in strobes {
            self.write(std::slice::from_ref(s))?;
        }
        *cmd = target;
        self.sleep(Duration::from_millis(60));
        self.wait_reg(0x400F, timeout, |v| v & 0x01 != 0)?;
        let rest = self.wait_settled(Duration::from_millis(200), Duration::from_secs(5))?;
        if (rest - to).abs() > CUT_TOL {
            return Err(PassError::Check(format!(
                "cut: carriage stopped at {rest}, commanded {to}"
            )));
        }
        Ok(rest)
    }

    /// Run one planned media feed: feed motor idle first, then the writes,
    /// then busy → idle on `0x40A0` within `timeout`.
    fn run_media_feed(&mut self, f: &YFeed) -> Result<(), PassError> {
        let st = self.read(&[Y_STATUS])?[0];
        if !FEED_IDLE.contains(&st) {
            return Err(PassError::Check(format!(
                "the feed motor is busy (40a0={st:#04x}): not feeding"
            )));
        }
        for g in opendtf_protocol::motion::y_feed_writes(f) {
            self.write(&g)?;
        }
        let start = self.now();
        let mut busy = false;
        loop {
            let st = self.read(&[Y_STATUS])?[0];
            if !FEED_IDLE.contains(&st) {
                busy = true;
            } else if busy {
                return Ok(());
            } else if self.now() - start > Duration::from_millis(400) {
                return Err(PassError::Check(
                    "the feed motor never reported busy: stopped".into(),
                ));
            }
            if self.now() - start > MEDIA_FEED_TIMEOUT {
                return Err(PassError::Check(format!(
                    "the feed did not finish within {MEDIA_FEED_TIMEOUT:?}"
                )));
            }
            self.sleep(Duration::from_millis(20));
        }
    }

    /// Put the sticky feed direction back to forward (`40A1 = 0x1A`) once
    /// the feed motor is idle. Only the direction register is written (no
    /// `40A4` strobe), so this cannot start a feed.
    fn restore_feed_forward(&mut self) -> Result<(), PassError> {
        self.wait_reg(Y_STATUS, MEDIA_FEED_TIMEOUT, |v| FEED_IDLE.contains(&v))?;
        self.write(&[(Y_DIR_REG, FeedDirection::Forward.reg())])?;
        Ok(())
    }

    /// The checks every cutter operation and reverse feed start with: pump
    /// and head off, idle, no blocking state, carriage at home. Returns the
    /// latched home position.
    fn cutter_ready(&mut self, what: &str) -> Result<i32, PassError> {
        self.pump_off()?;
        self.disarm()?;
        // A front-panel key pressed earlier is latched in 400D until it is
        // acknowledged: acknowledge it first (CAPTURE010 §6.1), then check.
        let keys = self.drain_keys()?;
        let mut st = self.read(&[0x400F, Y_STATUS, 0x401E])?;
        st.insert(2, keys);
        if crate::printer::status_blocking(st[0]) {
            return Err(PassError::Check(format!(
                "{what} refused: the printer reports a blocking state (400f={:#04x})",
                st[0]
            )));
        }
        if st[0] & 0x01 == 0 || !FEED_IDLE.contains(&st[1]) {
            return Err(PassError::Check(format!(
                "{what} refused: a motor is busy (400f={:#04x} 40a0={:#04x})",
                st[0], st[1]
            )));
        }
        if st[2] != KEY_IDLE {
            return Err(PassError::Check(format!(
                "{what} refused: unexpected state 400d={:#04x}{}",
                st[2],
                if is_key_code(st[2]) {
                    " (a panel key is held down)"
                } else {
                    ""
                }
            )));
        }
        if st[3] & (CUTTER_BIT | 0x02) != 0 {
            return Err(PassError::Check(format!(
                "{what} refused: 401E={:#04x} after the off write",
                st[3]
            )));
        }
        let p = self.wait_settled(Duration::from_millis(200), Duration::from_secs(5))?;
        if !(-15..=15).contains(&p) {
            return Err(PassError::Check(format!(
                "{what} refused: carriage at {p}, not at home (home & cap first)"
            )));
        }
        Ok(p)
    }

    /// Feed the film by `mm` with a single media feed (`opendtf feed
    /// --reverse`): forward up to 100 mm, reverse up to 60 mm. Only from
    /// home, idle, cutter off; the direction is restored to forward after.
    pub fn feed_media(
        &mut self,
        mm: f64,
        direction: FeedDirection,
        log: &mut dyn FnMut(&str),
    ) -> Result<u32, PassError> {
        if !mm.is_finite() || mm <= 0.0 {
            return Err(PassError::Check(format!("feed of {mm} mm: nothing to do")));
        }
        let steps = (mm * Y_STEPS_PER_MM).round() as u32;
        let f = plan_media_feed(steps, direction).map_err(|e| PassError::Check(e.to_string()))?;
        self.cutter_ready("feed")?;
        log(&format!(
            "media feed {direction:?}: {} steps ({:.2} mm), table {}",
            f.steps,
            f.steps as f64 / Y_STEPS_PER_MM,
            f.table_len
        ));
        let r = self.run_media_feed(&f);
        let back = self.restore_feed_forward();
        r?;
        back?;
        log("feed done; feed direction forward");
        Ok(f.steps)
    }

    /// Cut the film: CAPTURE009 §3.1 (burst 5) as computed, guarded moves.
    /// See the module docs for the rules. On any error or cancel: cutter
    /// and pump off first, then the normal abort (head off, carriage home,
    /// park, cap); the film is not pulled back.
    ///
    /// Sequence (CAPTURE009 §3.1 / §5.3):
    /// 1. pre-checks from home; idle motor stopped; tray to its sensor;
    /// 2. forward feed 28 665 steps (100.00 mm; `40A1=1A`, table 800,
    ///    divider 45 432 303), busy → idle within 6 s;
    /// 3. tray check; X away 26 steps (table 850, divider 77 743 178);
    /// 4. `R 401E` (pump bit must be clear), `R 401F`; `W 401E=10, 401F=00`
    ///    (cutter on);
    /// 5. X away 22 417 steps, same profile; commanded end ≤ [`cut_limit`];
    /// 6. `W 401E=00, 401F=00`, read back (cutter off) BEFORE any return;
    /// 7. tray check; home-ward to 142 computed from the latched position,
    ///    then the slow park to 0; `400B=40` clears the leftover direction
    ///    bit 1 (CAPTURE009 §3.1, last line);
    /// 8. reverse feed min(17 199, fed) steps (60.00 mm; `40A1=18`), cutter
    ///    verified off, carriage at home;
    /// 9. `40A1=1A` (forward again), idle motor restored, cap.
    pub fn cut(
        &mut self,
        log: &mut dyn FnMut(&str),
        ctl: &JobControl,
    ) -> Result<CutReport, PassError> {
        self.cut_with(CutKind::Auto, log, ctl)
    }

    /// The manual cut (the Film Cutting Switch, CAPTURE010 §4): the same
    /// traverse, cutter timing, return and every safety rule as
    /// [`Printer::cut`], with **no film feeds** (steps 2 and 8 skipped).
    /// The user has positioned the film; the switch only cuts it.
    pub fn cut_manual(
        &mut self,
        log: &mut dyn FnMut(&str),
        ctl: &JobControl,
    ) -> Result<CutReport, PassError> {
        self.cut_with(CutKind::Manual, log, ctl)
    }

    /// [`Printer::cut`] or [`Printer::cut_manual`].
    pub fn cut_with(
        &mut self,
        kind: CutKind,
        log: &mut dyn FnMut(&str),
        ctl: &JobControl,
    ) -> Result<CutReport, PassError> {
        // Only on a printer whose cutter OpenDTF drives (the original M1630's
        // is untested): refused before anything is read or moved.
        if !self.model().has_cutter() {
            return Err(PassError::Check(format!(
                "OpenDTF doesn't drive the {}'s cutter yet: cut the film by hand",
                self.model().label()
            )));
        }
        if ctl.cancel_requested() {
            return Err(PassError::Canceled);
        }
        let mut fed = 0;
        let r = self.cut_inner(kind, log, ctl, &mut fed);
        // EVERY exit: cutter (and pump) off, whatever happened above.
        let off = self.cutter_off();
        match r {
            Ok(rep) => {
                off?;
                Ok(rep)
            }
            Err(e) => {
                if let Err(e2) = &off {
                    log(&format!(
                        "WARNING: could not confirm the cutter off: {e2}. Switch the printer off."
                    ));
                }
                log(&format!(
                    "{}: cutter off; carriage home and capped; the film was not pulled back{}",
                    if matches!(e, PassError::Canceled) {
                        "CUT CANCELED".to_string()
                    } else {
                        format!("CUT ERROR: {e}")
                    },
                    if fed > 0 {
                        format!(" ({:.0} mm fed)", fed as f64 / Y_STEPS_PER_MM)
                    } else {
                        String::new()
                    }
                ));
                if let Err(e2) = self.abort(0x10) {
                    log(&format!("abort also failed: {e2}. Switch the printer off."));
                }
                if let Err(e2) = self.restore_feed_forward() {
                    log(&format!("could not restore the feed direction: {e2}"));
                }
                Err(e)
            }
        }
    }

    fn cut_inner(
        &mut self,
        kind: CutKind,
        log: &mut dyn FnMut(&str),
        ctl: &JobControl,
        fed: &mut u32,
    ) -> Result<CutReport, PassError> {
        let t0 = self.now();
        let limit = cut_limit(&self.limits);
        let over = |p: &mut Printer| -> Result<(), PassError> {
            if p.now() - t0 > CUT_MAX {
                return Err(PassError::Check(format!(
                    "cut took longer than {CUT_MAX:?}"
                )));
            }
            Ok(())
        };
        // 1. Pre-checks, all before anything moves.
        log("[0%] cut: checking the printer");
        let p0 = self.cutter_ready("cut")?;
        let end = p0 + cmd_counts((CUT_APPROACH_STEPS + CUT_TRAVERSE_STEPS) as i64);
        if end > limit {
            return Err(PassError::Check(format!(
                "cut refused: the traverse ends at {end}, beyond the cut limit {limit} \
                 (printer travel {})",
                self.limits.max_target
            )));
        }
        self.write(&IDLE_STOP)?;
        self.tray_down_verified(log)?;
        // 2. Forward feed: 100 mm (the automatic cut only).
        if ctl.cancel_requested() {
            return Err(PassError::Canceled);
        }
        if kind.feeds() {
            log("[10%] cut: film forward 100 mm");
            let f = plan_media_feed(CUT_FEED_STEPS, FeedDirection::Forward)
                .map_err(|e| PassError::Check(e.to_string()))?;
            self.run_media_feed(&f)?;
            *fed = f.steps;
            over(self)?;
        } else {
            log("[10%] cut: manual cut, no film feed");
        }
        if ctl.cancel_requested() {
            return Err(PassError::Canceled);
        }
        // 3. Approach.
        let mut cmd = (self.position()? as f64 * X_STEPS_PER_COUNT).round() as i64;
        self.cut_move(
            &mut cmd,
            CUT_APPROACH_STEPS,
            Direction::Away,
            limit,
            Duration::from_secs(2),
        )?;
        // 4. Cutter on: only with the pump bit verified clear; the whole
        // byte is written (0x10 = cutter on, pump off), as the vendor does.
        let v = self.read(&[0x401E])?[0];
        let _ = self.read(&[0x401F])?;
        if v & 0x02 != 0 {
            return Err(PassError::Check(format!(
                "cut: the pump bit is set (401E={v:#04x}); cutter not switched on"
            )));
        }
        // Belt and braces: never on a model without a driven cutter.
        if !self.model().has_cutter() {
            return Err(PassError::Check(
                "cut: this printer's cutter isn't driven".into(),
            ));
        }
        log(&format!("[35%] cut: cutter on, traverse to {end}"));
        self.write(&[(0x401E, CUTTER_BIT), (0x401F, 0x00)])?;
        let on = self.now();
        // 5. Traverse (time-limited; any error switches the cutter off in `cut`).
        let far = self.cut_move(
            &mut cmd,
            CUT_TRAVERSE_STEPS,
            Direction::Away,
            limit,
            TRAVERSE_TIMEOUT,
        )?;
        // 6. Cutter off, read back, before any return move.
        self.cutter_off()?;
        let cutter_ms = (self.now() - on).as_millis() as u64;
        log(&format!(
            "[60%] cut: cutter off after {:.1} s at {far}",
            cutter_ms as f64 / 1000.0
        ));
        if self.now() - on > CUTTER_MAX_ON {
            return Err(PassError::Check(format!(
                "the cutter was on {:.1} s (limit {:.0} s)",
                cutter_ms as f64 / 1000.0,
                CUTTER_MAX_ON.as_secs_f64()
            )));
        }
        // 7. Home-ward, computed from the latched position, then park.
        self.cut_tray_check()?;
        let m = self.move_to(RETURN_TO, PROFILE_CUT, &[])?;
        self.expect_at(&m, TOLERANCE)?;
        let home = self.park()?;
        // The leftover direction bit (400B bit 1) from the last away move:
        // back to the plain idle value.
        self.write(&[(0x400B, 0x40)])?;
        log(&format!("[80%] cut: carriage home at {home}"));
        over(self)?;
        // 8. Reverse feed (the automatic cut only): never more than fed,
        // never more than 60 mm.
        let back = if kind.feeds() {
            CUT_RETRACT_STEPS.min(*fed)
        } else {
            0
        };
        if back > 0 {
            let p = self.wait_settled(Duration::from_millis(200), Duration::from_secs(5))?;
            if !(-20..=15).contains(&p) || self.read(&[0x401E])?[0] & CUTTER_BIT != 0 {
                return Err(PassError::Check(format!(
                    "cut: not pulling the film back (carriage at {p} or cutter on)"
                )));
            }
            log(&format!(
                "[85%] cut: film back {:.0} mm",
                back as f64 / Y_STEPS_PER_MM
            ));
            let r = plan_media_feed(back, FeedDirection::Reverse)
                .map_err(|e| PassError::Check(e.to_string()))?;
            self.run_media_feed(&r)?;
        }
        // 9. Forward again, idle motor back, cap.
        self.restore_feed_forward()?;
        self.write(&self.idle_restore())?;
        self.cap()?;
        log("[100%] cut: done, head capped");
        Ok(CutReport {
            fed_steps: *fed,
            retracted_steps: back,
            far_count: far,
            cutter_ms,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::maint::sim::Sim;
    use crate::sim_wire::sim_printer;
    use opendtf_protocol::motion::print_limits;

    #[test]
    fn the_cut_limit_never_exceeds_12000_or_the_travel() {
        assert_eq!(cut_limit(&print_limits(13_000)), 12_000);
        assert_eq!(cut_limit(&print_limits(99_999)), 12_000);
        assert_eq!(cut_limit(&print_limits(11_000)), 11_000);
        // The traverse ends ≈ 11 920 counts from home: inside 12 000.
        let end = cmd_counts((CUT_APPROACH_STEPS + CUT_TRAVERSE_STEPS) as i64);
        assert!((11_900..12_000).contains(&end), "{end}");
    }

    fn check(s: &Sim, lines: &[String]) {
        assert!(!s.cutter_on(), "cutter on\n{}", lines.join("\n"));
        assert!(!s.pump_on(), "pump on");
        assert!(
            s.violations.is_empty(),
            "{:?}\n{}\n{:#?}",
            s.violations,
            lines.join("\n"),
            s.events
        );
        let fwd: u32 = s.feeds.iter().sum();
        let rev: u32 = s.reverse_feeds.iter().sum();
        assert!(rev <= fwd && rev <= CUT_RETRACT_STEPS, "{fwd} {rev}");
        assert!(s.x_max <= CUT_HARD_LIMIT as f64, "x_max {}", s.x_max);
        assert!(
            s.cutter_runs.iter().all(|&ms| ms <= 8_000),
            "{:?}",
            s.cutter_runs
        );
    }

    #[test]
    fn a_cut_on_the_simulator_matches_capture_009() {
        let (mut p, sim) = sim_printer(13_000);
        let mut lines = Vec::new();
        let rep = p
            .cut(&mut |l| lines.push(l.to_string()), &JobControl::new())
            .unwrap();
        drop(p);
        let s = sim.lock().unwrap();
        check(&s, &lines);
        s.safe_at_rest().unwrap();
        assert_eq!(s.feeds, vec![28_665]);
        assert_eq!(s.reverse_feeds, vec![17_199]);
        assert_eq!(s.film_steps, 28_665 - 17_199);
        assert_eq!(rep.retracted_steps, 17_199);
        assert_eq!(s.cutter_runs.len(), 1);
        assert!(
            (4_000..=8_000).contains(&s.cutter_runs[0]),
            "{:?}",
            s.cutter_runs
        );
        assert!((11_880.0..=11_960.0).contains(&s.x_max), "{}", s.x_max);
        // The order: feed, approach, cutter on, traverse, cutter off, return,
        // reverse feed.
        let at = |pat: &str| {
            s.events
                .iter()
                .position(|e| e.starts_with(pat))
                .unwrap_or_else(|| panic!("{pat} missing: {:#?}", s.events))
        };
        assert!(at("feed 28665") < at("x away 26 tab 850"));
        assert!(at("x away 26 tab 850") < at("cutter on"));
        assert!(at("cutter on") < at("x away 22417 tab 850"));
        assert!(at("x away 22417") < at("cutter off"));
        assert!(at("cutter off") < at("x home"));
        assert!(at("x home") < at("feed reverse 17199"));
        // 401E only ever 00 / 10 here; 40A1 back to 1A.
        assert!(
            s.writes
                .iter()
                .filter(|w| w.addr == 0x401E)
                .all(|w| w.val == 0x00 || w.val == 0x10)
        );
        assert_eq!(s.reg(0x40A1), 0x1A);
    }

    #[test]
    fn the_cut_is_refused_away_from_home_on_a_short_travel_or_busy() {
        let ctl = JobControl::new();
        // Away from home.
        let (mut p, sim) = sim_printer(13_000);
        sim.lock().unwrap().x = 500.0;
        let e = p.cut(&mut |_| {}, &ctl).unwrap_err().to_string();
        assert!(e.contains("not at home"), "{e}");
        assert!(sim.lock().unwrap().feeds.is_empty());
        // A printer calibrated below the traverse.
        let (mut p, sim) = sim_printer(11_000);
        let e = p.cut(&mut |_| {}, &ctl).unwrap_err().to_string();
        assert!(e.contains("cut limit"), "{e}");
        assert!(sim.lock().unwrap().feeds.is_empty());
        // Safety stop latched.
        let (mut p, sim) = sim_printer(13_000);
        sim.lock().unwrap().set_status(0x37);
        assert!(p.cut(&mut |_| {}, &ctl).is_err());
        assert!(sim.lock().unwrap().feeds.is_empty());
        // Canceled before it starts: nothing at all.
        let c = JobControl::new();
        c.cancel();
        let (mut p, sim) = sim_printer(13_000);
        assert!(matches!(p.cut(&mut |_| {}, &c), Err(PassError::Canceled)));
        assert!(sim.lock().unwrap().writes.is_empty());
    }

    #[test]
    fn a_usb_failure_at_every_step_of_the_cut_leaves_everything_safe() {
        let (mut p, sim) = sim_printer(13_000);
        p.cut(&mut |_| {}, &JobControl::new()).unwrap();
        drop(p);
        let total = sim.lock().unwrap().ops();
        let mut cutter_failures = 0;
        for at in 0..total {
            let (mut p, sim) = sim_printer(13_000);
            sim.lock().unwrap().fail_op = Some(at);
            let mut lines = Vec::new();
            let r = p.cut(&mut |l| lines.push(l.to_string()), &JobControl::new());
            drop(p);
            let s = sim.lock().unwrap();
            check(&s, &lines);
            // Every fault ends parked, capped, pump and cutter off, feed
            // direction forward, nothing armed.
            if let Err(e) = s.safe_at_rest() {
                panic!("op {at}: {e}\n{}", lines.join("\n"));
            }
            if r.is_err() {
                if !s.cutter_runs.is_empty() {
                    cutter_failures += 1;
                }
                // An error never pulls the film back after a partial cut.
                assert!(
                    s.reverse_feeds.is_empty() || s.reverse_feeds == vec![17_199],
                    "op {at}: {:?}",
                    s.reverse_feeds
                );
            }
        }
        assert!(cutter_failures > 10, "faults hit the cutter-on window");
    }

    #[test]
    fn a_dead_usb_link_mid_traverse_is_cleared_by_drop() {
        // The link dies with the cutter on: nothing more gets through until
        // the connection drops, and its Drop writes 401E=00.
        let (mut p, sim) = sim_printer(13_000);
        let mut armed = false;
        let s2 = sim.clone();
        let r = p.cut(
            &mut |l| {
                if l.contains("cutter on") && !armed {
                    armed = true;
                    let mut s = s2.lock().unwrap();
                    let n = s.ops() + 40;
                    s.dead_from = Some(n);
                }
            },
            &JobControl::new(),
        );
        assert!(r.is_err());
        assert!(sim.lock().unwrap().cutter_on(), "still on before the drop");
        sim.lock().unwrap().dead_from = None;
        drop(p);
        assert!(!sim.lock().unwrap().cutter_on(), "Drop clears the cutter");
    }

    #[test]
    fn cancel_during_the_cut_skips_the_cutter_and_ends_capped() {
        let ctl = std::sync::Arc::new(JobControl::new());
        let c = ctl.clone();
        let (mut p, sim) = sim_printer(13_000);
        let r = p.cut(
            &mut |l| {
                if l.contains("film forward") {
                    c.cancel();
                }
            },
            &ctl,
        );
        drop(p);
        assert!(matches!(r, Err(PassError::Canceled)));
        let s = sim.lock().unwrap();
        assert!(s.cutter_runs.is_empty());
        assert!(s.reverse_feeds.is_empty());
        s.safe_at_rest().unwrap();
    }

    #[test]
    fn reverse_feeds_are_limited_to_60_mm_from_home() {
        let (mut p, sim) = sim_printer(13_000);
        p.feed_media(80.0, FeedDirection::Forward, &mut |_| {})
            .unwrap();
        let n = p
            .feed_media(60.0, FeedDirection::Reverse, &mut |_| {})
            .unwrap();
        assert_eq!(n, 17_199);
        assert!(
            p.feed_media(60.5, FeedDirection::Reverse, &mut |_| {})
                .is_err()
        );
        {
            let s = sim.lock().unwrap();
            assert_eq!(s.reg(0x40A1), 0x1A, "forward again");
            assert_eq!(s.reverse_feeds, vec![17_199]);
            assert!(s.violations.is_empty(), "{:?}", s.violations);
        }
        // Forward media feeds stop at 100 mm.
        assert!(
            p.feed_media(101.0, FeedDirection::Forward, &mut |_| {})
                .is_err()
        );
        // Not from away from home.
        sim.lock().unwrap().x = 400.0;
        assert!(
            p.feed_media(10.0, FeedDirection::Reverse, &mut |_| {})
                .is_err()
        );
        assert_eq!(sim.lock().unwrap().reverse_feeds.len(), 1);
    }

    #[test]
    fn the_manual_cut_is_the_same_traverse_with_no_feeds() {
        let (mut p, sim) = sim_printer(13_000);
        let mut lines = Vec::new();
        let rep = p
            .cut_manual(&mut |l| lines.push(l.to_string()), &JobControl::new())
            .unwrap();
        drop(p);
        let s = sim.lock().unwrap();
        check(&s, &lines);
        s.safe_at_rest().unwrap();
        assert!(s.feeds.is_empty(), "no forward feed: {:?}", s.feeds);
        assert!(s.reverse_feeds.is_empty(), "no reverse feed");
        assert_eq!(s.film_steps, 0);
        assert_eq!((rep.fed_steps, rep.retracted_steps), (0, 0));
        assert_eq!(s.cutter_runs.len(), 1);
        assert!((4_000..=8_000).contains(&s.cutter_runs[0]));
        assert!((11_880.0..=11_960.0).contains(&s.x_max), "{}", s.x_max);
        let at = |pat: &str| {
            s.events
                .iter()
                .position(|e| e.starts_with(pat))
                .unwrap_or_else(|| panic!("{pat} missing: {:#?}", s.events))
        };
        // From capped: tray down first, then the proven traverse.
        assert!(at("tray down") < at("x away 26 tab 850"));
        assert!(at("x away 26 tab 850") < at("cutter on"));
        assert!(at("cutter on") < at("x away 22417 tab 850"));
        assert!(at("x away 22417") < at("cutter off"));
        assert!(at("cutter off") < at("x home"));
        assert!(
            s.writes
                .iter()
                .filter(|w| w.addr == 0x401E)
                .all(|w| w.val == 0x00 || w.val == 0x10)
        );
        assert!(!s.writes.iter().any(|w| w.addr == 0x40A4 && w.val == 0x01));
    }

    #[test]
    fn the_manual_cut_keeps_every_refusal() {
        let ctl = JobControl::new();
        let (mut p, sim) = sim_printer(13_000);
        sim.lock().unwrap().x = 500.0;
        let e = p.cut_manual(&mut |_| {}, &ctl).unwrap_err().to_string();
        assert!(e.contains("not at home"), "{e}");
        let (mut p, _sim) = sim_printer(11_000);
        let e = p.cut_manual(&mut |_| {}, &ctl).unwrap_err().to_string();
        assert!(e.contains("cut limit"), "{e}");
        let (mut p, sim) = sim_printer(13_000);
        sim.lock().unwrap().set_status(0x37);
        assert!(p.cut_manual(&mut |_| {}, &ctl).is_err());
        assert!(sim.lock().unwrap().cutter_runs.is_empty());
        // A fault code in 400D (not a key) still refuses.
        let (mut p, sim) = sim_printer(13_000);
        sim.lock().unwrap().set(0x400D, 0x50);
        let e = p.cut_manual(&mut |_| {}, &ctl).unwrap_err().to_string();
        assert!(e.contains("400d=0x50"), "{e}");
        assert!(sim.lock().unwrap().cutter_runs.is_empty());
        // A key held down for longer than the drain wait refuses too.
        let (mut p, sim) = sim_printer(13_000);
        sim.lock().unwrap().hold_key(0x75);
        let e = p.cut_manual(&mut |_| {}, &ctl).unwrap_err().to_string();
        assert!(e.contains("held down"), "{e}");
        assert!(sim.lock().unwrap().cutter_runs.is_empty());
    }

    #[test]
    fn a_pending_panel_key_no_longer_blocks_the_cut_or_a_feed() {
        let (mut p, sim) = sim_printer(13_000);
        sim.lock().unwrap().press_key(0x75);
        p.cut_manual(&mut |_| {}, &JobControl::new()).unwrap();
        sim.lock().unwrap().press_key(0x7E);
        p.cut(&mut |_| {}, &JobControl::new()).unwrap();
        sim.lock().unwrap().press_key(0x79);
        p.feed_media(10.0, FeedDirection::Forward, &mut |_| {})
            .unwrap();
        drop(p);
        let s = sim.lock().unwrap();
        assert_eq!(s.key_acks, 3);
        assert_eq!(s.cutter_runs.len(), 2);
        s.safe_at_rest().unwrap();
    }

    #[test]
    fn a_usb_failure_at_every_step_of_the_manual_cut_leaves_everything_safe() {
        let (mut p, sim) = sim_printer(13_000);
        p.cut_manual(&mut |_| {}, &JobControl::new()).unwrap();
        drop(p);
        let total = sim.lock().unwrap().ops();
        let mut cutter_failures = 0;
        for at in 0..total {
            let (mut p, sim) = sim_printer(13_000);
            sim.lock().unwrap().fail_op = Some(at);
            let mut lines = Vec::new();
            let r = p.cut_manual(&mut |l| lines.push(l.to_string()), &JobControl::new());
            drop(p);
            let s = sim.lock().unwrap();
            check(&s, &lines);
            if let Err(e) = s.safe_at_rest() {
                panic!("op {at}: {e}\n{}", lines.join("\n"));
            }
            // Never a feed, whatever failed.
            assert!(s.feeds.is_empty() && s.reverse_feeds.is_empty(), "op {at}");
            if r.is_err() && !s.cutter_runs.is_empty() {
                cutter_failures += 1;
            }
        }
        assert!(cutter_failures > 10, "faults hit the cutter-on window");
    }

    #[test]
    fn a_dead_usb_link_mid_manual_traverse_is_cleared_by_drop() {
        let (mut p, sim) = sim_printer(13_000);
        let mut armed = false;
        let s2 = sim.clone();
        let r = p.cut_manual(
            &mut |l| {
                if l.contains("cutter on") && !armed {
                    armed = true;
                    let mut s = s2.lock().unwrap();
                    let n = s.ops() + 40;
                    s.dead_from = Some(n);
                }
            },
            &JobControl::new(),
        );
        assert!(r.is_err());
        assert!(sim.lock().unwrap().cutter_on(), "still on before the drop");
        sim.lock().unwrap().dead_from = None;
        drop(p);
        assert!(!sim.lock().unwrap().cutter_on(), "Drop clears the cutter");
    }
}
