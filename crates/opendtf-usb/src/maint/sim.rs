//! A simulated M1630 Pro board for the maintenance operations: tray,
//! carriage, pump and status registers modelled from CAPTURE006/MAINT_SPEC,
//! on a virtual clock. Used by the tests and by the CLI dry run. It never
//! touches USB.
//!
//! Every write is recorded with its time, and every rule the operations must
//! keep is checked **in the simulator**, independently of the code under
//! test, and recorded in [`Sim::violations`].

use std::collections::HashMap;

use opendtf_protocol::motion::X_STEPS_PER_COUNT;

use super::{MaintIo, TRAY_MAX, is_flash};
use crate::printer::PrinterError;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Axis {
    Tray,
    X,
}

#[derive(Debug, Clone, Copy)]
struct Motion {
    axis: Axis,
    from: f64,
    to: f64,
    start: u64,
    end: u64,
    /// 0x400F when it ends.
    code: u8,
    /// Where the move started (an X stop keeps it, for `0x4058`).
    origin: f64,
    /// An X stop request (`400B` bit 2 without go) is decelerating it:
    /// `0x400F` reads 0x16 until it ends (CAPTURE014 §2.1).
    stopping: bool,
}

/// A running film feed, for the stop (`40A4` 04 → 00, CAPTURE014 §2.2) and
/// the film position counter `0x4A04`.
#[derive(Debug, Clone, Copy)]
struct Feed {
    start: u64,
    steps: u32,
    /// Steps per ms.
    rate: f64,
    reverse: bool,
    /// Steps it will make in all (less than `steps` once stopped).
    total: f64,
    stopping: bool,
}

/// A pass armed on the simulated head board.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Armed {
    pub fire_start: i32,
    pub columns: u32,
    pub away: bool,
}

/// One recorded write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rec {
    pub t: u64,
    pub addr: u16,
    pub val: u8,
}

#[derive(Debug, Clone)]
pub struct Sim {
    /// Virtual clock, ms.
    pub t: u64,
    /// The printer model simulated: which `0x401E` bit runs its pump and
    /// which print moves it accepts. A pump bit of another model is a
    /// violation.
    pub model: opendtf_protocol::model::PrinterModel,
    regs: HashMap<u16, u8>,
    /// Tray height above its sensor (steps).
    pub tray: f64,
    /// Carriage (counts).
    pub x: f64,
    motion: Option<Motion>,
    r400f: u8,
    pump_since: Option<u64>,
    /// Every write, in order.
    pub writes: Vec<Rec>,
    /// High-level events (pump on/off, tray/X triggers, DE, idle motor, panel).
    pub events: Vec<String>,
    /// Rule breaks seen by the simulator.
    pub violations: Vec<String>,
    /// Completed pump runs (ms).
    pub pump_runs: Vec<u64>,
    /// Highest tray position reached.
    pub max_tray: f64,
    /// Carriage range reached.
    pub x_min: f64,
    pub x_max: f64,
    /// Panel line 0/1 writes.
    pub panel: Vec<String>,
    /// Make the `n`th I/O op (read, write or position; 0-based) fail once.
    pub fail_op: Option<usize>,
    ops: usize,
    /// Make every I/O op fail from this op on (USB gone).
    pub dead_from: Option<usize>,
    /// The tray motor does nothing (stuck).
    pub tray_stuck: bool,
    /// The tray's bottom sensor always reads "at the bottom" (ink or debris
    /// on it): 0x4A0C bit 1 never sets, and a down-to-sensor stops at once.
    pub sensor_home: bool,
    /// The white-ink timing the driver was given ([`MaintIo::loop_on_writes`]).
    pub white_ink: super::WhiteTiming,
    /// Fail the transfer carrying the `n`th (0-based) write of `(addr, val)`
    /// once, without applying it.
    pub fail_write: Option<(u16, u8, usize)>,
    /// Where a home-ward seek-profile move ends relative to its target
    /// (the vendor saw −11 … −7).
    pub home_overshoot: f64,
    /// A move on this divider longer than `.1` steps stops short by `.2`
    /// of its length (Ben's original M1630 on a long pre-roll move, r6b).
    pub short_long_moves: Option<(u32, f64, f64)>,
    /// A second (divider, steps, short) rule like `short_long_moves`.
    pub short_long_moves_2: Option<(u32, f64, f64)>,
    /// A move on this divider shorter than `.1` steps doesn't run at all
    /// (Ben's original M1630: a 280-count pre-roll move, r7).
    pub dead_short_moves: Option<(u32, f64)>,
    // ── print path (used through `crate::sim_wire::SimWire`) ──────────
    /// Print jobs allowed: fire enables may be written and `410B=DE` is
    /// accepted at the job-start tray height (1900).
    pub print_mode: bool,
    /// Every carriage target must stay inside this (counts).
    pub x_range: (f64, f64),
    /// Latched carriage position (`4108=08`).
    latched: i32,
    /// `0x4040` words received since the job reset (24-bit on the board).
    words_rx: u64,
    /// Words consumed by completed passes since the job reset.
    words_used: u64,
    /// `4008=51` holds the data input in reset until `4008=11`.
    data_reset: bool,
    /// The pass armed now, if any.
    pub armed: Option<Armed>,
    r410e: u8,
    fired: u32,
    /// Every pass the head fired completely, in order.
    pub passes_done: Vec<Armed>,
    /// Feed motor busy until this time.
    feed_until: Option<u64>,
    /// The feed running now (or the last one).
    feed: Option<Feed>,
    /// Film position counter (`0x4A04`, steps: forward +, reverse −), at the
    /// start of `feed`.
    film_base: i64,
    /// X stop requests received (`400B` bit 2 without go while X moves).
    pub x_stops: u32,
    /// Film stop requests received (`40A4` = 04 while feeding).
    pub feed_stops: u32,
    /// A stop request is ignored (a lost write): the move runs to its end.
    pub ignore_stops: bool,
    /// The next this many film stop requests are lost (then they work).
    pub drop_feed_stops: u32,
    /// The real board's feed status and its re-arm (2026-12-31, M1630
    /// Pro): 0x40A0 reads 0x06 while a stop decelerates and 0x07 after it;
    /// a stop request while it is already stopping re-arms the program,
    /// which runs on (its remaining steps) once idle.
    pub board_feed: bool,
    /// The board starts stopping the feed by itself at this time (ms).
    pub self_stop_at: Option<u64>,
    /// A re-armed program: its steps, started once the stop ends.
    rearm: Option<u32>,
    /// Programs that ran on after a re-arm.
    pub rearms: u32,
    /// The next this many feed go strobes don't start (seen right after a
    /// hold program's natural end on the real board).
    pub ignore_goes: u32,
    /// The last feed ended by a stop (0x07), not its own end (0x09).
    stopped: bool,
    /// Every film feed started (motor steps).
    pub feeds: Vec<u32>,
    /// Raster bytes received on EP 0x01.
    pub raster_bytes: u64,
    // ── film direction and cutter (CAPTURE009 §3) ────────────────────
    /// Every reverse feed started (`40A1` = 0x18), motor steps.
    pub reverse_feeds: Vec<u32>,
    /// Net film movement (forward − reverse steps).
    pub film_steps: i64,
    /// Cutter (`401E` bit 4) on since this time.
    cutter_since: Option<u64>,
    /// Completed cutter runs (ms).
    pub cutter_runs: Vec<u64>,
    /// The cutter may travel up to this many counts (the cut's hard limit).
    pub cut_limit: f64,
    /// Reverse feed steps since the last forward feed (≤ 60 mm in a row).
    reverse_run: u32,
    // ── front panel (CAPTURE010) ─────────────────────────────────────
    /// `0x400D`: 0x60, or the latched key code until the host acknowledges
    /// it (`0x4008` bit 2).
    key_latch: u8,
    /// A key held down: reported again after every acknowledge.
    key_held: Option<u8>,
    /// The cut switch is held: `0x4A0D` bit 5 and `0x40B3` bit 4 follow
    /// the level (live test 2026-12-19).
    cut_level: bool,
    /// Key acknowledges received.
    pub key_acks: u32,
    /// The held key is released at this time (ms), for tests of a hold that
    /// the worker stops on the first released read.
    pub key_release_at: Option<u64>,
    /// A fresh key press (tap) that happens at this time (ms).
    pub press_at: Option<(u64, u8)>,
}

