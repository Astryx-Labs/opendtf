//! Print a single pass of our own data (PASS_SPEC.md §8), with every move
//! computed from a latched position at rest and checked afterwards.
//!
//! Sequence: job start → head-board set-up → upload → fire enables →
//! positioning move → arm → print move → wait for "pass complete" → disarm →
//! return toward home → job end. Any failed check runs [`Printer::abort`].

use std::time::Duration;

use opendtf_protocol::motion::{Limits, Profile, X_STEPS_PER_COUNT, XMove, YFeed, plan_x_with};
use opendtf_protocol::pass::{HEAD_CONSTANTS, Pass, limit_writes};
use opendtf_protocol::weave::PrintDirection;

use crate::control::{JobControl, Phase};
use crate::printer::{Printer, PrinterError};

pub const EP_RASTER: u8 = 0x01;
/// Home-seek profile (table 400, divider 85 667 973).
const PROFILE_SEEK: Profile = Profile {
    table_len: 400,
    divider: 85_667_973,
};
/// Where the carriage returns to after the pass (just short of home; the
/// final seek home then parks it on the cap).
pub(crate) const RETURN_TO: i32 = 142;
/// Final approach to home (table 50, divider 1 817 292 157): the vendor's last
/// move in 14/14 jobs, from ~142 counts to 0, very slow.
const PROFILE_PARK: Profile = Profile {
    table_len: 50,
    divider: 1_817_292_157,
};
/// Allowed difference between target and latched position at rest.
pub(crate) const TOLERANCE: i32 = 30;
/// Unidirectional return move (CAPTURE009 §2.2, 147/147 returns): the print
/// ramp table with a faster divider, home-ward to the next pass's pre-roll.
pub const PROFILE_RETURN: Profile = Profile {
    table_len: 1600,
    divider: 13_649_366,
};
/// Encoder at rest vs the commanded position after a return, before the
/// next pass may be armed (CAPTURE009 §5.2).
const RETURN_TOL: i32 = 25;
/// In-flight agreement between the latched encoder and the commanded
/// position (the carriage lags the profile by up to ~150 counts, PASS_SPEC §4.3).
const IN_FLIGHT_TOL: i32 = 250;

/// The vendor writes `0x400B` back with the value it read before loading a
/// move. Never write back the load (bit 2) or start (bit 0) strobe: if the
/// idle write after a start strobe failed (USB error), the register still
/// holds `0x41`, and writing it back would re-run the previous move from
/// wherever the carriage is now (seen in the simulator: a 5 044-step print
/// move re-issued from the run-out point, target −541, into the home end).
pub(crate) fn idle_400b(read: u8) -> u8 {
    read & !0x05
}

pub(crate) fn cmd_counts(cmd: i64) -> i32 {
    (cmd as f64 / X_STEPS_PER_COUNT).round() as i32
}

/// Longest the job-start pump may run (vendor ≈ 5 s).
const PUMP_MAX: Duration = Duration::from_secs(8);

/// The board's received-words counter (`0x4040`) is 24 bits: it wraps at
/// 2^24 words (32 MB). A Double-white job sent 67 266 000 words and the board
/// read 157 136 = 67 266 000 − 4·2^24 (2026-12-18). Compare modulo 2^24.
fn words_match(board: u32, sent: u32) -> bool {
    (board & 0x00FF_FFFF) == (sent & 0x00FF_FFFF)
}

/// Feed motor idle: 0x09, or 0x07 before its first use in a job.
pub(crate) const FEED_IDLE: [u8; 2] = [0x09, 0x07];

#[derive(Debug, thiserror::Error)]
pub enum PassError {
    #[error(transparent)]
    Printer(#[from] PrinterError),
    #[error("move refused: {0}")]
    Move(#[from] opendtf_protocol::motion::MoveError),
    #[error("check failed: {0}")]
    Check(String),
    /// The user canceled the job (the safe abort ran or is running).
    #[error("canceled")]
    Canceled,
}

/// The vendor's job-start idle-motor stop and job-end restore (PASS_SPEC §7:
/// probably the capping set-up; kept verbatim).
pub(crate) const IDLE_STOP: [(u16, u8); 5] = [
    (0x4A0F, 0x00),
    (0x4078, 0x00),
    (0x407B, 0x00),
    (0x4079, 0x00),
    (0x407A, 0x00),
];

/// Front panel while paused / canceling (ASCII only).
fn panel_phase(word: &str, pct: &str) -> [String; 4] {
    [
        opendtf_protocol::display::centred(word),
        pct.to_string(),
        String::new(),
        String::new(),
    ]
}

fn le32(base: u16, v: u32) -> impl Iterator<Item = (u16, u8)> {
    v.to_le_bytes()
        .into_iter()
        .enumerate()
        .map(move |(i, b)| (base + i as u16, b))
}

/// Passes encoded ahead of the driver when streaming with [`prefetch`].
pub const PREFETCH_DEPTH: usize = 2;
/// Host-side pass buffers alive at most while streaming: the 4 taken before
/// the job-start pump window (fewer afterwards: one being uploaded), the
/// prefetch channel and the one being encoded. The board holds up to 4
/// more, uploaded ahead.
pub const PEAK_HOST_PASSES: usize = 4 + PREFETCH_DEPTH + 1;

/// `buf_len` must be the pass's `columns × 720`.
fn check_buffer(i: usize, pass: &Pass, buf_len: usize) -> Result<(), PassError> {
    let want = pass.columns() as usize * 720;
    if buf_len != want {
        return Err(PassError::Check(format!(
            "pass {i}: buffer is {buf_len} bytes, expected {want}"
        )));
    }
    Ok(())
}

/// A scheduled head clean waits up to this many passes for a gang-sheet gap
/// ([`item_gaps`]) before it cleans at the next home-side pass.
pub const CLEAN_GAP_LOOKAHEAD: usize = 20;

/// For each pass: whether the feed after it is longer than the job's usual
/// feed (1.5× the most common one), which happens only where the weave skips
/// unprinted rows between items. The last pass is never a gap.
pub fn item_gaps(feed_plans: &[Option<YFeed>]) -> Vec<bool> {
    let steps: Vec<u32> = feed_plans
        .iter()
        .map(|f| f.map_or(0, |f| f.steps))
        .collect();
    let mut counts: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
    for &s in steps.iter().filter(|&&s| s > 0) {
        *counts.entry(s).or_default() += 1;
    }
    let usual = counts
        .into_iter()
        .max_by_key(|&(s, c)| (c, std::cmp::Reverse(s)))
        .map_or(0, |(s, _)| s);
    let n = steps.len();
    steps
        .iter()
        .enumerate()
        .map(|(k, &s)| usual > 0 && k + 1 < n && s as u64 * 2 > usual as u64 * 3)
        .collect()
}

/// Check a whole job before anything moves: one feed per pass, every pass's
/// fire window, pre-roll and run-out inside `limits`, every feed plannable.
/// Pure (no I/O). Returns the planned feeds.
pub fn validate_job(
    passes: &[Pass],
    feeds: &[u32],
    limits: &Limits,
) -> Result<Vec<Option<YFeed>>, PassError> {
    validate_job_dir(passes, feeds, limits, PrintDirection::Bidirectional)
}

/// [`validate_job`] for a print direction: a unidirectional job must have
/// every pass away from home (each one is reached by a home-ward return to
/// its pre-roll point, which is inside the limits like every other target).
pub fn validate_job_dir(
    passes: &[Pass],
    feeds: &[u32],
    limits: &Limits,
    direction: PrintDirection,
) -> Result<Vec<Option<YFeed>>, PassError> {
    if passes.is_empty() || feeds.len() != passes.len() {
        return Err(PassError::Check("need one feed value per pass".into()));
    }
    if direction == PrintDirection::Unidirectional
        && let Some(k) = passes
            .iter()
            .position(|p| p.direction != opendtf_protocol::motion::Direction::Away)
    {
        return Err(PassError::Check(format!(
            "pass {k}: prints toward home in a unidirectional job"
        )));
    }
    // One speed per job, as Colorbox prints (CAPTURE011/012).
    if let Some(k) = passes.iter().position(|p| p.speed != passes[0].speed) {
        return Err(PassError::Check(format!(
            "pass {k}: speed {} in a {} job",
            passes[k].speed, passes[0].speed
        )));
    }
    for (i, pass) in passes.iter().enumerate() {
        if pass.x1 < pass.x0 {
            return Err(PassError::Check(format!(
                "pass {i}: x1 {} is left of x0 {}",
                pass.x1, pass.x0
            )));
        }
        for t in [
            pass.pre_roll(),
            pass.fire_start(),
            pass.fire_end(),
            pass.run_out(),
        ] {
            if !(limits.min_target..=limits.max_target).contains(&t) {
                return Err(PassError::Check(format!(
                    "pass {i}: target {t} outside the safe range {}..={}",
                    limits.min_target, limits.max_target
                )));
            }
        }
    }
    feeds
        .iter()
        .map(|&f| {
            if f == 0 {
                Ok(None)
            } else {
                opendtf_protocol::motion::plan_feed_steps(f).map(Some)
            }
        })
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| PassError::Check(e.to_string()))
}

/// The pass buffers of a streamed job, checked one by one against the
/// geometry that was validated before the job started.
pub struct PassSource<'s, 'g> {
    geometry: &'g [Pass],
    next: &'s mut dyn FnMut() -> Option<(Pass, Vec<u8>)>,
    taken: usize,
}

impl<'s, 'g> PassSource<'s, 'g> {
    pub fn new(geometry: &'g [Pass], next: &'s mut dyn FnMut() -> Option<(Pass, Vec<u8>)>) -> Self {
        Self {
            geometry,
            next,
            taken: 0,
        }
    }

    /// Buffers handed out so far.
    pub fn taken(&self) -> usize {
        self.taken
    }