impl Default for Sim {
    fn default() -> Self {
        Self::capped()
    }
}

impl Sim {
    /// Started up, head capped, carriage at count 2 (capture 006).
    pub fn capped() -> Self {
        let regs = HashMap::from([
            (0x400B, 0xC0),
            (0x40C0, 0x3A),
            (0x40B3, 0x03),
            (0x410B, 0x1E),
            (0x4A0F, 0x20),
            (0x401E, 0x00),
            (0x401F, 0x00),
            (0x4A0E, 0x00),
            (0x40A1, 0x1A),
        ]);
        Self {
            t: 0,
            model: opendtf_protocol::model::PrinterModel::Pro,
            regs,
            tray: TRAY_MAX as f64,
            x: 2.0,
            motion: None,
            r400f: 0x19,
            pump_since: None,
            writes: Vec::new(),
            events: Vec::new(),
            violations: Vec::new(),
            pump_runs: Vec::new(),
            max_tray: TRAY_MAX as f64,
            x_min: 2.0,
            x_max: 2.0,
            panel: Vec::new(),
            fail_op: None,
            ops: 0,
            dead_from: None,
            tray_stuck: false,
            sensor_home: false,
            white_ink: super::WhiteTiming::default(),
            fail_write: None,
            home_overshoot: -9.0,
            short_long_moves: None,
            short_long_moves_2: None,
            dead_short_moves: None,
            print_mode: false,
            x_range: (-50.0, 3_500.0),
            latched: 2,
            words_rx: 0,
            words_used: 0,
            data_reset: false,
            armed: None,
            r410e: 0x05,
            fired: 0,
            passes_done: Vec::new(),
            feed_until: None,
            feed: None,
            film_base: 3_616,
            x_stops: 0,
            feed_stops: 0,
            ignore_stops: false,
            drop_feed_stops: 0,
            board_feed: false,
            self_stop_at: None,
            rearm: None,
            rearms: 0,
            ignore_goes: 0,
            stopped: false,
            feeds: Vec::new(),
            raster_bytes: 0,
            reverse_feeds: Vec::new(),
            film_steps: 0,
            cutter_since: None,
            cutter_runs: Vec::new(),
            cut_limit: 12_000.0,
            reverse_run: 0,
            key_latch: 0x60,
            key_held: None,
            cut_level: false,
            key_acks: 0,
            key_release_at: None,
            press_at: None,
        }
    }

    /// A key press (and release) the host has not acknowledged yet.
    pub fn press_key(&mut self, code: u8) {
        self.key_latch = code;
        self.key_held = None;
    }

    /// A key held down until [`Sim::release_key`].
    pub fn hold_key(&mut self, code: u8) {
        self.key_latch = code;
        self.key_held = Some(code);
    }

    /// The held key is released (a latched, unacknowledged code stays).
    pub fn release_key(&mut self) {
        self.key_held = None;
    }

    /// The Film Cutting Switch pressed (`true`) or released.
    pub fn cut_switch(&mut self, down: bool) {
        self.cut_level = down;
    }

    /// Started up and capped, ready for print jobs, jogs and feeds; the
    /// carriage may go up to `max_travel` counts.
    pub fn printing(max_travel: i32) -> Self {
        Self {
            print_mode: true,
            x_range: (-50.0, max_travel as f64),
            ..Self::capped()
        }
    }

    /// Head drive or fire enabled (`0x40E0` / `0x400A`).
    pub fn head_enabled(&self) -> bool {
        self.reg(0x40E0) & 0x30 != 0 || self.reg(0x400A) == 0x72
    }

    pub fn feeding(&self) -> bool {
        self.feed_until.is_some_and(|t| self.t < t)
    }

    /// Safe at rest: pump off, nothing armed, head drive and fire off, no
    /// motor moving, carriage home, head capped. `Err` says what is wrong.
    pub fn safe_at_rest(&self) -> Result<(), String> {
        let mut bad = Vec::new();
        if self.pump_on() {
            bad.push("pump on".to_string());
        }
        if let Some(a) = self.armed {
            bad.push(format!("pass armed: {a:?}"));
        }
        if self.head_enabled() {
            bad.push(format!(
                "head enabled (40E0={:#04x} 400A={:#04x})",
                self.reg(0x40E0),
                self.reg(0x400A)
            ));
        }
        if self.feeding() {
            bad.push("feed motor running".into());
        }
        if self.cutter_on() {
            bad.push("cutter on".into());
        }
        if !self.capped_now() {
            bad.push(format!(
                "not capped (carriage {}, tray {}, moving {})",
                self.x,
                self.tray,
                self.moving()
            ));
        }
        if !self.violations.is_empty() {
            bad.push(format!("violations: {:?}", self.violations));
        }
        if bad.is_empty() {
            Ok(())
        } else {
            Err(bad.join("; "))
        }
    }

    // ── print path ───────────────────────────────────────────────────

    /// Fire progress of the armed pass at the current carriage position.
    fn update_fire(&mut self) {
        let Some(a) = self.armed else { return };
        let moving_x = self.motion.is_some_and(|m| m.axis == Axis::X);
        let p = self.at(Axis::X).round() as i32;
        let progress = if a.away {
            p - a.fire_start
        } else {
            a.fire_start - p
        };
        if progress >= a.columns as i32 && self.reg(0x40E0) != 0x30 {
            // Head drive off (an abort): the window is crossed unfired.
            self.r410e = 0x05;
            self.armed = None;
            self.events
                .push(format!("pass {} crossed with the head off", a.fire_start));
        } else if progress >= a.columns as i32 {
            self.r410e = 0x05;
            self.fired = a.columns - 1;
            self.armed = None;
            self.words_used += a.columns as u64 * 360;
            if self.words_used > self.words_rx {
                self.violate(format!(
                    "pass at {} fired with no data on the board ({} words used, {} received)",
                    a.fire_start, self.words_used, self.words_rx
                ));
            }
            self.passes_done.push(a);
            self.events.push(format!("pass done {}", a.fire_start));
        } else if progress >= 0 {
            self.r410e = 0x00;
            self.fired = progress as u32;
        } else if moving_x && self.r410e == 0x06 {
            self.r410e = 0x04;
        }
    }

    pub(crate) fn print_read(&mut self, addr: u16) -> Option<u8> {
        self.update_fire();
        let b = |v: u32, base: u16| v.to_le_bytes()[(addr - base) as usize];
        Some(match addr {
            0x4040..=0x4043 => b((self.words_rx & 0x00FF_FFFF) as u32, 0x4040),
            0x4138..=0x413B => b(self.fired, 0x4138),
            0x417C..=0x417F => b(self.latched as u32, 0x417C),
            0x410E => self.r410e,
            0x40A0 => match (self.feeding(), self.board_feed) {
                (true, true) if self.feed.is_some_and(|f| f.stopping) => 0x06,
                (true, _) => 0x00,
                (false, true) if self.stopped => 0x07,
                (false, _) => 0x09,
            },
            _ => return None,
        })
    }

    /// Raster data on EP 0x01.
    pub(crate) fn raster(&mut self, bytes: usize) {
        if self.data_reset {
            self.violate("raster data sent while the data input is in reset".into());
            return;
        }
        if !bytes.is_multiple_of(2) {
            self.violate(format!("raster transfer of {bytes} bytes (odd)"));
        }
        self.raster_bytes += bytes as u64;
        self.words_rx += bytes as u64 / 2;
        // ≈ 40 MB/s.
        self.advance(bytes as u64 / 40_000);
    }