    /// The next pass's buffer. Refused if the job has no more passes, the
    /// source ended early, or the pass is not the one that was validated.
    pub fn take(&mut self) -> Result<Vec<u8>, PassError> {
        let k = self.taken;
        let n = self.geometry.len();
        let Some(want) = self.geometry.get(k) else {
            return Err(PassError::Check(format!(
                "asked for pass {k} of a {n}-pass job"
            )));
        };
        let Some((pass, buf)) = (self.next)() else {
            return Err(PassError::Check(format!(
                "the pass source ended after {k} of {n} passes"
            )));
        };
        // The model is the printer's (set on the validated plan), not the
        // source's.
        if pass.with_model(want.model) != *want {
            return Err(PassError::Check(format!(
                "pass {k}: geometry {pass:?} differs from the validated plan {want:?}"
            )));
        }
        check_buffer(k, &pass, buf.len())?;
        self.taken += 1;
        Ok(buf)
    }
}

/// Run `f` with a `next` function that yields `iter`'s items, produced on a
/// helper thread up to `depth` ahead (encoding overlaps printing; memory
/// stays at about `depth + 2` items). When `f` returns, the producer is
/// stopped and joined before this returns. A producer that panics just ends
/// the stream (`next` returns `None`) and the panic is re-raised afterwards.
pub fn prefetch<T, I, R>(
    iter: I,
    depth: usize,
    f: impl FnOnce(&mut dyn FnMut() -> Option<T>) -> R,
) -> R
where
    T: Send,
    I: Iterator<Item = T> + Send,
{
    std::thread::scope(|s| {
        let (tx, rx) = std::sync::mpsc::sync_channel::<T>(depth);
        s.spawn(move || {
            for item in iter {
                if tx.send(item).is_err() {
                    break; // consumer gone (job ended or aborted)
                }
            }
        });
        let r = {
            let mut next = || rx.recv().ok();
            f(&mut next)
        };
        drop(rx); // unblocks a producer waiting on a full channel
        r
    })
}

/// How long [`Printer::cap`] waits after the tray-up trigger (the vendor's
/// capping takes 1.24–1.35 s).
pub const CAP_WAIT_MS: u64 = 2500;

/// How a cap ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapEnd {
    /// The tray-up was seen to end and confirmed (`0x400F` = 0x19, `0x4A0C`
    /// bit 1) this long after its trigger.
    Confirmed(Duration),
    /// Waited the fixed [`CAP_WAIT_MS`] (not confirmed earlier, or not asked).
    Waited,
}

/// Whether a carriage standing at `at` can start `pass`'s print move
/// without first moving to its pre-roll: at least `overrun` counts of run-up
/// before the fire window, in the pass's direction, and the run-out inside
/// `limits` (the start, where the carriage is, already is).
pub fn runup_ok(at: i32, pass: &Pass, overrun: i32, limits: &Limits) -> bool {
    let runup = match pass.direction {
        opendtf_protocol::motion::Direction::Away => pass.fire_start() - at,
        opendtf_protocol::motion::Direction::Toward => at - pass.fire_start(),
    };
    runup >= overrun && (limits.min_target..=limits.max_target).contains(&pass.run_out())
}

impl Printer {
    /// Job reset pulse: `0x4008` = 0x51 then back to 0x11, then `0x4108` = 0x88.
    /// The vendor always returns 0x4008 to 0x11 straight away; leaving it at
    /// 0x51 holds the data input in reset (the board then counts 0 words).
    pub fn job_reset(&mut self) -> Result<(), PrinterError> {
        self.write(&[(0x4008, 0x51)])?;
        self.write(&[(0x4008, 0x11)])?;
        self.write(&[(0x4108, 0x88)])
    }

    /// Turn the white ink circulation on, as the vendor driver does at the
    /// end of its start-up, clean and load ink ("open white ink loop"):
    /// read `0x4A0F`, then write it 0x20 with the `0x4078..0x407B` block
    /// (the user's loop timing, [`Printer::set_white_ink`]). The built-in
    /// start-up already does this; this is for anything else that needs it.
    pub fn white_loop_on(&mut self) -> Result<(), PrinterError> {
        self.read(&[0x4A0F])?;
        self.write(&self.idle_restore())
    }

    /// Wait `ms`, writing the `0x4008` = 0x11 heartbeat about every 90 ms as
    /// the vendor driver does.
    pub fn idle(&mut self, ms: u64) -> Result<(), PrinterError> {
        let end = self.now() + Duration::from_millis(ms);
        let mut beat = self.now();
        while self.now() < end {
            self.write(&[(0x4008, 0x11)])?;
            if self.panel_is_open() && self.now() - beat > Duration::from_secs(2) {
                let _ = self.panel_heartbeat();
                beat = self.now();
            }
            let left = end.saturating_sub(self.now());
            self.sleep(Duration::from_millis(90).min(left));
        }
        Ok(())
    }