    fn arm(&mut self, v: u8) {
        let fire_start = self.le32(0x4130) as i32;
        let columns = self.le32(0x4134);
        let away = v & 0x10 != 0;
        if !self.print_mode {
            self.violate("pass armed outside a print job".into());
        }
        if self.armed.is_some() {
            self.violate("arm while a pass is armed".into());
        }
        if self.motion.is_some() {
            self.violate("arm while a motor moves".into());
        }
        if self.reg(0x40E0) != 0x30 || self.reg(0x400A) != 0x72 {
            self.violate(format!(
                "arm with the head off (40E0={:#04x} 400A={:#04x})",
                self.reg(0x40E0),
                self.reg(0x400A)
            ));
        }
        if self.tray > 0.5 {
            self.violate(format!("arm with the tray at {}", self.tray));
        }
        let p = self.at(Axis::X).round() as i32;
        let before = if away { p < fire_start } else { p > fire_start };
        if !before || columns < 2 {
            self.violate(format!(
                "arm with the carriage at {p}, not before the window at {fire_start} ({columns} columns)"
            ));
        }
        self.armed = Some(Armed {
            fire_start,
            columns,
            away,
        });
        self.r410e = 0x06;
        self.fired = 0;
        self.events.push(format!("arm {fire_start} {columns}"));
    }

    fn feed_go(&mut self) {
        if self.feeding() {
            self.violate("feed started while the feed motor runs".into());
        }
        let steps = self.le32(0x4084);
        let dir = self.reg(0x40A1);
        let long = steps > 3_000 || dir != 0x1A;
        if self.cutter_on() {
            self.violate(format!("feed of {steps} steps with the cutter on"));
        }
        if long {
            // Media feeds (the cut's +100 / −60 mm, a held film arrow):
            // carriage still, nothing armed; a reverse feed only with the
            // carriage parked (a forward hold may run with it away, like a
            // print feed).
            if (dir != 0x1A && self.x.abs() > 15.0)
                || self.motion.is_some_and(|m| m.axis == Axis::X)
            {
                self.violate(format!(
                    "media feed of {steps} steps (40A1={dir:#04x}) with the carriage at {}",
                    self.x
                ));
            }
            if self.armed.is_some() {
                self.violate("media feed with a pass armed".into());
            }
        }
        match dir {
            0x1A => {
                if steps == 0 || steps > opendtf_protocol::motion::HOLD_MAX_STEPS {
                    self.violate(format!("feed of {steps} steps"));
                }
                self.feeds.push(steps);
                self.film_steps += steps as i64;
                self.reverse_run = 0;
                self.events.push(format!("feed {steps}"));
            }
            0x18 => {
                // One reverse feed is at most 1 000 mm (a held film-back
                // arrow; the cut's own pull-back is 60 mm and its tests
                // check it pulls back at most what it fed). No cumulative
                // limit: the film may go back as freely as forward.
                if steps == 0 || steps > opendtf_protocol::motion::HOLD_MAX_STEPS {
                    self.violate(format!("reverse feed of {steps} steps (> 1 000 mm)"));
                }
                self.reverse_run += steps;
                self.reverse_feeds.push(steps);
                self.film_steps -= steps as i64;
                self.events.push(format!("feed reverse {steps}"));
            }
            v => self.violate(format!("feed with 40A1={v:#04x}")),
        }
        // ≈ 4 000 steps/s for the print feeds, ≈ 7 500 for long feeds (the
        // vendor's 100 mm took 3.8 s).
        let per = if steps > 3_000 { 0.133 } else { 0.25 };
        self.film_base = self.film_pos();
        let dur = 40 + (steps as f64 * per) as u64;
        self.feed_until = Some(self.t + dur);
        self.stopped = false;
        self.feed = Some(Feed {
            start: self.t,
            steps,
            rate: steps as f64 / dur as f64,
            reverse: dir == 0x18,
            total: steps as f64,
            stopping: false,
        });
    }

    /// Film position counter now (`0x4A04`).
    fn film_pos(&self) -> i64 {
        match self.feed {
            Some(f) => {
                let made = (((self.t - f.start) as f64) * f.rate).min(f.total);
                self.film_base + if f.reverse { -made } else { made }.round() as i64
            }
            None => self.film_base,
        }
    }

    /// `40A4` = 04 while feeding: decelerate over ≈ 0.22 s (≈ 900 steps at
    /// the long-feed speed), then idle (CAPTURE014 §2.2).
    fn feed_stop(&mut self) {
        let Some(f) = self.feed else { return };
        if self.board_feed && self.feeding() && f.stopping {
            // A stop request while already stopping: re-armed.
            self.rearm = Some((f.steps as f64 - f.total).max(0.0) as u32 + 1);
            self.events.push("feed re-armed".into());
            return;
        }
        if !self.feeding() || f.stopping {
            return;
        }
        self.feed_stops += 1;
        self.events.push("feed stop".into());
        if self.ignore_stops {
            return;
        }
        if self.drop_feed_stops > 0 {
            self.drop_feed_stops -= 1;
            return;
        }
        self.begin_feed_stop();
    }

    /// Decelerate the running feed to a stop (a stop request, or the board
    /// on its own).
    fn begin_feed_stop(&mut self) {
        let Some(mut f) = self.feed else { return };
        self.stopped = true;
        let made = ((self.t - f.start) as f64) * f.rate;
        let decel_ms = 220.0;
        f.total = (made + f.rate * decel_ms / 2.0).min(f.steps as f64);
        f.stopping = true;
        // The rate model is linear: end the feed when `total` is reached.
        let end = f.start + (f.total / f.rate).ceil() as u64;
        self.feed_until = Some(end.max(self.t + decel_ms as u64));
        // Account the steps actually made in the counters.
        let short = f.steps as i64 - f.total.round() as i64;
        if f.reverse {
            self.film_steps += short;
            self.reverse_run = self.reverse_run.saturating_sub(short as u32);
        } else {
            self.film_steps -= short;
        }
        self.feed = Some(f);
    }

    /// `400B` bit 2 without go while the carriage moves: decelerate over
    /// ≈ 0.14 s (≈ 800 counts at the vendor's 248 mm/s), end with 0x17.
    fn x_stop(&mut self) {
        let Some(m) = self.motion else { return };
        if m.axis != Axis::X || m.stopping {
            return;
        }
        self.x_stops += 1;
        self.events.push("x stop".into());
        if self.ignore_stops {
            return;
        }
        let now = self.at(Axis::X);
        let speed = (m.to - m.from).abs() / (m.end - m.start).max(1) as f64; // counts/ms
        let decel_ms = 141.0;
        let left = (m.to - now).abs();
        let d = (speed * decel_ms / 2.0).min(left);
        let to = if m.to > m.from { now + d } else { now - d };
        self.motion = Some(Motion {
            axis: Axis::X,
            from: now,
            to,
            start: self.t,
            end: self.t + decel_ms as u64,
            code: 0x17,
            origin: m.origin,
            stopping: true,
        });
    }

    /// The cutter (`401E` bit 4) is on.
    pub fn cutter_on(&self) -> bool {
        self.reg(0x401E) & 0x10 != 0
    }

    pub fn reg(&self, a: u16) -> u8 {
        self.regs.get(&a).copied().unwrap_or(0)
    }

    /// Set a plain register (e.g. `0x400D`).
    pub fn set(&mut self, a: u16, v: u8) {
        if a == 0x400D {
            self.key_latch = v;
            self.key_held = None;
        }
        self.regs.insert(a, v);
    }

    /// Set the resting `0x400F` (e.g. 0x37 for the safety stop).
    pub fn set_status(&mut self, v: u8) {
        self.r400f = v;
    }

    pub fn moving(&self) -> bool {
        self.motion.is_some()
    }

    pub fn pump_on(&self) -> bool {
        self.reg(0x401E) & self.model.pump_bit() != 0
    }

    pub fn pump_total(&self) -> u64 {
        self.pump_runs.iter().sum()
    }

    /// Head capped: tray at 3350 (±1), carriage at home, nothing moving.
    pub fn capped_now(&self) -> bool {
        self.motion.is_none() && (self.tray - TRAY_MAX as f64).abs() <= 1.0 && self.x.abs() <= 15.0
    }

    pub fn ops(&self) -> usize {
        self.ops
    }

    pub(crate) fn violate(&mut self, s: String) {
        self.violations.push(format!("t={} ms: {s}", self.t));
    }

    fn le32(&self, base: u16) -> u32 {
        u32::from_le_bytes([
            self.reg(base),
            self.reg(base + 1),
            self.reg(base + 2),
            self.reg(base + 3),
        ])
    }

    fn settle(&mut self) {
        if let Some(m) = self.motion
            && self.t >= m.end
        {
            match m.axis {
                Axis::Tray => self.tray = m.to,
                Axis::X => {
                    self.x = m.to;
                    // Steps the move made (`0x4058..5B`, CAPTURE014 §2.1).
                    let steps = ((m.to - m.origin).abs() * X_STEPS_PER_COUNT).round() as u32;
                    for (i, b) in steps.to_le_bytes().iter().enumerate() {
                        self.regs.insert(0x4058 + i as u16, *b);
                    }
                }
            }
            self.r400f = m.code;
            self.motion = None;
        }
        self.max_tray = self.max_tray.max(self.tray);
        self.x_min = self.x_min.min(self.x);
        self.x_max = self.x_max.max(self.x);
    }

    pub(crate) fn advance(&mut self, ms: u64) {
        // Step through so a motion ending mid-wait is settled in order (and a
        // pass crossing its window is seen while the carriage moves).
        let mut left = ms;
        while left > 0 {
            let d = left.min(20);
            self.t += d;
            left -= d;
            self.update_fire();
            self.settle();
            self.board_feed_tick();
        }
        if ms == 0 {
            self.settle();
        }
    }

    fn board_feed_tick(&mut self) {
        if !self.board_feed {
            return;
        }
        if let Some(t) = self.self_stop_at
            && self.t >= t
            && self.feeding()
            && self.feed.is_some_and(|f| !f.stopping)
        {
            self.self_stop_at = None;
            self.events.push("board stops the feed".into());
            self.begin_feed_stop();
        }
        if !self.feeding()
            && let Some(steps) = self.rearm.take()
        {
            // The re-armed program runs on: the film moves again.
            self.rearms += 1;
            let reverse = self.feed.is_some_and(|f| f.reverse);
            self.film_base = self.film_pos();
            let dur = 40 + (f64::from(steps) * 0.133) as u64;
            self.feed_until = Some(self.t + dur);
            self.stopped = false;
            self.feed = Some(Feed {
                start: self.t,
                steps,
                rate: f64::from(steps) / dur as f64,
                reverse,
                total: f64::from(steps),
                stopping: false,
            });
            if reverse {
                self.film_steps -= i64::from(steps);
            } else {
                self.film_steps += i64::from(steps);
            }
        }
    }