    pub fn read_u32(&mut self, base: u16) -> Result<u32, PrinterError> {
        let b = self.read(&[base, base + 1, base + 2, base + 3])?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// Poll `addr` until `ok(value)`, or fail after `timeout`.
    pub fn wait_reg(
        &mut self,
        addr: u16,
        timeout: Duration,
        ok: impl Fn(u8) -> bool,
    ) -> Result<u8, PassError> {
        let start = self.now();
        loop {
            let v = self.read(&[addr])?[0];
            if ok(v) {
                return Ok(v);
            }
            if (self.now() - start) > timeout {
                return Err(PassError::Check(format!(
                    "{addr:#06x} still {v:#04x} after {timeout:?}"
                )));
            }
            self.sleep(Duration::from_millis(5));
        }
    }

    /// Profile of the previous move finished (`0x400F` bit 0).
    pub(crate) fn wait_profile_done(&mut self) -> Result<(), PassError> {
        self.wait_reg(0x400F, Duration::from_secs(8), |v| v & 0x01 != 0)?;
        Ok(())
    }

    /// Seek home: the board moves toward home until the home sensor (or
    /// `len` steps). Sensor-terminated, so it does not depend on position.
    ///
    /// **Only from home.** The vendor sends it with the carriage at counts
    /// 2..6 in 56/56 captured cases; from 4 769 it did not move at all on
    /// 2026-12-18. It appears to re-reference at the home sensor rather than
    /// travel, so it is refused unless the carriage is already at home.
    pub fn seek_home(&mut self, len: u32) -> Result<i32, PassError> {
        self.wait_profile_done()?;
        let p = self.wait_settled(Duration::from_millis(200), Duration::from_secs(5))?;
        if !(-15..=15).contains(&p) {
            return Err(PassError::Check(format!(
                "seek-home refused: carriage at {p}, not at home"
            )));
        }
        self.write(&[(0x400B, 0xC0)])?;
        let mut w: Vec<(u16, u8)> = le32(0x4050, PROFILE_SEEK.table_len as u32)
            .take(2)
            .collect();
        w.extend(le32(0x405C, PROFILE_SEEK.divider));
        w.extend(le32(0x4054, len));
        w.push((0x40C0, 0x38));
        w.push((0x400B, 0xC4));
        self.write(&w)?;
        self.write(&[(0x400B, 0xC1)])?;
        self.write(&[(0x400B, 0xC0)])?;
        self.sleep(Duration::from_millis(50));
        self.wait_reg(0x400F, Duration::from_secs(10), |v| v & 0x02 != 0)?;
        Ok(self.wait_settled(Duration::from_millis(300), Duration::from_secs(5))?)
    }

    /// Move to `to` with `profile`, planned from the latched position at rest.
    pub(crate) fn move_to(
        &mut self,
        to: i32,
        profile: Profile,
        extra: &[(u16, u8)],
    ) -> Result<XMove, PassError> {
        self.wait_profile_done()?;
        let from = self.wait_settled(Duration::from_millis(200), Duration::from_secs(5))?;
        let m = plan_x_with(from, to, &self.limits, profile)?;
        let mut w = opendtf_protocol::motion::x_move_writes(&m);
        // The vendor writes 0x40C0 (motor enable) only in seeks, never before
        // a print move; re-writing it may reset the encoder-synchronised
        // firing. Only enable the motor if it is not enabled already.
        if self.read(&[0x40C0])?[0] == 0x38 {
            w.retain(|&(a, _)| a != 0x40C0);
        }
        // Vendor: R 400b ; W 400b = value read, before loading the move.
        let b = idle_400b(self.read(&[0x400B])?[0]);
        self.write(&[(0x400B, b)])?;
        let (setup, strobes) = w.split_at(w.len() - 2);
        let mut first = extra.to_vec();
        first.extend_from_slice(setup);
        self.write(&first)?;
        for s in strobes {
            self.write(std::slice::from_ref(s))?;
        }
        // Let the profile start before anyone polls "done"/"at rest".
        self.sleep(Duration::from_millis(60));
        Ok(m)
    }

    /// Park: computed final approach from near home (≤ 200 counts) to 0 at
    /// the vendor's very slow speed, as the vendor ends every job.
    pub fn park(&mut self) -> Result<i32, PassError> {
        self.wait_profile_done()?;
        let p = self.wait_settled(Duration::from_millis(200), Duration::from_secs(5))?;
        if (-15..=15).contains(&p) {
            return Ok(p);
        }
        if !(16..=200).contains(&p) {
            return Err(PassError::Check(format!(
                "park refused: carriage at {p}, expected 16..=200"
            )));
        }
        if self.read(&[0x400F])?[0] & 0x02 == 0 {
            self.tray_down()?;
        }
        let limits = opendtf_protocol::motion::Limits {
            min_target: 0,
            max_target: 200,
            plausible: (16, 200),
            max_step: 200,
        };
        let m = plan_x_with(p, 0, &limits, PROFILE_PARK)?;
        let w = opendtf_protocol::motion::x_move_writes(&m);
        let (setup, strobes) = w.split_at(w.len() - 2);
        self.write(setup)?;
        for s in strobes {
            self.write(std::slice::from_ref(s))?;
        }
        self.sleep(Duration::from_millis(60));
        self.wait_profile_done()?;
        let got = self.wait_settled(Duration::from_millis(400), Duration::from_secs(15))?;
        if !(-20..=15).contains(&got) {
            return Err(PassError::Check(format!(
                "park ended at {got}, expected about 0"
            )));
        }
        Ok(got)
    }

    pub(crate) fn expect_at(&mut self, m: &XMove, tol: i32) -> Result<i32, PassError> {
        self.wait_profile_done()?;
        let got = self.wait_settled(Duration::from_millis(250), Duration::from_secs(8))?;
        if (got - m.to).abs() > tol {
            return Err(PassError::Check(format!(
                "carriage at {got}, expected {} ± {tol}",
                m.to
            )));
        }
        Ok(got)
    }

    fn pulse_fire_state(&mut self) -> Result<(), PrinterError> {
        // Bit-6 pulse around 0x4108 = 0x0C (job start; replicated verbatim).
        let mut w: Vec<(u16, u8)> = le32(0x4134, 1).collect();
        w.push((0x410B, 0x5E));
        self.write(&w)?;
        self.write(&[(0x410B, 0x5E), (0x4108, 0x0C)])?;
        self.write(&[(0x410B, 0x1E)])
    }

    /// Make sure no raster data from an earlier (aborted) job is left in the
    /// pipe: push out any stuck tail with a zero-length packet, reset, and
    /// require the received counter to stay at 0.
    fn flush_raster(&mut self, log: &mut dyn FnMut(&str)) -> Result<(), PassError> {
        for attempt in 0..5 {
            self.board_mut()
                .bulk_out_end(EP_RASTER, &[], Duration::from_secs(2))
                .map_err(PrinterError::from)?;
            self.sleep(Duration::from_millis(200));
            let stale = self.read_u32(0x4040)?;
            self.job_reset()?;
            self.sleep(Duration::from_millis(100));
            if self.read_u32(0x4040)? == 0 && stale == 0 {
                return Ok(());
            }
            log(&format!(
                "flushed {stale} stale words from an earlier job (attempt {})",
                attempt + 1
            ));
        }
        Err(PassError::Check(
            "could not flush stale raster data; power-cycle the printer".into(),
        ))
    }

    /// Lower the tray by `len` steps (not to the sensor): the vendor's job
    /// start does this from capped (3350) to 1900 and holds it there during
    /// the 5 s head block. Waits for the profile to end (0x400F bit 0).
    pub fn tray_lower_by(&mut self, len: u32) -> Result<(), PassError> {
        if let Some(why) = crate::station::refusal() {
            return Err(PassError::Check(why));
        }
        self.wait_profile_done()?;
        self.write(&[(0x400B, 0xC0)])?;
        let mut w: Vec<(u16, u8)> = le32(0x4050, PROFILE_SEEK.table_len as u32)
            .take(2)
            .collect();
        w.extend(le32(0x405C, PROFILE_SEEK.divider));
        w.extend(le32(0x4054, len));
        w.push((0x40C0, 0x38));
        w.push((0x400B, 0xC4));
        self.write(&w)?;
        self.write(&[(0x400B, 0xC1)])?;
        self.write(&[(0x400B, 0xC0)])?;
        self.sleep(Duration::from_millis(100));
        self.wait_reg(0x400F, Duration::from_secs(10), |v| v & 0x01 != 0)?;
        Ok(())
    }

    /// Lower the maintenance tray (cap + wiper) to its home sensor.
    ///
    /// `0x400B` commands with bit 7 set (c4/c1/c0) move the TRAY, not the
    /// carriage; `0x40C0` = 0x38 selects "down until the sensor", 0x3A
    /// "up by 0x4054 steps" (MAINT_SPEC: 58/58 tray commands, X never
    /// moved). Ends when `0x400F` bit 1 (tray on sensor) is set and
    /// `0x4A0C` bit 1 (tray off sensor) is clear. The vendor only moves the
    /// carriage with the tray down (150/150 X moves, except the wipe).
    pub fn tray_down(&mut self) -> Result<(), PassError> {
        if let Some(why) = crate::station::refusal() {
            return Err(PassError::Check(why));
        }
        self.wait_profile_done()?;
        self.write(&[(0x400B, 0xC0)])?;
        let mut w: Vec<(u16, u8)> = le32(0x4050, PROFILE_SEEK.table_len as u32)
            .take(2)
            .collect();
        w.extend(le32(0x405C, PROFILE_SEEK.divider));
        w.extend(le32(0x4054, 3600));
        w.push((0x40C0, 0x38));
        w.push((0x400B, 0xC4));
        self.write(&w)?;
        self.write(&[(0x400B, 0xC1)])?;
        self.write(&[(0x400B, 0xC0)])?;
        self.sleep(Duration::from_millis(50));
        self.wait_reg(0x400F, Duration::from_secs(10), |v| v & 0x03 == 0x03)?;
        self.wait_reg(0x4A0C, Duration::from_secs(2), |v| v & 0x02 == 0)?;
        Ok(())
    }

    /// Final capping step, exactly as the vendor ends every job (14/14):
    /// X motor released (`0x40C0` = 0x3A), then a seek of length 3350. The
    /// carriage does not travel (it stays at home in the capture); this
    /// settles the head into the cap. Only allowed at home.
    pub fn cap(&mut self) -> Result<(), PassError> {
        self.cap_with(false).map(|_| ())
    }

    /// [`Self::cap`], but instead of always waiting [`CAP_WAIT_MS`] it
    /// stops as soon as the tray-up has ended and is confirmed as
    /// `maint::tray_up` checks it: `0x400F` bit 0 back (move done) and then
    /// `0x400F` = 0x19 with `0x4A0C` bit 1 set (tray raised). Never waits
    /// longer than [`Self::cap`]; without the confirmation within that time
    /// it ends exactly as [`Self::cap`] does. Used after the start-up (the
    /// vendor polls `0x400F` there too: 1.24–1.34 s, CAPTURE015 §2).
    pub fn cap_confirmed(&mut self) -> Result<CapEnd, PassError> {
        self.cap_with(true)
    }

    fn cap_with(&mut self, confirm: bool) -> Result<CapEnd, PassError> {
        if let Some(why) = crate::station::refusal() {
            return Err(PassError::Check(why));
        }
        self.wait_profile_done()?;
        let p = self.wait_settled(Duration::from_millis(200), Duration::from_secs(5))?;
        if !(-15..=15).contains(&p) {
            return Err(PassError::Check(format!(
                "cap refused: carriage at {p}, not at home"
            )));
        }
        // "Up by 3350" is relative: start from the sensor or it over-travels.
        if self.read(&[0x400F])?[0] & 0x02 == 0 {
            self.tray_down()?;
        }
        self.write(&[(0x400B, 0xC0)])?;
        self.write(&[(0x40C0, 0x3A)])?;
        let mut w: Vec<(u16, u8)> = le32(0x4050, PROFILE_SEEK.table_len as u32)
            .take(2)
            .collect();
        w.extend(le32(0x405C, PROFILE_SEEK.divider));
        w.extend(le32(0x4054, 3350));
        w.push((0x400B, 0xC4));
        self.write(&w)?;
        self.write(&[(0x400B, 0xC1)])?;
        self.write(&[(0x400B, 0xC0)])?;
        if !confirm {
            self.idle(CAP_WAIT_MS)?;
            return Ok(CapEnd::Waited);
        }
        let t0 = self.now();
        let end = t0 + Duration::from_millis(CAP_WAIT_MS);
        let mut beat = t0;
        let mut started = false;
        self.sleep(Duration::from_millis(20));
        while self.now() < end {
            // The vendor's 0x4008 heartbeat, as in `idle`.
            if self.now() - beat >= Duration::from_millis(90) {
                self.write(&[(0x4008, 0x11)])?;
                beat = self.now();
            }
            let v = self.read(&[0x400F])?[0];
            if v & 0x01 == 0 {
                started = true;
            } else if (started || self.now() - t0 > Duration::from_millis(300))
                && v == 0x19
                && self.read(&[0x4A0C])?[0] & 0x02 != 0
            {
                return Ok(CapEnd::Confirmed(self.now() - t0));
            }
            let left = end.saturating_sub(self.now());
            self.sleep(Duration::from_millis(10).min(left));
        }
        // Not confirmed in time: what `cap` does (it waited this long too).
        let left = end.saturating_sub(self.now());
        self.idle(left.as_millis() as u64)?;
        // The tray still on its bottom sensor after a 3350-step rise: it
        // didn't move (only read when the rise wasn't confirmed).
        if self.read(&[0x4A0C])?[0] & 0x02 == 0 {
            let f = self.read(&[0x400F])?[0];
            let what =
                format!("cap: tray up 3350 never left the bottom sensor (400F={f:#04x} 4A0C=0x00)");
            crate::station::set_fault(what.clone());
            return Err(PassError::Check(format!(
                "{}: {what}",
                crate::station::MESSAGE
            )));
        }
        Ok(CapEnd::Waited)
    }

    /// Head drive and fire off. Safe to call at any time.
    pub fn disarm(&mut self) -> Result<(), PrinterError> {
        self.pump_off()?;
        self.write(&[(0x40E0, 0x20)])?;
        self.write(&[(0x40E0, 0x00)])?;
        self.write(&[(0x400A, 0x52)])?;
        self.write(&limit_writes())
    }

    /// Abort: no arm, head off, wait for the profile to end, seek home.
    pub fn abort(&mut self, dir_bits: u8) -> Result<(), PassError> {
        // FIRST: the cap pump. An abort during the job-start pause once left
        // it running until the waste tank overflowed (2026-12-18).
        self.pump_off()?;
        // Canceled during the job-start pause: leave the head block (410B=DE)
        // with the vendor's own exit pulses, as the job start does.
        if self.read(&[0x410B])?[0] == 0xDE {
            self.pulse_fire_state()?;
        }
        self.write(&[(0x410B, dir_bits)])?;
        self.disarm()?;
        // Drop a pass that may still be armed (an error between the arm and
        // its print move) BEFORE the carriage moves: 410B without bit 0 (just
        // written) plus the job reset (`4108=88`), PASS_SPEC §10 q7.
        self.job_reset()?;
        // A feed still running finishes first (bounded; never fatal).
        let _ = self.wait_reg(0x40A0, Duration::from_secs(3), |v| FEED_IDLE.contains(&v));
        // Computed move back toward home (the seek-home command does not travel).
        self.wait_profile_done()?;
        let p = self.wait_settled(Duration::from_millis(200), Duration::from_secs(8))?;
        if p > RETURN_TO + 15 {
            let m = self.move_to(RETURN_TO, self.model().maintenance().return_move, &[])?;
            self.expect_at(&m, TOLERANCE)?;
        }
        self.park()?;
        self.job_reset()?;
        // Job end: the idle-motor (capping) configuration back, as the
        // vendor does before capping.
        self.write(&self.idle_restore())?;
        self.cap()?;
        Ok(())
    }

    /// Front-panel keys during a job (CAPTURE010; [`JobControl::panel_key`]):
    /// one read of `0x400D` at a safe point (a pass boundary or the pause
    /// loop), the acknowledge only when a key is pending. RETURN asks
    /// "Cancel print?" on the panel, ENTER then cancels through `ctl`,
    /// RETURN again (or the app) withdraws the question.
    /// `restore` is what the panel shows again when the question goes away.
    fn job_keys(
        &mut self,
        ctl: &JobControl,
        restore: &[String; 4],
        log: &mut dyn FnMut(&str),
    ) -> Result<(), PassError> {
        use crate::control::PromptChange;
        if let Some(k) = self.poll_key()? {
            match ctl.panel_key(k) {
                PromptChange::Asked => {
                    log("panel RETURN: cancel print? (ENTER = yes, RETURN = no)")
                }
                PromptChange::Dismissed => log("panel RETURN: printing on"),
                PromptChange::Canceled => log("panel ENTER: cancel confirmed"),
                PromptChange::None => {}
            }
        }
        let asked = ctl.cancel_prompt();
        if asked != self.cancel_prompt_shown {
            self.cancel_prompt_shown = asked;
            if asked {
                let _ = self.show([
                    &opendtf_protocol::display::centred("Cancel print?"),
                    "ENTER  = yes",
                    "RETURN = no",
                    "",
                ]);
            } else if !ctl.cancel_requested() {
                let _ = self.show([&restore[0], &restore[1], &restore[2], &restore[3]]);
            }
        }
        Ok(())
    }

    /// [`Printer::idle`] that stops early with [`PassError::Canceled`] when
    /// the job is canceled.
    fn idle_ctl(&mut self, ms: u64, ctl: &JobControl) -> Result<(), PassError> {
        let end = self.now() + Duration::from_millis(ms);
        while self.now() < end {
            if ctl.cancel_requested() {
                return Err(PassError::Canceled);
            }
            let left = end.saturating_sub(self.now()).as_millis() as u64;
            self.idle(left.min(90))?;
        }
        Ok(())
    }

    /// Bring the carriage home from anywhere in range, park and cap, with
    /// the pump off and nothing armed (used after `travel-test`). Planned
    /// from the latched position at rest, like every other move.
    pub fn return_home_and_cap(&mut self, log: &mut dyn FnMut(&str)) -> Result<i32, PassError> {
        self.pump_off()?;
        self.wait_profile_done()?;
        let p = self.wait_settled(Duration::from_millis(200), Duration::from_secs(8))?;
        if p > RETURN_TO + 15 {
            log(&format!("returning from {p} to {RETURN_TO}"));
            let m = self.move_to(RETURN_TO, self.model().maintenance().return_move, &[])?;
            self.expect_at(&m, TOLERANCE)?;
        }
        let home = self.park()?;
        log(&format!("parked at {home}"));
        self.cap()?;
        log("capped");
        Ok(home)
    }

    /// Move to `to` in hops of at most `max` counts: each planned from the
    /// carriage's settled position and checked on arrival with the usual
    /// tolerance ([`opendtf_protocol::motion::arrive_tolerance`]), so a move
    /// that stops short is caught at once. Returns the settled position at
    /// `to`.
    fn hop_to(
        &mut self,
        to: i32,
        profile: Profile,
        max: i32,
        log: &mut dyn FnMut(&str),
    ) -> Result<i32, PassError> {
        let max = max.max(1);
        let min = self
            .model()
            .maintenance()
            .preroll_min_counts
            .filter(|_| !self.no_preroll_min);
        let mut to = to;
        let mut hops = 0;
        loop {
            let mut at = self.wait_settled(Duration::from_millis(200), Duration::from_secs(8))?;
            // A printer that doesn't run short moves (the original M1630):
            // the target goes further the same way (more run-up), or a
            // detour first, so no hop is shorter than its minimum.
            if let Some(min) = min {
                let left = to - at;
                let d = left.abs();
                let last = d - ((d + max - 1) / max - 1) * max;
                if left != 0 && last < min {
                    let (detour, t) = opendtf_protocol::motion::short_move_plan(
                        at,
                        to,
                        min,
                        Some(max),
                        &self.limits,
                    );
                    if let Some(p) = detour {
                        let m = self.move_to(p, profile, &[])?;
                        at = self.expect_at(
                            &m,
                            opendtf_protocol::motion::arrive_tolerance(m.from, m.to),
                        )?;
                        hops += 1;
                        log(&format!(
                            "pre-roll {to}: detour to {p} (at {at}) for a long enough move"
                        ));
                    }
                    if t != to {
                        log(&format!(
                            "pre-roll {to} moved to {t} for a long enough move"
                        ));
                        to = t;
                    }
                }
            }
            let left = to - at;
            let next = if left.abs() > max {
                at + max * left.signum()
            } else {
                to
            };
            let m = self.move_to(next, profile, &[])?;
            let got =
                self.expect_at(&m, opendtf_protocol::motion::arrive_tolerance(m.from, m.to))?;
            hops += 1;
            if next == to {
                log(&format!("pre-roll {to} reached in {hops} hops (at {got})"));
                return Ok(got);
            }
            if hops > 40 {
                return Err(PassError::Check(format!(
                    "pre-roll {to}: still at {got} after {hops} hops"
                )));
            }
        }
    }

    /// One long positioning move to `to` on `long` (the print setting,
    /// nothing armed), checked on arrival with the usual tolerance once the
    /// carriage has settled. If it stops short (between where it started and
    /// the target) it finishes in checked hops on `hop` from where it is;
    /// anywhere else stops the job.
    fn one_long_move(
        &mut self,
        to: i32,
        long: Profile,
        hop: Profile,
        max: i32,
        log: &mut dyn FnMut(&str),
    ) -> Result<i32, PassError> {
        let m = self.move_to(to, long, &[])?;
        let tol = opendtf_protocol::motion::arrive_tolerance(m.from, m.to);
        self.wait_profile_done()?;
        let got = self.wait_settled(Duration::from_millis(250), Duration::from_secs(8))?;
        if (got - m.to).abs() <= tol {
            log(&format!("pre-roll {to} reached in one move (at {got})"));
            return Ok(got);
        }
        let (lo, hi) = (m.from.min(m.to), m.from.max(m.to));
        if !(lo - tol..=hi + tol).contains(&got) {
            return Err(PassError::Check(format!(
                "carriage at {got} after a move from {} to {to}: stopping",
                m.from
            )));
        }
        log(&format!(
            "pre-roll {to}: one move stopped at {got}; finishing in hops"
        ));
        self.hop_to(to, hop, max, log)
    }

    /// Move to `to` (counts) from the commanded step counter `cmd`, as soon
    /// as the previous profile has ended, after checking the in-flight
    /// encoder against the commanded position.
    fn fast_move(
        &mut self,
        cmd: &mut i64,
        to: i32,
        profile: Profile,
        extra: &[(u16, u8)],
    ) -> Result<(), PassError> {
        if !(self.limits.min_target..=self.limits.max_target).contains(&to) {
            return Err(PassError::Check(format!(
                "move target {to} outside the safe range {}..={}",
                self.limits.min_target, self.limits.max_target
            )));
        }
        self.wait_profile_done()?;
        let enc = self.position()?;
        if (enc - cmd_counts(*cmd)).abs() > IN_FLIGHT_TOL {
            return Err(PassError::Check(format!(
                "carriage at {enc} but commanded {}: stopping",
                cmd_counts(*cmd)
            )));
        }
        let target = (to as f64 * X_STEPS_PER_COUNT).round() as i64;
        let delta = target - *cmd;
        if delta == 0 {
            return Ok(());
        }
        let m = XMove {
            from: cmd_counts(*cmd),
            to,
            direction: if delta > 0 {
                opendtf_protocol::motion::Direction::Away
            } else {
                opendtf_protocol::motion::Direction::Toward
            },
            steps: delta.unsigned_abs() as u32,
            profile,
        };
        let mut w = opendtf_protocol::motion::x_move_writes(&m);
        w.retain(|&(a, _)| a != 0x40C0); // motor already enabled (checked at job start)
        let b = idle_400b(self.read(&[0x400B])?[0]);
        self.write(&[(0x400B, b)])?;
        let (setup, strobes) = w.split_at(w.len() - 2);
        let mut first = extra.to_vec();
        first.extend_from_slice(setup);
        self.write(&first)?;
        for s in strobes {
            self.write(std::slice::from_ref(s))?;
        }
        *cmd = target;
        // Make sure the profile has started (0x400F bit 0 clears) before
        // anyone polls "done": never issue a move while one is running.
        // Started = profile busy (bit 0 clear) or the carriage visibly moving.
        let t = self.now();
        loop {
            let last = self.read(&[0x400F])?[0];
            if last & 1 == 0 {
                break;
            }
            if (self.position()? - enc).abs() > 20 {
                break;
            }
            if (self.now() - t) > Duration::from_millis(400) {
                return Err(PassError::Check(format!(
                    "move to {to} did not start (0x400F = {last:#04x}, carriage still near {enc})"
                )));
            }
        }
        Ok(())
    }

    /// Print one pass. `log` receives one line per step.
    pub fn print_one_pass(
        &mut self,
        pass: &Pass,
        buf: &[u8],
        log: &mut dyn FnMut(&str),
    ) -> Result<(), PassError> {
        self.print_passes(&[(*pass, buf)], &[0], log)
    }

    /// Print a sequence of passes (one job) held in memory. `feeds[k]` is the
    /// film feed in motor steps after pass k (0 = none). Every buffer and
    /// every target is validated before anything is sent; then this runs
    /// through the streaming core ([`Printer::print_stream`]), so every
    /// carriage move is planned from a latched position and any failure runs
    /// [`Printer::abort`].
    pub fn print_passes(
        &mut self,
        passes: &[(Pass, &[u8])],
        feeds: &[u32],
        log: &mut dyn FnMut(&str),
    ) -> Result<(), PassError> {
        self.print_passes_ctl(passes, feeds, log, &JobControl::new())
    }

    /// [`Printer::print_passes`] with pause and cancel (see
    /// [`Printer::print_stream_ctl`]).
    pub fn print_passes_ctl(
        &mut self,
        passes: &[(Pass, &[u8])],
        feeds: &[u32],
        log: &mut dyn FnMut(&str),
        ctl: &JobControl,
    ) -> Result<(), PassError> {
        for (i, (pass, buf)) in passes.iter().enumerate() {
            check_buffer(i, pass, buf.len())?;
        }
        let geometry: Vec<Pass> = passes.iter().map(|p| p.0).collect();
        let mut it = passes.iter();
        let mut next = || it.next().map(|(p, b)| (*p, b.to_vec()));
        self.print_stream_ctl(&geometry, feeds, &mut next, log, ctl)
    }

    /// Print a job whose pass buffers are produced one at a time (unlimited
    /// length: only the passes being uploaded are in host memory; the board
    /// holds up to 4 ahead).
    ///
    /// `geometry` is every pass of the job, in order, and `feeds[k]` the film
    /// feed after pass k. Both are validated against this printer's carriage
    /// limits ([`Printer::limits`]) **before any USB traffic**; a job any of
    /// whose passes is out of range is refused without moving anything.
    /// `next_pass` must then yield exactly those passes, in order, with their
    /// buffers; a pass that differs from its validated geometry, a wrong
    /// buffer size, or a source that ends early stops the job (abort: pump
    /// off, head off, carriage home, capped).
    pub fn print_stream(
        &mut self,
        geometry: &[Pass],
        feeds: &[u32],
        next_pass: &mut dyn FnMut() -> Option<(Pass, Vec<u8>)>,
        log: &mut dyn FnMut(&str),
    ) -> Result<(), PassError> {
        self.print_stream_ctl(geometry, feeds, next_pass, log, &JobControl::new())
    }

    /// [`Printer::print_stream`] with pause and cancel ([`JobControl`]).
    ///
    /// * Cancel is honored during the job-start pause, at every pass
    ///   boundary and while paused (a pass already armed finishes first). It
    ///   returns [`PassError::Canceled`] after the normal abort: pump off,
    ///   head drive and fire off, carriage home with computed moves, park,
    ///   cap.
    /// * Pause stops at the next pass boundary with the carriage at rest at
    ///   the run-out point (beyond the fire window), the feed idle and nothing
    ///   armed; after `ctl.park_after()` it parks and caps the head. Resume
    ///   re-validates the position against the commanded counter (or, after
    ///   capping, uncaps from home and re-enables the head) and checks that
    ///   the uploaded passes are still on the board.
    pub fn print_stream_ctl(
        &mut self,
        geometry: &[Pass],
        feeds: &[u32],
        next_pass: &mut dyn FnMut() -> Option<(Pass, Vec<u8>)>,
        log: &mut dyn FnMut(&str),
        ctl: &JobControl,
    ) -> Result<(), PassError> {
        self.print_stream_dir(
            geometry,
            feeds,
            next_pass,
            log,
            ctl,
            PrintDirection::Bidirectional,
        )
    }

    /// [`Printer::print_stream_ctl`] in a print direction.
    ///
    /// **Unidirectional** (CAPTURE009 §2.2): every pass prints away from
    /// home. After a pass's feed has started, the carriage returns home-ward
    /// with [`PROFILE_RETURN`] to the next pass's pre-roll point
    /// (`0x4130 − 850`), computed from the commanded counter and inside the
    /// travel limits like every move; the encoder must agree at rest
    /// (±25 counts) before the next pass is armed, so nothing is armed (and
    /// nothing can fire) during a return. Pause and cancel act at the same
    /// pass boundaries (before the return).
    pub fn print_stream_dir(
        &mut self,
        geometry: &[Pass],
        feeds: &[u32],
        next_pass: &mut dyn FnMut() -> Option<(Pass, Vec<u8>)>,
        log: &mut dyn FnMut(&str),
        ctl: &JobControl,
        direction: PrintDirection,
    ) -> Result<(), PassError> {
        // The printer decides the print motion: every pass gets this
        // printer's model (profile and overrun), whatever made it.
        let geometry: Vec<Pass> = geometry
            .iter()
            .map(|p| p.with_model(self.model()))
            .collect();
        let geometry = &geometry[..];
        // Validate everything before anything moves (no I/O on refusal).
        let feed_plans = match validate_job_dir(geometry, feeds, &self.limits, direction) {
            Ok(f) => f,
            Err(e) => {
                ctl.set_phase(Phase::Ended);
                return Err(e);
            }
        };
        if ctl.cancel_requested() {
            ctl.set_phase(Phase::Ended);
            log("canceled before the job started: nothing was moved");
            return Err(PassError::Canceled);
        }
        let mut src = PassSource::new(geometry, next_pass);
        let r = self.passes_inner(geometry, &feed_plans, &mut src, log, ctl, direction);
        // Whatever happened, the pump is off when the job code returns.
        if let Err(e) = self.pump_off() {
            log(&format!(
                "WARNING: could not switch the pump off: {e}. Switch the printer off."
            ));
        }
        if let Err(e) = &r {
            let canceled = matches!(e, PassError::Canceled);
            if canceled {
                ctl.set_phase(Phase::Canceling);
                log("CANCELING: pump off, head off, carriage home, then capped");
                let l = panel_phase("Canceling...", "");
                let _ = self.show([&l[0], &l[1], &l[2], &l[3]]);
            } else {
                log(&format!("ERROR: {e}. Aborting: head off, carriage home."));
            }
            let dir = geometry.first().map(|p| p.dir_bits()).unwrap_or(0);
            match self.abort(dir) {
                Ok(()) if canceled => {
                    log("canceled: pump off, head off, carriage home, head capped");
                    let l = panel_phase("Canceled", "");
                    let _ = self.show([&l[0], &l[1], &l[2], &l[3]]);
                }
                Ok(()) => {}
                Err(e2) => log(&format!("abort also failed: {e2}. Switch the printer off.")),
            }
        }
        ctl.set_phase(Phase::Ended);
        r
    }

    /// Pause at a pass boundary (after pass `k` of `n`; see
    /// [`Printer::print_stream_ctl`]). Returns when the job may go on, with
    /// `cmd` set to the commanded position to continue from.
    fn pause_point(
        &mut self,
        k: usize,
        n: usize,
        cmd: &mut i64,
        total: u32,
        ctl: &JobControl,
        log: &mut dyn FnMut(&str),
    ) -> Result<(), PassError> {
        // Safe point: the pass is complete, its feed has ended, the carriage
        // is at rest at the run-out (beyond the fire window), nothing armed.
        self.wait_profile_done()?;
        self.wait_reg(0x40A0, Duration::from_secs(3), |v| FEED_IDLE.contains(&v))?;
        let rest = self.wait_settled(Duration::from_millis(200), Duration::from_secs(8))?;
        if (rest - cmd_counts(*cmd)).abs() > TOLERANCE + 20 {
            return Err(PassError::Check(format!(
                "pause: carriage at rest at {rest}, commanded {}",
                cmd_counts(*cmd)
            )));
        }
        let pct = format!("  Print {:.2}%", 100.0 * (k + 1) as f64 / n as f64);
        ctl.set_phase(Phase::Paused);
        let l = panel_phase("Paused", &pct);
        let _ = self.show([&l[0], &l[1], &l[2], &l[3]]);
        log(&format!(
            "paused after pass {}/{n}: carriage at rest at {rest}, feed idle, nothing armed",
            k + 1
        ));
        let t_pause = self.now();
        let mut capped = false;
        loop {
            let restore = panel_phase("Paused", &pct);
            self.job_keys(ctl, &restore, log)?;
            if ctl.cancel_requested() {
                return Err(PassError::Canceled);
            }
            if !ctl.pause_requested() {
                break;
            }
            if !capped && ctl.park_after().is_some_and(|d| self.now() - t_pause >= d) {
                log(&format!(
                    "paused for {:.0} s: parking and capping the head to protect the nozzles",
                    (self.now() - t_pause).as_secs_f64()
                ));
                // Head drive and fire off (pump off first, inside disarm).
                self.disarm()?;
                let p = self.wait_settled(Duration::from_millis(200), Duration::from_secs(8))?;
                if p > RETURN_TO + 15 {
                    let m = self.move_to(RETURN_TO, self.model().maintenance().return_move, &[])?;
                    self.expect_at(&m, TOLERANCE)?;
                }
                self.park()?;
                // The capping configuration back, as at the job end, but no
                // job reset: the uploaded passes stay on the board.
                self.write(&self.idle_restore())?;
                self.cap()?;
                capped = true;
                ctl.set_phase(Phase::PausedCapped);
                let l = panel_phase("Paused", &pct);
                let _ = self.show([&l[0], &l[1], &l[2], "  (head capped)"]);
                log("paused: head capped");
            }
            self.idle(250)?;
        }

        // Resume.
        ctl.set_phase(Phase::Resuming);
        log("resuming");
        let st = self.read(&[0x400F])?[0];
        if crate::printer::status_blocking(st) {
            return Err(PassError::Check(format!(
                "resume: printer reports a blocking state (400f={st:#04x})"
            )));
        }
        if capped {
            self.uncap_for_printing(cmd, log)?;
        } else {
            // Nothing may have moved while paused.
            let p = self.wait_settled(Duration::from_millis(200), Duration::from_secs(5))?;
            if (p - cmd_counts(*cmd)).abs() > TOLERANCE + 20 {
                return Err(PassError::Check(format!(
                    "resume: carriage at {p}, commanded {}: it moved while paused",
                    cmd_counts(*cmd)
                )));
            }
        }
        self.wait_reg(0x40A0, Duration::from_secs(3), |v| FEED_IDLE.contains(&v))?;
        // The passes uploaded ahead must still be on the board.
        let got = self.read_u32(0x4040)?;
        if !words_match(got, total) {
            return Err(PassError::Check(format!(
                "resume: board has {got} words, {total} were sent"
            )));
        }
        let _ = self.show(["    Printing", "    OpenDTF", "", ""]);
        ctl.set_phase(Phase::Running);
        log(&format!("resumed: next pass {}/{n}", k + 2));
        Ok(())
    }

    /// Uncap from home exactly as the job start does: the idle motor
    /// stopped, the tray down to its sensor (from home only), then the head
    /// drive and fire enables of step 5. `cmd` is set from the live position.
    fn uncap_for_printing(
        &mut self,
        cmd: &mut i64,
        log: &mut dyn FnMut(&str),
    ) -> Result<(), PassError> {
        let p = self.wait_settled(Duration::from_millis(200), Duration::from_secs(5))?;
        if !(-15..=15).contains(&p) {
            return Err(PassError::Check(format!(
                "resume: carriage at {p} after capping, not at home"
            )));
        }
        self.write(&IDLE_STOP)?;
        self.seek_home(0x7FFF_FFFF)?;
        self.wait_reg(0x4A0C, Duration::from_secs(2), |v| v & 0x02 == 0)?;
        self.write(&HEAD_CONSTANTS)?;
        self.pulse_fire_state()?;
        self.write(&limit_writes())?;
        self.write(&[(0x400A, 0x72)])?;
        self.write(&[(0x40E0, 0x10)])?;
        self.write(&[(0x40E0, 0x30)])?;
        if self.read(&[0x40C0])?[0] != 0x38 {
            self.write(&[(0x40C0, 0x38)])?;
        }
        let p0 = self.wait_settled(Duration::from_millis(150), Duration::from_secs(5))?;
        *cmd = (p0 as f64 * X_STEPS_PER_COUNT).round() as i64;
        log(&format!("uncapped; carriage at {p0}"));
        Ok(())
    }

    /// Clean the head at a pass boundary (after pass `k` of `n`), then go
    /// on with pass `k + 1` (CAPTURE012 §4.2: the vendor cleans after a
    /// completed home-ward pass whose feed is written, and resumes with the
    /// next pass without moving the film). Built only from tested pieces:
    /// the pause's park and cap, the normal head clean (which ends capped),
    /// and the pause's uncap. The film never moves, so the print stays in
    /// register; the passes uploaded ahead stay on the board.
    fn clean_point(
        &mut self,
        k: usize,
        n: usize,
        cmd: &mut i64,
        total: u32,
        ctl: &JobControl,
        log: &mut dyn FnMut(&str),
    ) -> Result<(), PassError> {
        // Same safe point as a pause: pass done, feed ended, at rest.
        self.wait_profile_done()?;
        self.wait_reg(0x40A0, Duration::from_secs(3), |v| FEED_IDLE.contains(&v))?;
        let rest = self.wait_settled(Duration::from_millis(200), Duration::from_secs(8))?;
        if (rest - cmd_counts(*cmd)).abs() > TOLERANCE + 20 {
            return Err(PassError::Check(format!(
                "clean: carriage at rest at {rest}, commanded {}",
                cmd_counts(*cmd)
            )));
        }
        ctl.set_phase(Phase::Cleaning);
        log(&format!(
            "head clean after pass {}/{n}: parking and capping, then cleaning",
            k + 1
        ));
        // Head drive and fire off (pump off first), carriage home, capped.
        self.disarm()?;
        let p = self.wait_settled(Duration::from_millis(200), Duration::from_secs(8))?;
        if p > RETURN_TO + 15 {
            let m = self.move_to(RETURN_TO, self.model().maintenance().return_move, &[])?;
            self.expect_at(&m, TOLERANCE)?;
        }
        self.park()?;
        self.write(&self.idle_restore())?;
        self.cap()?;
        // The normal head clean: pump off on every path, ends capped.
        let r = crate::maint::clean(self, log);
        let _ = self.pump_off();
        r.map_err(|e| PassError::Check(format!("head clean during the print: {e}")))?;
        if ctl.cancel_requested() {
            return Err(PassError::Canceled);
        }
        // The job's head-board values back (the clean's head block changes
        // 412C and 4128; the vendor leaves them, we restore the job's).
        self.write(&[(0x412C, 0xCE), (0x412D, 0xFF)])?;
        self.write(&[(0x412E, 0x7D), (0x412F, 0x00)])?;
        self.write(&le32(0x4128, 0xBEBC).collect::<Vec<_>>())?;
        self.uncap_for_printing(cmd, log)?;
        self.wait_reg(0x40A0, Duration::from_secs(3), |v| FEED_IDLE.contains(&v))?;
        let got = self.read_u32(0x4040)?;
        if !words_match(got, total) {
            return Err(PassError::Check(format!(
                "after the clean: board has {got} words, {total} were sent"
            )));
        }
        let _ = self.show(["    Printing", "    OpenDTF", "", ""]);
        ctl.set_phase(Phase::Running);
        log(&format!("head clean done; next pass {}/{n}", k + 2));
        Ok(())
    }

    /// Upload one pass buffer and check the board's running word counter
    /// (`0x4040`, cleared by the job reset) against everything sent in this
    /// job. The counter updates in 512-byte chunks and can briefly read short
    /// or long mid-update, so wait for it to settle on the exact total.
    fn upload(&mut self, buf: &[u8], w: u32, total: &mut u32) -> Result<(), PassError> {
        // The vendor sends raster data in 2 MiB transfers (capture 005: a
        // 4.95 MB nozzle check went as 2 MiB + 2 MiB + rest and counted
        // exactly). One 4.95 MB transfer left the board 5 632 bytes short.
        let chunks: Vec<&[u8]> = buf.chunks(2 * 1024 * 1024).collect();
        for (i, chunk) in chunks.iter().enumerate() {
            let b = self.board_mut();
            if i + 1 == chunks.len() {
                b.bulk_out_end(EP_RASTER, chunk, Duration::from_secs(20))
            } else {
                b.bulk_out(EP_RASTER, chunk, Duration::from_secs(20))
            }
            .map_err(PrinterError::from)?;
        }
        *total += w * 360;
        let t = self.now();
        loop {
            let got = self.read_u32(0x4040)?;
            if words_match(got, *total) {
                return Ok(());
            }
            if (self.now() - t) > Duration::from_millis(800) {
                return Err(PassError::Check(format!(
                    "upload: board counted {got} words in this job, expected {total}"
                )));
            }
            self.sleep(Duration::from_millis(2));
        }
    }

    fn passes_inner(
        &mut self,
        passes: &[Pass],
        feed_plans: &[Option<YFeed>],
        src: &mut PassSource<'_, '_>,
        log: &mut dyn FnMut(&str),
        ctl: &JobControl,
        direction: PrintDirection,
    ) -> Result<(), PassError> {
        let uni = direction == PrintDirection::Unidirectional;
        // 0. The cap pump must be off before anything else.
        self.pump_off()?;
        // 1. Pre-checks.
        let st = self.read(&[0x400F, 0x40A0, 0x40D6])?;
        log(&format!(
            "status 400f={:#04x} 40a0={:#04x} 40d6={:#04x}",
            st[0], st[1], st[2]
        ));
        // 0x400F: 0x19 idle / 0x13 at home are the only resting values the
        // vendor ever saw; bits 2 and 5 (e.g. 0x37) mean the board refuses
        // moves (seen 2026-12-18; cause not yet known: cover open?).
        if crate::printer::status_blocking(st[0]) {
            return Err(PassError::Check(format!(
                "printer reports a blocking state (400f={:#04x}): is the cover open or something in the way?",
                st[0]
            )));
        }
        // 0x40D6 is the flash status: 0x11 while the vendor programs flash,
        // 0x00 after the vendor's start-up (its flash read), and 0x02 from
        // power-on until then (seen 2026-12-19: 0x02 persists across a power
        // cycle). We never touch flash, so only another value blocks a job.
        let flash_idle = matches!(st[2], 0x00 | 0x02);
        if st[0] & 1 == 0 || !FEED_IDLE.contains(&st[1]) || !flash_idle {
            return Err(PassError::Check(format!(
                "printer is not idle (400f={:#04x} 40a0={:#04x} 40d6={:#04x}; run `opendtf init` first)",
                st[0], st[1], st[2]
            )));
        }
        let p = self.wait_settled(Duration::from_millis(200), Duration::from_secs(3))?;
        log(&format!("carriage at {p}"));
        if !(-15..=15).contains(&p) {
            return Err(PassError::Check(format!(
                "carriage at {p}: run `opendtf park` first"
            )));
        }

        let _ = self.show(["    Printing", "    OpenDTF", "", ""]);
        // 2. Job start + seek home.
        log("job start, seek home");
        self.job_reset()?;
        self.write(&IDLE_STOP)?;
        self.job_reset()?;
        self.flush_raster(log)?;
        if self.read(&[0x400F])?[0] & 0x02 == 0 {
            // Capped (tray up, 3350): lower to this printer's job height like
            // the vendor (the Pro's 1900; Wellprint's 1000 on the original).
            let h = self.model().maintenance().job_tray_height;
            self.tray_lower_by(crate::maint::TRAY_CAP - h)?;
        }

        // The first passes (up to 4) are taken from the source now, before
        // the pump goes on, so the timed pump window never waits on encoding.
        let ahead = passes.len().min(4);
        let first: Vec<Vec<u8>> = (0..ahead).map(|_| src.take()).collect::<Result<_, _>>()?;

        // 3. Head-board set-up (constants identical in every captured job).
        log("head-board set-up (5 s pause as the driver does)");
        // Cap pump ON (vendor: ~5 s during the pause), this model's pump bit.
        self.write(&[(0x401E, self.model().pump_bit())])?;
        let pump_on = self.now();
        self.write(&[(0x401F, 0x00)])?;
        self.write(&[(0x412C, 0xCE), (0x412D, 0xFF)])?;
        self.write(&[(0x412E, 0x7D), (0x412F, 0x00)])?;
        self.write(&HEAD_CONSTANTS)?;
        self.write(&[(0x4160, 0xFF), (0x4161, 0xFF)])?;
        self.write(&le32(0x4128, 0xBEBC).collect::<Vec<_>>())?;
        self.write(&le32(0x4130, 0).collect::<Vec<_>>())?;
        self.write(&le32(0x4134, 1).collect::<Vec<_>>())?;
        let b = self.read(&[0x410B])?[0] | 0x10;
        self.write(&[(0x410B, b)])?;
        self.write(&[(0x410B, b)])?;
        self.write(&[(0x410B, 0xDE)])?;
        self.idle_ctl(900, ctl)?;
        // 4. Upload up to 4 passes ahead (vendor look-ahead), during the pause.
        let t_up = self.now();
        let mut total: u32 = self.read_u32(0x4040)? & 0x00FF_FFFF;
        if total != 0 {
            log(&format!(
                "note: upload counter at {total} before the first upload"
            ));
        }
        for (pass, buf) in passes[..ahead].iter().zip(first) {
            self.upload(&buf, pass.columns(), &mut total)?;
        }
        log(&format!(
            "uploaded {ahead} of {} passes ({} ms)",
            passes.len(),
            (self.now() - t_up).as_millis()
        ));
        // The spit: the pump runs this printer's time (the Pro's ≈ 5 s, the
        // 900 ms set-up pause included; Wellprint's 4 s on the original).
        let spit = self.model().maintenance().spit_ms.saturating_sub(900);
        self.idle_ctl(
            spit.saturating_sub((self.now() - t_up).as_millis() as u64),
            ctl,
        )?;
        self.pulse_fire_state()?;
        self.pump_off()?;
        let pumped = self.now() - pump_on;
        log(&format!("pump ran {:.1} s", pumped.as_secs_f64()));
        if pumped > PUMP_MAX {
            return Err(PassError::Check(format!(
                "the pump ran {:.1} s, more than the {:.0} s limit",
                pumped.as_secs_f64(),
                PUMP_MAX.as_secs_f64()
            )));
        }
        self.write(&[(0x401F, 0x00)])?;
        self.pulse_fire_state()?;
        // Second seek, after the head set-up and before the enables, exactly
        // where the vendor does it (from home; it does not travel).
        self.seek_home(0x7FFF_FFFF)?;

        // 5. Constants, fire enables.
        self.write(&HEAD_CONSTANTS)?;
        self.pulse_fire_state()?;
        self.write(&limit_writes())?;
        self.write(&[(0x400A, 0x72)])?;
        self.write(&[(0x40E0, 0x10)])?;
        self.write(&[(0x40E0, 0x30)])?;

        // 6. Passes, vendor-speed flow (PASS_SPEC §4.3): moves are computed
        // from a commanded step counter `cmd` and issued as soon as the
        // previous profile ends (0x400F bit 0), without waiting for the
        // carriage to come to rest. Before every move the latched encoder
        // must agree with the commanded position within IN_FLIGHT_TOL
        // (the carriage lags the profile by up to ~150 counts); every target
        // stays inside the printer's limits; firing is checked on every pass.
        if self.read(&[0x40C0])?[0] != 0x38 {
            self.write(&[(0x40C0, 0x38)])?;
        }
        if ctl.cancel_requested() {
            return Err(PassError::Canceled);
        }
        let p0 = self.wait_settled(Duration::from_millis(150), Duration::from_secs(5))?;
        let mut cmd: i64 = (p0 as f64 * X_STEPS_PER_COUNT).round() as i64;
        let t_job = self.now();
        // Gang-sheet gaps: a feed longer than the job's usual one skips
        // unprinted rows (the weave leaves empty passes out), so the pass
        // before it ends an item. Scheduled cleans prefer these.
        let gap_after = item_gaps(feed_plans);
        for (k, pass) in passes.iter().enumerate() {
            let w = pass.columns();
            let t_pass = self.now();
            // Each pass's window is sized to its own ink, so its pre-roll
            // moves pass to pass. When the carriage already has at least the
            // overrun of run-up before this pass's window (firing is
            // encoder-locked, so more run-up is harmless) and the run-out is
            // inside the limits, the print move starts from where it is
            // instead of a separate slow move to the pre-roll.
            let at = cmd_counts(cmd);
            let reposition = (at - pass.pre_roll()).abs() > TOLERANCE
                && (self.always_reposition
                    || !runup_ok(at, pass, self.model().overrun(), &self.limits));
            if reposition {
                // Unidirectional: after an away pass the carriage returns
                // home-ward to this pass's pre-roll, nothing armed.
                let ret = uni && k > 0 && pass.pre_roll() < cmd_counts(cmd);
                // The original M1630's fast return isn't decoded: it returns
                // with the slow profile (the Pro's is unchanged).
                let profile = if ret && self.model().fast_return() {
                    PROFILE_RETURN
                } else {
                    self.model().maintenance().preroll_move
                };
                let mt = self.model().maintenance();
                // A printer that doesn't run short moves (the original
                // M1630): the pre-roll goes further back (more run-up), or a
                // detour first at the ends of the travel.
                let mut target = pass.pre_roll();
                if let Some(min) = mt.preroll_min_counts.filter(|_| !self.no_preroll_min)
                    && profile == mt.preroll_move
                {
                    let at = cmd_counts(cmd);
                    let d = (target - at).abs();
                    // One long move on the print setting needs no hop
                    // planning (its fallback hops plan their own).
                    let long = mt.long_move_min_counts.is_some_and(|m| d >= m);
                    let (detour, t) = if long {
                        (None, target)
                    } else {
                        opendtf_protocol::motion::short_move_plan(
                            at,
                            target,
                            min,
                            mt.preroll_max_counts.filter(|_| !self.no_preroll_hops),
                            &self.limits,
                        )
                    };
                    if let Some(p) = detour {
                        self.fast_move(&mut cmd, p, profile, &[])?;
                        log(&format!(
                            "pre-roll for pass {}: detour to {p} before {target}",
                            k + 1
                        ));
                    }
                    if t != target {
                        log(&format!(
                            "pre-roll for pass {}: {target} -> {t} (moves of at least {min} counts)",
                            k + 1
                        ));
                        target = t;
                    }
                }
                match mt.preroll_max_counts {
                    // A printer whose pre-roll move is only proven over short
                    // distances (the original M1630): a long one goes in
                    // checked hops from the settled position.
                    Some(max)
                        if !self.no_preroll_hops
                            && profile == mt.preroll_move
                            && (target - cmd_counts(cmd)).abs() > max =>
                    {
                        let got = match mt.long_move_min_counts {
                            Some(min) if (target - cmd_counts(cmd)).abs() >= min => {
                                self.one_long_move(target, pass.print_profile(), profile, max, log)?
                            }
                            _ => self.hop_to(target, profile, max, log)?,
                        };
                        cmd = (got as f64 * X_STEPS_PER_COUNT).round() as i64;
                    }
                    _ => self.fast_move(&mut cmd, target, profile, &[])?,
                }
                if ret {
                    self.wait_profile_done()?;
                    let rest =
                        self.wait_settled(Duration::from_millis(60), Duration::from_secs(3))?;
                    if (rest - cmd_counts(cmd)).abs() > RETURN_TOL {
                        return Err(PassError::Check(format!(
                            "pass {k}: after the return the carriage is at {rest}, commanded {}",
                            cmd_counts(cmd)
                        )));
                    }
                }
            }

            // Arm (vendor: after the profile ends, with the feed finished).
            self.wait_profile_done()?;
            let dir = pass.dir_bits();
            self.write(&[(0x410B, dir)])?;
            self.write(&pass.window_writes())?;
            self.wait_reg(0x40A0, Duration::from_secs(3), |v| FEED_IDLE.contains(&v))?;
            self.write(&[(0x410B, dir)])?;
            self.write(&[(0x410B, dir | 1)])?;
            let start = self.now();
            let armed = loop {
                let v = self.read(&[0x410E])?[0];
                if v & 0x07 == 0x06 || (self.now() - start) > Duration::from_millis(300) {
                    break v;
                }
                self.sleep(Duration::from_millis(1));
            };
            self.write(&[(0x410B, dir)])?;
            if armed & 0x07 != 0x06 {
                return Err(PassError::Check(format!(
                    "pass {k}: arm not acknowledged (410e={armed:#04x})"
                )));
            }
            self.write(&[(0x400A, 0x72)])?;
            self.write(&[(0x40E0, 0x30)])?;
            self.write(&limit_writes())?;

            // Print move; watch the firing follow the carriage.
            // The pass's speed: one of the three captured print profiles,
            // only ever on this move (CAPTURE011 §2.1).
            self.fast_move(
                &mut cmd,
                pass.run_out(),
                pass.print_profile(),
                &[(0x4AE0, 0x00)],
            )?;
            let t0 = self.now();
            let mut first_fire: Option<i32> = None;
            let mut early = false;
            loop {
                let st = self.read(&[0x410E])?[0];
                if first_fire.is_none() {
                    let n = self.read_u32(0x4138)?;
                    if n > 0 {
                        let pos = self.position()?;
                        first_fire = Some(pos);
                        let ahead = match pass.direction {
                            opendtf_protocol::motion::Direction::Toward => pos - pass.fire_start(),
                            opendtf_protocol::motion::Direction::Away => pass.fire_start() - pos,
                        };
                        // Columns fire one per count, so by the time we see
                        // n > 0 the carriage is up to n counts inside.
                        early = ahead > 40;
                    }
                }
                if st == 0x05 {
                    break;
                }
                if (self.now() - t0) > Duration::from_secs(4) {
                    return Err(PassError::Check(format!(
                        "pass {k}: 410e still {st:#04x} after 4 s"
                    )));
                }
            }
            let fired = self.read_u32(0x4138)?;
            let got = self.read_u32(0x4040)?;
            if !words_match(got, total) {
                return Err(PassError::Check(format!(
                    "pass {k}: board has {got} words, {total} were sent"
                )));
            }
            if fired != w - 1 || early {
                return Err(PassError::Check(format!(
                    "pass {k}: firing check failed (fired {} of {w}, first at {first_fire:?}, window {}..{})",
                    fired + 1,
                    pass.fire_start(),
                    pass.fire_end()
                )));
            }

            // Feed during the run-out / turnaround, then upload 4 ahead.
            if let Some(f) = &feed_plans[k] {
                self.wait_reg(0x40A0, Duration::from_secs(3), |v| FEED_IDLE.contains(&v))?;
                for g in opendtf_protocol::motion::y_feed_writes(f) {
                    self.write(&g)?;
                }
            }
            if let Some(p4) = passes.get(k + 4) {
                // Pulled from the source only now: host memory holds this
                // one buffer, dropped as soon as it is on the board.
                let b4 = src.take()?;
                self.upload(&b4, p4.columns(), &mut total)?;
            }
            if k % 6 == 5 || k + 1 == passes.len() {
                let pct = format!(
                    "  Print {:.2}%",
                    100.0 * (k + 1) as f64 / passes.len() as f64
                );
                let _ = self.show([&pct, "", "", "Stop      Pause"]);
            }
            ctl.count_pass();
            log(&format!(
                "pass {}/{}: {} {w} cols, first fire at {first_fire:?} (window {}..{}), {:.2} s, \
                 repositioned {}, {:.1} s total",
                k + 1,
                passes.len(),
                if dir == 0 { "<-" } else { "->" },
                pass.fire_start(),
                pass.fire_end(),
                (self.now() - t_pass).as_secs_f64(),
                if reposition { "yes" } else { "no" },
                (self.now() - t_job).as_secs_f64()
            ));
            // Pass boundary: the only place a running job stops on request.
            if k + 1 < passes.len() {
                let pct = format!(
                    "  Print {:.2}%",
                    100.0 * (k + 1) as f64 / passes.len() as f64
                );
                let restore = [pct, String::new(), String::new(), "Stop      Pause".into()];
                self.job_keys(ctl, &restore, log)?;
                if ctl.cancel_requested() {
                    return Err(PassError::Canceled);
                }
                // A clean, on request or once the pass counter reaches the
                // interval, only with the carriage on the home side: after a
                // home-ward pass (bidirectional), or after any pass when
                // unidirectional. A scheduled clean waits for a gang-sheet
                // gap when one is near ([`CLEAN_GAP_LOOKAHEAD`]).
                let home_side = |j: usize| {
                    uni || passes[j].direction == opendtf_protocol::motion::Direction::Toward
                };
                let scheduled = ctl.clean_due()
                    && (gap_after[k]
                        || !(k + 1..(k + 1 + CLEAN_GAP_LOOKAHEAD).min(passes.len() - 1))
                            .any(|j| gap_after[j] && home_side(j)));
                if (ctl.clean_requested() || scheduled) && home_side(k) {
                    ctl.take_clean_request();
                    self.clean_point(k, passes.len(), &mut cmd, total, ctl, log)?;
                    ctl.reset_passes_since_clean();
                }
                if ctl.pause_requested() {
                    self.pause_point(k, passes.len(), &mut cmd, total, ctl, log)?;
                }
            }
        }
        // Back at rest: the encoder must match the commanded position.
        self.wait_profile_done()?;
        let rest = self.wait_settled(Duration::from_millis(200), Duration::from_secs(8))?;
        if (rest - cmd_counts(cmd)).abs() > TOLERANCE + 20 {
            return Err(PassError::Check(format!(
                "after the passes the carriage is at {rest}, commanded {}",
                cmd_counts(cmd)
            )));
        }
        log(&format!(
            "{} passes in {:.1} s; carriage at rest at {rest} (commanded {})",
            passes.len(),
            (self.now() - t_job).as_secs_f64(),
            cmd_counts(cmd)
        ));

        // 7. Disarm, return toward home, job end.
        self.wait_reg(0x40A0, Duration::from_secs(3), |v| FEED_IDLE.contains(&v))?;
        self.disarm()?;
        log(&format!("returning to {RETURN_TO}"));
        let m = self.move_to(RETURN_TO, self.model().maintenance().return_move, &[])?;
        self.expect_at(&m, TOLERANCE)?;
        self.job_reset()?;
        self.write(&self.idle_restore())?;
        let home = self.park()?;
        log(&format!("parked at {home}"));
        self.cap()?;
        log("capped");
        let _ = self.show(["Print 100.00%", "", "", ""]);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opendtf_protocol::motion::{Direction, print_limits};
    use opendtf_protocol::pass::DEFAULT_ORIGIN;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn pass(k: usize, x1: u32) -> Pass {
        Pass {
            x0: 0,
            x1,
            direction: if k.is_multiple_of(2) {
                Direction::Away
            } else {
                Direction::Toward
            },
            origin: DEFAULT_ORIGIN,
            speed: opendtf_protocol::pass::PrintSpeed::High,
            home_adjust: 0,
            model: opendtf_protocol::model::PrinterModel::Pro,
        }
    }

    /// Drive a source in exactly the order `passes_inner` does: up to 4
    /// taken before the job-start pause and uploaded during it, then after pass k the upload of
    /// pass k + 4. Each buffer is dropped once "uploaded".
    fn consume_like_the_driver(src: &mut PassSource<'_, '_>, n: usize, live: &AtomicUsize) {
        let first: Vec<Vec<u8>> = (0..n.min(4)).map(|_| src.take().unwrap()).collect();
        for b in first {
            drop(b);
            live.fetch_sub(1, Ordering::SeqCst);
        }
        for k in 0..n {
            if k + 4 < n {
                drop(src.take().unwrap());
                live.fetch_sub(1, Ordering::SeqCst);
            }
        }
        assert_eq!(src.taken(), n);
    }

    #[test]
    fn a_200_pass_stream_holds_at_most_a_few_buffers() {
        let n = 200;
        let geometry: Vec<Pass> = (0..n)
            .map(|k| pass(k, 2_000 + (k as u32 % 7) * 16))
            .collect();
        let live = AtomicUsize::new(0);
        let peak = AtomicUsize::new(0);
        let made = AtomicUsize::new(0);
        let producer = geometry.iter().map(|p| {
            let now = live.fetch_add(1, Ordering::SeqCst) + 1;
            peak.fetch_max(now, Ordering::SeqCst);
            made.fetch_add(1, Ordering::SeqCst);
            (*p, vec![0u8; p.columns() as usize * 720])
        });
        prefetch(producer, PREFETCH_DEPTH, |next| {
            let mut src = PassSource::new(&geometry, next);
            consume_like_the_driver(&mut src, n, &live);
        });
        assert_eq!(made.load(Ordering::SeqCst), n);
        let peak = peak.load(Ordering::SeqCst);
        assert!(
            peak <= PEAK_HOST_PASSES,
            "{peak} buffers alive at once (limit {PEAK_HOST_PASSES})"
        );
        assert_eq!(live.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn an_aborted_stream_stops_the_producer() {
        let geometry: Vec<Pass> = (0..200).map(|k| pass(k, 2_000)).collect();
        let made = AtomicUsize::new(0);
        let producer = geometry.iter().map(|p| {
            made.fetch_add(1, Ordering::SeqCst);
            (*p, vec![0u8; p.columns() as usize * 720])
        });
        // The job takes 6 passes and fails: prefetch returns, no hang.
        prefetch(producer, PREFETCH_DEPTH, |next| {
            let mut src = PassSource::new(&geometry, next);
            for _ in 0..6 {
                src.take().unwrap();
            }
        });
        assert!(made.load(Ordering::SeqCst) <= 6 + PREFETCH_DEPTH + 1);
    }

    #[test]
    fn the_run_up_decides_whether_a_pass_repositions() {
        use opendtf_protocol::motion::{Direction, print_limits};
        use opendtf_protocol::pass::{DEFAULT_ORIGIN, PrintSpeed};
        let lim = print_limits(13_000);
        let pass = |direction, x0, x1| Pass {
            x0,
            x1,
            direction,
            origin: DEFAULT_ORIGIN,
            speed: PrintSpeed::High,
            home_adjust: 0,
            model: opendtf_protocol::model::PrinterModel::Pro,
        };
        // Away: fire start 2 976 + 500; the pre-roll is 850 before it.
        let away = pass(Direction::Away, 500, 2_000);
        assert!(
            runup_ok(away.pre_roll(), &away, 850, &lim),
            "exactly the overrun"
        );
        assert!(
            runup_ok(away.pre_roll() - 400, &away, 850, &lim),
            "more run-up"
        );
        assert!(
            !runup_ok(away.pre_roll() + 1, &away, 850, &lim),
            "too little"
        );
        // Toward: the run-up is from further out.
        let toward = pass(Direction::Toward, 0, 3_000);
        assert!(runup_ok(toward.pre_roll() + 600, &toward, 850, &lim));
        assert!(!runup_ok(toward.pre_roll() - 10, &toward, 850, &lim));
        // A run-out past the limit always repositions (refused later too).
        let wide = pass(Direction::Away, 0, 9_400);
        assert!(wide.run_out() > lim.max_target);
        assert!(!runup_ok(wide.pre_roll() - 100, &wide, 850, &lim));
    }

    #[test]
    fn validation_refuses_a_late_pass_beyond_the_limit_before_anything_moves() {
        let limits = print_limits(13_000);
        let mut geometry: Vec<Pass> = (0..200).map(|k| pass(k, 2_000)).collect();
        let feeds = vec![202u32; 200];
        assert!(validate_job(&geometry, &feeds, &limits).is_ok());
        // Pass 181 (toward home) reaches further: toward pre-roll = x1 + 2976 + 574 + 850.
        geometry[181] = pass(181, 9_000);
        assert!(geometry[181].pre_roll() > 13_000);
        let e = validate_job(&geometry, &feeds, &limits)
            .unwrap_err()
            .to_string();
        assert!(e.contains("pass 181") && e.contains("13000"), "{e}");
        // The same job is fine on a printer calibrated to 13 786.
        assert!(validate_job(&geometry, &feeds, &print_limits(13_786)).is_ok());
        // ... and never beyond the ceiling, whatever the profile says.
        geometry[181] = pass(181, 9_600);
        assert!(geometry[181].pre_roll() > 13_900);
        assert!(validate_job(&geometry, &feeds, &print_limits(99_999)).is_err());
        // One feed per pass; bad feeds are refused too.
        assert!(validate_job(&geometry[..10], &feeds, &limits).is_err());
        assert!(validate_job(&[], &[], &limits).is_err());
    }

    #[test]
    fn the_source_must_match_the_validated_geometry() {
        let geometry: Vec<Pass> = (0..3).map(|k| pass(k, 2_000)).collect();
        // Wrong geometry on pass 1.
        let mut items = vec![
            (geometry[0], vec![0u8; geometry[0].columns() as usize * 720]),
            (
                pass(1, 2_016),
                vec![0u8; pass(1, 2_016).columns() as usize * 720],
            ),
        ]
        .into_iter();
        let mut next = || items.next();
        let mut src = PassSource::new(&geometry, &mut next);
        assert!(src.take().is_ok());
        assert!(src.take().unwrap_err().to_string().contains("pass 1"));
        // Wrong buffer size.
        let mut items = vec![(geometry[0], vec![0u8; 10])].into_iter();
        let mut next = || items.next();
        let mut src = PassSource::new(&geometry, &mut next);
        assert!(src.take().unwrap_err().to_string().contains("bytes"));
        // Ends early.
        let mut next = || None;
        let mut src = PassSource::new(&geometry, &mut next);
        assert!(
            src.take()
                .unwrap_err()
                .to_string()
                .contains("ended after 0 of 3")
        );
    }
}