    fn at(&self, axis: Axis) -> f64 {
        match self.motion {
            Some(m) if m.axis == axis => {
                let f = (self.t - m.start) as f64 / (m.end - m.start).max(1) as f64;
                m.from + (m.to - m.from) * f.min(1.0)
            }
            _ => match axis {
                Axis::Tray => self.tray,
                Axis::X => self.x,
            },
        }
    }

    pub(crate) fn op(&mut self) -> Result<(), PrinterError> {
        let n = self.ops;
        self.ops += 1;
        self.advance(1);
        if self.dead_from.is_some_and(|d| n >= d) {
            return Err(PrinterError::Tray(
                "simulated USB failure (device gone)".into(),
            ));
        }
        if self.fail_op == Some(n) {
            self.events.push(format!("FAULT at op {n}"));
            return Err(PrinterError::Tray(format!("simulated USB error at op {n}")));
        }
        Ok(())
    }

    fn trigger(&mut self, v: u8) {
        if self.motion.is_some() {
            self.violate(format!("motor trigger {v:#04x} while a motor moves"));
            return;
        }
        if self.pump_on() {
            self.violate(format!("motor trigger {v:#04x} with the pump on"));
        }
        if self.cutter_on() && (v & 0x80 != 0 || v & 0x02 == 0) {
            self.violate(format!(
                "motor trigger {v:#04x} with the cutter on (only the away traverse may cut)"
            ));
        }
        let len = self.le32(0x4054) as f64;
        let tab = self.reg(0x4050) as u16 | (self.reg(0x4051) as u16) << 8;
        let fast_tab = tab == 400;
        if v & 0x80 != 0 {
            // Tray.
            let up = self.reg(0x40C0) == 0x3A;
            let (to, code) = if up {
                // From the sensor, or (a printer that caps straight from the
                // head block) from 2000 by 1350 to the cap.
                let to_cap = self.model.maintenance().cap_from_clean
                    && (self.tray - 2000.0).abs() < 0.5
                    && (len - 1350.0).abs() < 0.5;
                if self.tray.abs() > 1.0 && !to_cap {
                    self.violate(format!("tray up from {} (not the sensor)", self.tray));
                }
                let wipe = (len - 1550.0).abs() < 0.5 && (1540.0..=1590.0).contains(&self.x);
                if !wipe && self.x.abs() > 15.0 {
                    self.violate(format!("tray up {len} with the carriage at {}", self.x));
                }
                if self.tray + len > TRAY_MAX as f64 {
                    self.violate(format!("tray up to {} (> {TRAY_MAX})", self.tray + len));
                }
                (self.tray + len, 0x19)
            } else if self.tray - len <= 0.0 {
                (0.0, 0x13)
            } else {
                (self.tray - len, 0x19)
            };
            if up && self.print_mode && (self.armed.is_some() || self.head_enabled()) {
                self.violate(format!(
                    "tray up with the head enabled or a pass armed (40E0={:#04x})",
                    self.reg(0x40E0)
                ));
            }
            if self.armed.is_some() {
                self.violate("tray move with a pass armed".into());
            }
            let to = if self.tray_stuck || (self.sensor_home && !up) {
                self.tray
            } else {
                to
            };
            let code = if self.tray_stuck {
                0x19
            } else if self.sensor_home && !up {
                0x13
            } else {
                code
            };
            let dur = 30 + ((to - self.tray).abs() * 0.4) as u64;
            self.events
                .push(format!("tray {} {len}", if up { "up" } else { "down" }));
            self.motion = Some(Motion {
                axis: Axis::Tray,
                from: self.tray,
                to,
                start: self.t,
                end: self.t
                    + if self.sensor_home && !up {
                        40
                    } else {
                        dur.max(300)
                    },
                code,
                origin: self.tray,
                stopping: false,
            });
        } else {
            let away = v & 0x02 != 0;
            let mut d = len / X_STEPS_PER_COUNT;
            for (div, steps, short) in [self.short_long_moves, self.short_long_moves_2]
                .into_iter()
                .flatten()
            {
                if self.le32(0x405C) == div && len > steps {
                    d *= 1.0 - short;
                }
            }
            if let Some((div, steps)) = self.dead_short_moves
                && self.le32(0x405C) == div
                && len < steps
            {
                d = 0.0;
            }
            let mut to = if away { self.x + d } else { self.x - d };
            if !away && fast_tab {
                to += self.home_overshoot;
            }
            let wipe =
                (self.tray - 1550.0).abs() < 0.5 && away && (1500.0..=1620.0).contains(&self.x);
            if self.tray > 0.5 && !wipe {
                self.violate(format!(
                    "carriage move with the tray at {} (carriage {})",
                    self.tray, self.x
                ));
            }
            // The station range follows the model's wipe sweep (maintenance
            // only; a print simulator's range is its travel).
            let hi = if self.x_range.1 <= 3_500.0 {
                self.x_range
                    .1
                    .max(crate::maint::x_range(self.model).1 as f64 + 50.0)
            } else {
                self.x_range.1
            };
            if !(self.x_range.0..=hi).contains(&to) {
                self.violate(format!("carriage target {to} out of range"));
            }
            if self.cutter_on() && to > self.cut_limit {
                self.violate(format!(
                    "cutter traverse to {to}, beyond the cut limit {}",
                    self.cut_limit
                ));
            }
            let div = self.le32(0x405C);
            // A print move uses exactly one of the captured print dividers
            // (High / Medium / Low), and only while a pass is armed.
            let print_div = opendtf_protocol::pass::PrintSpeed::from_divider(div);
            let is_print = self.model.is_print_profile(tab, div);
            if let Some(a) = self.armed
                && (!is_print || a.away != away)
            {
                self.violate(format!(
                    "carriage move with a pass armed that is not its print move (divider {div}, away {away})"
                ));
            }
            if self.armed.is_none()
                && matches!(
                    print_div,
                    Some(
                        opendtf_protocol::pass::PrintSpeed::Medium
                            | opendtf_protocol::pass::PrintSpeed::Low
                    )
                )
            {
                self.violate(format!(
                    "a slow print divider ({div}) on a move that doesn't print"
                ));
            }
            let per_step = match tab {
                400 => 0.41,
                1600 | 3202 => div as f64 / 2.0e8,
                // The cutter profile (div 77 743 178): ≈ 4 400 steps/s.
                850 => div as f64 / 3.4e8,
                _ => 10.0,
            };
            self.events.push(format!(
                "x {} {len} tab {tab}{}",
                if away { "away" } else { "home" },
                if tab == 1600 || tab == 3202 {
                    format!(" div {div}")
                } else {
                    String::new()
                }
            ));
            self.motion = Some(Motion {
                axis: Axis::X,
                from: self.x,
                to,
                start: self.t,
                end: self.t + 30 + (len * per_step) as u64,
                code: 0x19,
                origin: self.x,
                stopping: false,
            });
        }
    }

    pub(crate) fn write_one(&mut self, a: u16, v: u8) {
        // 0x40A1 only inside a feed's setup, right after 40A4=04 (the
        // vendor never writes it on its own; 2026-12-31 runaway).
        if a == 0x40A1
            && self
                .writes
                .last()
                .is_none_or(|w| (w.addr, w.val) != (0x40A4, 0x04))
        {
            self.violate(format!("lone 40A1={v:#04x} write"));
        }
        self.writes.push(Rec {
            t: self.t,
            addr: a,
            val: v,
        });
        if is_flash(a) {
            self.violate(format!("flash write {a:#06x}"));
        }
        if (a == 0x400A || a == 0x40E0) && !self.print_mode {
            self.violate(format!("fire enable write {a:#06x}={v:#04x}"));
        }
        let before = self.reg(a);
        self.regs.insert(a, v);
        match a {
            0x401E => {
                use opendtf_protocol::model::PrinterModel;
                let bit = self.model.pump_bit();
                if v & PrinterModel::ANY_PUMP_BITS & !bit != 0 {
                    self.violate(format!(
                        "401E={v:#04x}: another model's pump bit on a {}",
                        self.model.label()
                    ));
                }
                if v & 0x10 != 0 && !self.model.has_cutter() {
                    self.violate(format!(
                        "401E={v:#04x}: the cutter on a {}, whose cutter isn't driven",
                        self.model.label()
                    ));
                }
                let on = v & bit != 0;
                let was = before & bit != 0;
                if on && !was {
                    if self.motion.is_some() {
                        self.violate("pump on while a motor moves".into());
                    }
                    self.pump_since = Some(self.t);
                    self.events.push("pump on".into());
                } else if !on && was {
                    let ran = self.t - self.pump_since.take().unwrap_or(self.t);
                    self.pump_runs.push(ran);
                    self.events.push(format!("pump off ({ran} ms)"));
                }
                let cut = v & 0x10 != 0;
                let cut_was = before & 0x10 != 0;
                if cut && !cut_was {
                    if on {
                        self.violate("cutter on together with the pump".into());
                    }
                    if self.armed.is_some() || self.head_enabled() {
                        self.violate("cutter on with the head enabled or a pass armed".into());
                    }
                    if self.feeding() {
                        self.violate("cutter on while the film feeds".into());
                    }
                    if self.tray > 0.5 {
                        self.violate(format!("cutter on with the tray at {}", self.tray));
                    }
                    self.cutter_since = Some(self.t);
                    self.events
                        .push(format!("cutter on at {}", self.at(Axis::X).round()));
                } else if !cut && cut_was {
                    let ran = self.t - self.cutter_since.take().unwrap_or(self.t);
                    self.cutter_runs.push(ran);
                    self.events.push(format!("cutter off ({ran} ms)"));
                }
                // Documented: this model's pump bit and the Pro's cutter (0x10).
                if v & !(0x10 | self.model.pump_bit()) != 0 {
                    self.violate(format!("401E={v:#04x}: undocumented bits"));
                }
            }
            0x400B if v & 0x01 != 0 => self.trigger(v),
            // X stop request: load (bit 2) without go while the carriage
            // moves (CAPTURE014 §2.1).
            0x400B if v & 0x84 == 0x04 && before & 0x04 == 0 => self.x_stop(),
            0x410B if v == 0x01 || v == 0x11 => self.arm(v),
            0x40A4 if v == 0x01 && self.ignore_goes > 0 => {
                self.ignore_goes -= 1;
                self.events.push("feed go not taken".into());
            }
            0x40A4 if v == 0x01 => self.feed_go(),
            0x40A4 if v == 0x04 => self.feed_stop(),
            0x4008 if v == 0x51 => {
                self.data_reset = true;
                self.words_rx = 0;
                self.words_used = 0;
            }
            0x4008 if v == 0x11 => self.data_reset = false,
            // Key acknowledge (bit 2): clears a latched key code; a key still
            // held is reported again.
            0x4008 if v & 0x04 != 0 => {
                if v != 0x15 {
                    self.violate(format!("4008={v:#04x}: only 0x15 acknowledges a key"));
                }
                self.key_acks += 1;
                if self.key_release_at.is_some_and(|t| self.t >= t) {
                    self.key_held = None;
                }
                if self.key_latch & 0xF0 == 0x70 {
                    self.key_latch = self.key_held.unwrap_or(0x60);
                }
            }
            0x4108 if v == 0x08 => self.latched = self.at(Axis::X).round() as i32,
            // Job reset: drops an armed pass (PASS_SPEC §10 q7, hypothesis).
            0x4108 if v == 0x88 => {
                if let Some(a) = self.armed.take() {
                    self.events.push(format!("arm cleared {}", a.fire_start));
                }
            }
            0x410B if v == 0xDE => {
                let h = self.model.maintenance().job_tray_height as f64;
                let job_height = self.print_mode && (self.tray - h).abs() <= 0.5;
                if !self.pump_on() || ((self.tray - 2000.0).abs() > 0.5 && !job_height) {
                    self.violate(format!(
                        "410B=DE with pump {} and tray at {}",
                        self.pump_on(),
                        self.tray
                    ));
                }
                self.events.push("head block DE".into());
            }
            0x410B if before == 0xDE => self.events.push(format!("head block left ({v:02X})")),
            0x4A0F => self.events.push(format!("idle motor {v:02X}")),
            _ => {}
        }
    }
}

impl MaintIo for Sim {
    fn loop_on_writes(&self) -> [(u16, u8); 5] {
        if self.model.white_circulation() {
            self.white_ink.loop_on()
        } else {
            opendtf_protocol::startup_m1630::WHITE_LOOP_OFF
        }
    }
    fn model(&self) -> opendtf_protocol::model::PrinterModel {
        self.model
    }
    fn rd(&mut self, addr: u16) -> Result<u8, PrinterError> {
        self.op()?;
        if let Some(v) = self.print_read(addr) {
            return Ok(v);
        }
        Ok(match addr {
            0x400F => match self.motion {
                Some(m) if m.stopping => 0x16,
                Some(_) => 0x10,
                None => self.r400f,
            },
            0x4A04..=0x4A07 => (self.film_pos() as u32).to_le_bytes()[(addr - 0x4A04) as usize],
            0x400D => {
                if let Some((t, code)) = self.press_at
                    && self.t >= t
                {
                    self.press_at = None;
                    self.key_latch = code;
                    self.key_held = None;
                }
                self.key_latch
            }
            0x4A0D => self.reg(0x4A0D) | if self.cut_level { 0x20 } else { 0 },
            0x40B3 => self.reg(0x40B3) | if self.cut_level { 0x10 } else { 0 },
            0x4A0C => {
                if self.sensor_home {
                    0x00
                } else if self.at(Axis::Tray) > 0.5
                    || self.motion.is_some_and(|m| m.axis == Axis::Tray)
                {
                    0x02
                } else {
                    0x00
                }
            }
            a => self.reg(a),
        })
    }

    fn wr(&mut self, w: &[(u16, u8)]) -> Result<(), PrinterError> {
        self.op()?;
        if let Some((fa, fv, n)) = self.fail_write
            && w.contains(&(fa, fv))
        {
            if n == 0 {
                self.fail_write = None;
                self.events.push(format!("FAULT writing {fa:04x}={fv:02x}"));
                return Err(PrinterError::Tray(format!(
                    "simulated USB error writing {fa:#06x}={fv:#04x}"
                )));
            }
            self.fail_write = Some((fa, fv, n - 1));
        }
        for &(a, v) in w {
            self.write_one(a, v);
        }
        Ok(())
    }

    fn pos(&mut self) -> Result<i32, PrinterError> {
        self.op()?;
        Ok(self.at(Axis::X).round() as i32)
    }

    fn pause(&mut self, ms: u64) {
        self.advance(ms);
    }

    /// Counts as one op (the real one writes the heartbeat over USB).
    fn hold(&mut self, ms: u64) -> Result<(), PrinterError> {
        self.op()?;
        self.advance(ms);
        Ok(())
    }

    fn now_ms(&self) -> u64 {
        self.t
    }

    fn panel(&mut self, lines: [&str; 4]) {
        let s = format!("{} | {}", lines[0].trim(), lines[1].trim());
        self.events.push(format!("panel {s}"));
        self.panel.push(s);
    }
}
