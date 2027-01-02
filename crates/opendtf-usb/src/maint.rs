//! Head cleaning, load ink and the tray test as **computed, guarded**
//! operations (tools/capture006/CAPTURE006.md §5, MAINT_SPEC.md §6,
//! PASS_SPEC.md §11–§12). Nothing here replays captured traffic.
//!
//! Every operation is written against [`MaintIo`], implemented by the real
//! [`Printer`] and by the simulator in [`sim`] (used by the tests and by the
//! CLI's dry run). The safety rules are enforced in code, at one place each:
//!
//! * **Writes** all pass [`guarded_write`]: flash (`0x40D0–0x40DF`,
//!   `0x5000–0x5FFF`) and fire enables (`0x400A`, `0x40E0`) are refused
//!   always; the pump (`0x401E/0x401F`) only from the pump primitives;
//!   `0x410B = 0xDE` only inside the phase-5 pump run.
//! * **Pump** ([`Maint::pump`]): ≤ [`PUMP_MAX_RUN_MS`] per run, ≤
//!   [`PUMP_MAX_TOTAL_MS`] per operation, only with every motor stopped
//!   (`0x400F` bit 0), switched on through a [`PumpGuard`] whose `Drop`
//!   writes `401E=00, 401F=00`, plus an explicit, read-back off. The outer
//!   functions switch it off again on every exit path, and [`Maint`]'s own
//!   `Drop` does it once more (panic unwind).
//! * **Tray**: up only from the sensor (`0x4A0C` bit 1 clear, read just
//!   before) to a whitelisted height ≤ [`TRAY_MAX`], with the carriage at home
//!   (or at the wipe start for the 1550 wiper raise); every move waits for the
//!   profile end and verifies the end state (`0x13` down, `0x19` up).
//! * **Carriage**: fixed lengths from the spec (2935 / 3470 steps), the
//!   return computed from the latched, settled position, predicted targets
//!   inside [`X_RANGE`], only with the tray at the sensor (the wipe sweep at
//!   1550 excepted), arrival checked after every move, plus the vendor's
//!   correction move after the return.
//! * **Abort** ([`Maint::abort`]): pump off first, idle motor restored, tray to
//!   the sensor, carriage home, then capped. Every step is logged.

pub mod sim;

use opendtf_protocol::motion::{Direction, Profile, X_STEPS_PER_COUNT};
use opendtf_protocol::pass::HEAD_CONSTANTS;

use crate::keys::{DRAIN_WAIT_MS, HOST_CTRL, KEY_ACK, KEY_IDLE, KEY_REG, is_key_code};
use crate::printer::{Printer, PrinterError};

// The pump runs of the clean, the power flush and the ink load come from
// the printer's profile (`profiles/*.toml`, checked against the limits
// below by `opendtf_protocol::printers`).

/// Longest single pump run (vendor max 8.079 s, CAPTURE006 §4).
pub const PUMP_MAX_RUN_MS: u64 = 8_100;
/// Most pump time per operation (vendor clean 18.46–18.53 s).
pub const PUMP_MAX_TOTAL_MS: u64 = 20_000;
/// Most pump time for the power flush only (vendor 23.69 s, CAPTURE013).
pub const POWER_FLUSH_PUMP_MAX_MS: u64 = 24_000;
/// A run that overshoots its planned time by more than this fails the
/// operation (after the pump is off). Vendor overshoot: 30–120 ms.
pub const PUMP_OVERRUN_MS: u64 = 300;
/// Highest tray position ever commanded (capped).
pub const TRAY_MAX: u32 = 3_350;
pub const TRAY_WIPE: u32 = 1_550;
pub const TRAY_CLEAN: u32 = 2_000;
/// The job-start height (tray test only).
pub const TRAY_JOB: u32 = 1_900;
pub const TRAY_CAP: u32 = 3_350;
/// Heights `tray_up` accepts.
const TRAY_HEIGHTS: [u32; 4] = [TRAY_WIPE, TRAY_JOB, TRAY_CLEAN, TRAY_CAP];
/// Bounded length for "down to the sensor" (it stops at the sensor).
const TRAY_DOWN_LEN: u32 = 3_600;
/// Carriage from home to the wipe start (fixed, 4/4 cleans): ≈ 1559 counts.
pub const WIPE_START_STEPS: u32 = 2_935;
/// The wipe sweep (fixed, 4/4 cleans): ≈ 1843 counts.
pub const WIPE_SWEEP_STEPS: u32 = 3_470;
/// Where the carriage must be after the wipe-start move (and for the 1550 raise).
pub const WIPE_START_RANGE: (i32, i32) = (1_540, 1_590);
/// Where the carriage must be after the sweep.
pub const SWEEP_END_RANGE: (i32, i32) = (3_380, 3_430);
/// "At home" (latched counts).
pub const HOME_TOL: i32 = 15;
/// The vendor corrects after the return when |count| ≥ 10.
pub const CORRECT_AT: i32 = 10;
/// Every predicted carriage target of a maintenance move stays inside this.
pub const X_RANGE: (i32, i32) = (-40, 3_450);
/// Hard ceiling of the station range for any printer: a longer wipe sweep
/// (the original M1630's ends near 3 819) may widen [`X_RANGE`] up to here.
pub const X_RANGE_MAX: i32 = 3_900;

/// Carriage counts the wipe sweep covers (steps / steps per count).
fn sweep_counts(steps: u32) -> i32 {
    (steps as f64 / X_STEPS_PER_COUNT).round() as i32
}

/// Where the sweep must end for `model` (from the wipe start's range):
/// the Pro's 3 380..=3 430.
pub fn sweep_end_range(model: opendtf_protocol::model::PrinterModel) -> (i32, i32) {
    let d = sweep_counts(model.maintenance().wipe_sweep_steps) - 3;
    (WIPE_START_RANGE.0 + d, WIPE_START_RANGE.1 + d)
}

/// The station range for `model`: [`X_RANGE`], widened to cover its wipe
/// sweep's end (never past [`X_RANGE_MAX`]).
pub fn x_range(model: opendtf_protocol::model::PrinterModel) -> (i32, i32) {
    let hi = (sweep_end_range(model).1 + 20)
        .max(X_RANGE.1)
        .min(X_RANGE_MAX);
    (X_RANGE.0, hi)
}
/// Tray test hold time.
pub const TRAY_TEST_HOLD_MS: u64 = 5_000;
/// Slow seek profile: every tray move and every maintenance X move.
pub const PROFILE_SEEK: Profile = Profile {
    table_len: 400,
    divider: 85_667_973,
};
/// Very slow park profile: the correction after the return.
pub const PROFILE_PARK: Profile = Profile {
    table_len: 50,
    divider: 1_817_292_157,
};

#[derive(Debug, thiserror::Error)]
pub enum MaintError {
    #[error(transparent)]
    Printer(#[from] PrinterError),
    #[error("check failed: {0}")]
    Check(String),
    #[error("refused: {0}")]
    Refused(String),
}

type R<T> = Result<T, MaintError>;

/// What the operations need from the printer.
pub trait MaintIo {
    fn rd(&mut self, addr: u16) -> Result<u8, PrinterError>;
    /// Write in one transfer, in order.
    fn wr(&mut self, w: &[(u16, u8)]) -> Result<(), PrinterError>;
    /// Latched carriage position (counts).
    fn pos(&mut self) -> Result<i32, PrinterError>;
    /// Plain wait (between polls).
    fn pause(&mut self, ms: u64);
    /// Long wait with the host heartbeat (`0x4008 = 0x11`, panel keep-alive).
    fn hold(&mut self, ms: u64) -> Result<(), PrinterError>;
    /// Monotonic milliseconds.
    fn now_ms(&self) -> u64;
    /// Front panel, best effort.
    fn panel(&mut self, lines: [&str; 4]);
    /// The white-ink circulation on, with the timing the user set (the
    /// writes [`Maint::idle_motor_restore`] sends). The vendor's by default.
    fn loop_on_writes(&self) -> [(u16, u8); 5] {
        opendtf_protocol::startup_m1630::WHITE_LOOP_ON
    }
    /// The printer model (its pump bit and maintenance timings).
    fn model(&self) -> opendtf_protocol::model::PrinterModel {
        opendtf_protocol::model::PrinterModel::Pro
    }
}

impl MaintIo for Printer {
    fn rd(&mut self, addr: u16) -> Result<u8, PrinterError> {
        Ok(self.read(&[addr])?[0])
    }
    fn wr(&mut self, w: &[(u16, u8)]) -> Result<(), PrinterError> {
        self.write(w)
    }
    fn pos(&mut self) -> Result<i32, PrinterError> {
        self.position()
    }
    fn pause(&mut self, ms: u64) {
        self.sleep(std::time::Duration::from_millis(ms));
    }
    fn hold(&mut self, ms: u64) -> Result<(), PrinterError> {
        self.idle(ms)
    }
    fn now_ms(&self) -> u64 {
        self.now().as_millis() as u64
    }
    fn panel(&mut self, lines: [&str; 4]) {
        let _ = self.show(lines);
    }
    fn loop_on_writes(&self) -> [(u16, u8); 5] {
        self.idle_restore()
    }
    fn model(&self) -> opendtf_protocol::model::PrinterModel {
        Printer::model(self)
    }
}

/// What a write may touch beyond the always-allowed registers.
#[derive(Clone, Copy, Default)]
pub struct Allow {
    /// `0x401E/0x401F` (pump primitives only).
    pub pump: bool,
    /// `0x410B = 0xDE` (the phase-5 pump run only).
    pub de: bool,
}

/// Is this a flash register (never written by OpenDTF)?
pub use opendtf_protocol::regs::is_flash;

/// The single choke point for every maintenance write.
pub fn guarded_write<L: MaintIo + ?Sized>(io: &mut L, w: &[(u16, u8)], allow: Allow) -> R<()> {
    for &(a, v) in w {
        if is_flash(a) {
            return Err(MaintError::Refused(format!(
                "write {a:#06x}={v:#04x}: flash is never written"
            )));
        }
        if a == 0x400A || a == 0x40E0 {
            return Err(MaintError::Refused(format!(
                "write {a:#06x}={v:#04x}: fire enables stay off during maintenance"
            )));
        }
        if (a == 0x401E || a == 0x401F) && !allow.pump {
            return Err(MaintError::Refused(format!(
                "write {a:#06x}: the pump is only switched by the pump primitives"
            )));
        }
        if a == 0x410B && v == 0xDE && !allow.de {
            return Err(MaintError::Refused(
                "0x410B=0xDE outside the phase-5 pump run".into(),
            ));
        }
    }
    io.wr(w)?;
    Ok(())
}

/// The pump-on writes for this printer's model (`0x401E` = its pump bit).
fn pump_on<L: MaintIo + ?Sized>(io: &L) -> [(u16, u8); 2] {
    [(0x401E, io.model().pump_bit()), (0x401F, 0x00)]
}
const PUMP: Allow = Allow {
    pump: true,
    de: false,
};

/// Pump off (`401E=00`, then `401F=00`) and read back `401E == 00`.
pub fn pump_off_io<L: MaintIo + ?Sized>(io: &mut L) -> R<()> {
    let a = guarded_write(io, &[(0x401E, 0x00)], PUMP);
    let b = guarded_write(io, &[(0x401F, 0x00)], PUMP);
    a?;
    b?;
    let v = io.rd(0x401E)?;
    if v & opendtf_protocol::model::PrinterModel::ANY_PUMP_BITS != 0 {
        return Err(MaintError::Check(format!(
            "pump still on after the off write (401E={v:#04x})"
        )));
    }
    Ok(())
}

/// The pump is on while this exists. Armed **before** the on write, so a
/// failed on write, an error in the timed body or a panic all end in
/// `401E=00, 401F=00`.
pub struct PumpGuard<'a, L: MaintIo + ?Sized> {
    io: &'a mut L,
    on: bool,
}

impl<'a, L: MaintIo + ?Sized> PumpGuard<'a, L> {
    fn start(io: &'a mut L) -> R<Self> {
        let g = PumpGuard { io, on: true };
        // On error, `g` drops here and switches the pump off.
        let on = pump_on(&*g.io);
        guarded_write(&mut *g.io, &on, PUMP)?;
        Ok(g)
    }
    fn io(&mut self) -> &mut L {
        self.io
    }
    /// Explicit off with read-back.
    fn stop(mut self) -> R<()> {
        self.on = false;
        pump_off_io(&mut *self.io)
    }
}

impl<L: MaintIo + ?Sized> Drop for PumpGuard<'_, L> {
    fn drop(&mut self) {
        if self.on {
            let _ = self.io.wr(&[(0x401E, 0x00)]);
            let _ = self.io.wr(&[(0x401F, 0x00)]);
        }
    }
}

/// `[37.5%] uncap, wipe, return` → 37.5 (progress lines in the log).
pub fn progress_percent(line: &str) -> Option<f32> {
    let rest = line.trim_start().strip_prefix('[')?;
    let (p, _) = rest.split_once("%]")?;
    p.trim().parse().ok()
}

fn le<const N: usize>(base: u16, v: u32) -> [(u16, u8); N] {
    let b = v.to_le_bytes();
    std::array::from_fn(|i| (base + i as u16, b[i]))
}

/// Profile + length registers (tab 2 bytes, divider 4, length 4).
fn profile_writes(p: Profile, len: u32) -> Vec<(u16, u8)> {
    let mut w: Vec<(u16, u8)> = le::<2>(0x4050, p.table_len as u32).to_vec();
    w.extend(le::<4>(0x405C, p.divider));
    w.extend(le::<4>(0x4054, len));
    w
}

fn steps_for(counts: i32) -> u32 {
    (X_STEPS_PER_COUNT * counts.unsigned_abs() as f64).floor() as u32
}

/// One maintenance operation in progress.
pub struct Maint<'a, L: MaintIo + ?Sized> {
    io: &'a mut L,
    log: &'a mut dyn FnMut(&str),
    /// Panel title ("Clean...", "Load Ink", "Move Tray").
    title: &'static str,
    /// Tray height above the sensor, as far as we know.
    h: Option<u32>,
    /// Pump time used in this operation (planned or measured, the larger).
    pump_used_ms: u64,
    /// This operation's pump budget ([`PUMP_MAX_TOTAL_MS`], or
    /// [`POWER_FLUSH_PUMP_MAX_MS`] for the power flush only).
    pump_limit_ms: u64,
    idle_stopped: bool,
    /// The pre-checks passed (an error after this runs the abort).
    started: bool,
    /// The last motion step that ended as expected (for the failure line).
    last_ok: String,
}

impl<L: MaintIo + ?Sized> Drop for Maint<'_, L> {
    /// Last resort (panic unwind included): pump off, idle motor back.
    fn drop(&mut self) {
        let _ = self.io.wr(&[(0x401E, 0x00)]);
        let _ = self.io.wr(&[(0x401F, 0x00)]);
        if self.idle_stopped {
            let on = self.io.loop_on_writes();
            let _ = self.io.wr(&on);
        }
    }
}

const IDLE_STOP: [(u16, u8); 5] = [
    (0x4A0F, 0x00),
    (0x4078, 0x00),
    (0x407B, 0x00),
    (0x4079, 0x00),
    (0x407A, 0x00),
];

impl<'a, L: MaintIo + ?Sized> Maint<'a, L> {
    pub fn new(io: &'a mut L, log: &'a mut dyn FnMut(&str)) -> Self {
        Self {
            io,
            log,
            title: "",
            h: None,
            pump_used_ms: 0,
            pump_limit_ms: PUMP_MAX_TOTAL_MS,
            idle_stopped: false,
            started: false,
            last_ok: String::new(),
        }
    }

    /// The operation's name for the step lines ("clean", "load ink", …).
    fn op(&self) -> &'static str {
        match self.title {
            "Clean..." => "clean",
            "Load Ink" => "load ink",
            "Move Tray" => "tray",
            _ => "maintenance",
        }
    }

    /// A motion step's log lines (no register access: the values it was
    /// given were read by the step anyway). `ok`: it ended as expected.
    #[allow(clippy::too_many_arguments)]
    fn motion_log(
        &mut self,
        what: &str,
        ok: bool,
        carriage: (Option<i32>, Option<i32>),
        before: (Option<u8>, Option<u8>),
        after: Option<(u8, u8)>,
        ms: u64,
    ) {
        let op = self.op();
        let end = match after {
            Some((f, _)) => match f {
                0x19 => "natural end 0x19".to_string(),
                0x13 => "sensor stop 0x13".to_string(),
                0x12 => "sensor 0x12".to_string(),
                0x17 => "stopped 0x17".to_string(),
                v => format!("400F={v:#04x}"),
            },
            None => "timeout".to_string(),
        };
        let after_s = match (after, carriage.1) {
            (Some((f, a)), c) => format!(
                "after 400F={f:#04x} 4A0C={a:#04x}{}",
                c.map_or(String::new(), |c| format!(" carriage {c}"))
            ),
            (None, _) => "after: none (timeout)".to_string(),
        };
        let hex = |v: Option<u8>| v.map_or("?".to_string(), |v| format!("{v:#04x}"));
        let line = format!(
            "{op}: {what}: carriage {}; before 400F={} 4A0C={}; {after_s}; {end}; {ms} ms",
            carriage.0.map_or("?".to_string(), |c| c.to_string()),
            hex(before.0),
            hex(before.1)
        );
        if ok {
            self.say(&line);
            self.last_ok = format!("{op}: {what}");
        } else {
            let last = if self.last_ok.is_empty() {
                "none".to_string()
            } else {
                self.last_ok.clone()
            };
            self.say(&format!("FAILED {line}; last good step: {last}"));
        }
    }

    pub fn pump_used_ms(&self) -> u64 {
        self.pump_used_ms
    }

    fn say(&mut self, s: &str) {
        (self.log)(s);
    }

    fn wr(&mut self, w: &[(u16, u8)]) -> R<()> {
        guarded_write(self.io, w, Allow::default())
    }

    /// Progress: log line `[pct%] what` and the panel ("Clean..." / "37.50%").
    fn step(&mut self, pct: f32, what: &str) {
        self.say(&format!("[{pct:.1}%] {what}"));
        let l1 = format!("    {}", self.title);
        let l2 = if self.title == "Clean..." {
            format!("    {pct:.2}%")
        } else {
            String::new()
        };
        self.io.panel([&l1, &l2, "", ""]);
    }

    fn panel_title(&mut self, t: &str) {
        let l = format!("  {t}");
        self.io.panel([&l, "", "", ""]);
    }

    // ── waits ────────────────────────────────────────────────────────

    /// Wait for `0x400F` bit 0 (no motor busy).
    fn wait_idle(&mut self, timeout_ms: u64) -> R<u8> {
        let t0 = self.io.now_ms();
        loop {
            let v = self.io.rd(0x400F)?;
            if v & 0x01 != 0 {
                return Ok(v);
            }
            if self.io.now_ms() - t0 > timeout_ms {
                return Err(MaintError::Check(format!(
                    "a motor is still busy after {timeout_ms} ms (400F={v:#04x})"
                )));
            }
            self.io.pause(10);
        }
    }

    /// After a trigger: wait for the profile to start (bit 0 clears, ≤ 300 ms)
    /// and to end (bit 0 set again). Returns the final `0x400F`.
    fn wait_motion(&mut self, timeout_ms: u64) -> R<u8> {
        let t0 = self.io.now_ms();
        let mut started = false;
        self.io.pause(20);
        loop {
            let v = self.io.rd(0x400F)?;
            let dt = self.io.now_ms() - t0;
            if v & 0x01 == 0 {
                started = true;
            } else if started || dt > 300 {
                return Ok(v);
            }
            if dt > timeout_ms {
                return Err(MaintError::Check(format!(
                    "move did not end within {timeout_ms} ms (400F={v:#04x})"
                )));
            }
            self.io.pause(10);
        }
    }

    /// Latched position once it stops changing for 200 ms (≤ 3 s).
    fn settled(&mut self) -> R<i32> {
        let t0 = self.io.now_ms();
        let mut last = self.io.pos()?;
        let mut since = self.io.now_ms();
        loop {
            self.io.pause(20);
            let p = self.io.pos()?;
            let now = self.io.now_ms();
            if p != last {
                last = p;
                since = now;
            } else if now - since >= 200 {
                return Ok(p);
            }
            if now - t0 > 3_000 {
                return Err(MaintError::Check(format!(
                    "carriage did not settle (last position {p})"
                )));
            }
        }
    }

    fn tray_off_sensor(&mut self) -> R<bool> {
        Ok(self.io.rd(0x4A0C)? & 0x02 != 0)
    }

    /// Tray to its sensor if it is off it (a "down to the sensor" issued on
    /// the sensor was never captured, so it is not sent).
    fn lower(&mut self) -> R<()> {
        if self.tray_off_sensor()? {
            self.tray_down()
        } else {
            self.h = Some(0);
            Ok(())
        }
    }

    // ── primitives ───────────────────────────────────────────────────

    /// Tray trigger, vendor order: `R 400B; W 400B=R|80; profile; W 40C0;
    /// W 400B = b|4, b|1, b`.
    fn tray_trigger(&mut self, len: u32, ctrl: u8) -> R<()> {
        // A station that failed stays still until the user tries it again.
        if let Some(why) = crate::station::refusal() {
            self.say(&format!(
                "{}: station move refused: latched fault",
                self.op()
            ));
            return Err(MaintError::Refused(why));
        }
        let r = self.io.rd(0x400B)?;
        let b = 0xC0 | (r & 0x02);
        self.wr(&[(0x400B, b)])?;
        self.wr(&profile_writes(PROFILE_SEEK, len))?;
        self.wr(&[(0x40C0, ctrl)])?;
        self.wr(&[(0x400B, b | 0x04)])?;
        self.wr(&[(0x400B, b | 0x01)])?;
        self.wr(&[(0x400B, b)])
    }

    /// Tray down to its sensor (allowed in any state). Verifies `0x400F ==
    /// 0x13`, `0x4A0C` bit 1 clear and `0x4A0E == 0`.
    pub fn tray_down(&mut self) -> R<()> {
        let st0 = self.wait_idle(3_000)?;
        let (a, e, c) = (
            self.io.rd(0x4A0C)?,
            self.io.rd(0x4A0E)?,
            self.io.rd(0x40C0)?,
        );
        self.say(&format!(
            "tray down to the sensor (4A0C={a:02X} 4A0E={e:02X} 40C0={c:02X})"
        ));
        // Where it comes down from, when known (and raised).
        let from = self.h.filter(|h| *h > 0);
        self.h = None;
        let t0 = self.io.now_ms();
        self.tray_trigger(TRAY_DOWN_LEN, 0x38)?;
        let f = match self.wait_motion(3_000) {
            Ok(f) => f,
            Err(e) => {
                let ms = self.io.now_ms() - t0;
                self.motion_log(
                    "tray down to the sensor",
                    false,
                    (None, None),
                    (Some(st0), Some(a)),
                    None,
                    ms,
                );
                if matches!(e, MaintError::Check(_)) {
                    crate::station::set_fault(format!("{}: tray move timed out: {e}", self.op()));
                }
                return Err(e);
            }
        };
        let (a1, e) = (self.io.rd(0x4A0C)?, self.io.rd(0x4A0E)?);
        let ms = self.io.now_ms() - t0;
        // From a known height, a stop far quicker than the move takes is the
        // sensor tripping before the bottom.
        let early = from.is_some_and(|h| !crate::station::down_plausible(h, ms));
        let good = f == 0x13 && a1 & 0x02 == 0 && e == 0 && !early;
        self.motion_log(
            &format!("tray down to the sensor ({TRAY_DOWN_LEN} steps)"),
            good,
            (None, None),
            (Some(st0), Some(a)),
            Some((f, a1)),
            ms,
        );
        let a = a1;
        if early {
            let what = format!(
                "tray down from {} stopped after {ms} ms (400F={f:#04x} 4A0C={a:#04x})",
                from.unwrap_or(0)
            );
            crate::station::set_fault(what.clone());
            return Err(MaintError::Check(format!(
                "{}: {what}",
                crate::station::MESSAGE
            )));
        }
        if f != 0x13 || a & 0x02 != 0 || e != 0 {
            crate::station::set_fault(format!(
                "tray down to the sensor (400F={f:#04x} 4A0C={a:#04x})"
            ));
            return Err(MaintError::Check(format!(
                "tray did not reach its sensor (400F={f:#04x} 4A0C={a:#04x} 4A0E={e:#04x})"
            )));
        }
        self.h = Some(0);
        Ok(())
    }

    /// Tray up by `h` from the sensor. Carriage at home, or `h == 1550` with
    /// the carriage at the wipe start. Verifies `0x400F == 0x19` and `0x4A0C`
    /// bit 1 set.
    pub fn tray_up(&mut self, h: u32) -> R<()> {
        if !TRAY_HEIGHTS.contains(&h) || h > TRAY_MAX {
            return Err(MaintError::Refused(format!("tray height {h} not allowed")));
        }
        let st0 = self.wait_idle(3_000)?;
        let a0 = self.io.rd(0x4A0C)?;
        if a0 & 0x02 != 0 {
            return Err(MaintError::Refused(format!(
                "tray up {h}: the tray is not on its sensor"
            )));
        }
        self.h = Some(0);
        let p = self.io.pos()?;
        let ok = if h == TRAY_WIPE {
            (WIPE_START_RANGE.0..=WIPE_START_RANGE.1).contains(&p)
        } else {
            p.abs() <= HOME_TOL
        };
        if !ok {
            return Err(MaintError::Refused(format!(
                "tray up {h}: carriage at {p}, not where it must be"
            )));
        }
        self.say(&format!("tray up {h} (carriage at {p})"));
        self.h = None;
        let t0 = self.io.now_ms();
        self.tray_trigger(h, 0x3A)?;
        let f = match self.wait_motion(2_500) {
            Ok(f) => f,
            Err(e) => {
                let ms = self.io.now_ms() - t0;
                self.motion_log(
                    &format!("tray up {h}"),
                    false,
                    (Some(p), None),
                    (Some(st0), Some(a0)),
                    None,
                    ms,
                );
                if matches!(e, MaintError::Check(_)) {
                    crate::station::set_fault(format!("{}: tray move timed out: {e}", self.op()));
                }
                return Err(e);
            }
        };
        let a = self.io.rd(0x4A0C)?;
        let ms = self.io.now_ms() - t0;
        let good = f == 0x19 && a & 0x02 != 0;
        self.motion_log(
            &format!("tray up {h} ({h} steps)"),
            good,
            (Some(p), None),
            (Some(st0), Some(a0)),
            Some((f, a)),
            ms,
        );
        if f != 0x19 || a & 0x02 == 0 {
            let what = format!("tray up {h} did not end as expected (400F={f:#04x} 4A0C={a:#04x})");
            crate::station::set_fault(what.clone());
            return Err(MaintError::Check(format!(
                "{}: {what}",
                crate::station::MESSAGE
            )));
        }
        self.h = Some(h);
        Ok(())
    }

    /// Carriage move of exactly `steps` in `dir`. Tray at its sensor, except
    /// `wipe` (the sweep, tray at 1550). Returns the settled position.
    fn x_move(
        &mut self,
        steps: u32,
        dir: Direction,
        profile: Profile,
        wipe: bool,
        timeout_ms: u64,
    ) -> R<i32> {
        let st0 = self.wait_idle(4_000)?;
        let a0 = self.io.rd(0x4A0C)?;
        let off = a0 & 0x02 != 0;
        if wipe {
            if !(off && self.h == Some(TRAY_WIPE)) {
                return Err(MaintError::Refused(format!(
                    "wipe sweep: the tray must be at {TRAY_WIPE} (is {:?})",
                    self.h
                )));
            }
        } else if off || self.h != Some(0) {
            return Err(MaintError::Refused(
                "carriage move with the tray raised".into(),
            ));
        }
        let from = self.io.pos()?;
        let d = (steps as f64 / X_STEPS_PER_COUNT).round() as i32;
        let to = match dir {
            Direction::Away => from + d,
            Direction::Toward => from - d,
        };
        let range = x_range(self.io.model());
        if !(range.0..=range.1).contains(&from) || !(range.0..=range.1).contains(&to) {
            return Err(MaintError::Refused(format!(
                "carriage {from} -> {to} is outside {range:?}"
            )));
        }
        let dbit = if dir == Direction::Away { 0x02 } else { 0x00 };
        self.say(&format!(
            "carriage {} {steps} steps: {from} -> ≈{to}{}",
            if dbit != 0 { "away" } else { "home" },
            if wipe { " (wipe, tray at 1550)" } else { "" }
        ));
        // Vendor: R 400B; W 400B=40|leftover dir; W 4AE0=00; tab, div, len;
        // 400B = 44/41/40 (home) or 46/43/42 (away). 0x40C0 untouched.
        let r = self.io.rd(0x400B)?;
        self.wr(&[(0x400B, 0x40 | (r & 0x02))])?;
        self.wr(&[(0x4AE0, 0x00)])?;
        self.wr(&profile_writes(profile, steps))?;
        self.wr(&[(0x400B, 0x44 | dbit)])?;
        self.wr(&[(0x400B, 0x41 | dbit)])?;
        let t0 = self.io.now_ms();
        self.wr(&[(0x400B, 0x40 | dbit)])?;
        let what = format!(
            "carriage {} {steps} steps{}",
            if dbit != 0 { "away" } else { "home" },
            if wipe { " (wipe)" } else { "" }
        );
        let f = match self.wait_motion(timeout_ms) {
            Ok(f) => f,
            Err(e) => {
                let ms = self.io.now_ms() - t0;
                self.motion_log(
                    &what,
                    false,
                    (Some(from), None),
                    (Some(st0), Some(a0)),
                    None,
                    ms,
                );
                return Err(e);
            }
        };
        let got = match self.settled() {
            Ok(g) => g,
            Err(e) => {
                let ms = self.io.now_ms() - t0;
                self.motion_log(
                    &what,
                    false,
                    (Some(from), None),
                    (Some(st0), Some(a0)),
                    Some((f, a0)),
                    ms,
                );
                return Err(e);
            }
        };
        self.say(&format!("carriage at {got}"));
        let ms = self.io.now_ms() - t0;
        // The tray sensor isn't read again (no extra register reads): the
        // carriage doesn't move the tray.
        self.motion_log(
            &what,
            true,
            (Some(from), Some(got)),
            (Some(st0), Some(a0)),
            Some((f, a0)),
            ms,
        );
        Ok(got)
    }

    /// Carriage back to home from anywhere in [`X_RANGE`] (tray at its
    /// sensor), then the vendor's correction when |count| ≥ 10. Requires
    /// |count| ≤ 15 at the end.
    fn return_home(&mut self) -> R<i32> {
        self.wait_idle(5_000)?;
        let mut c = self.settled()?;
        if c.abs() > HOME_TOL {
            let dir = if c > 0 {
                Direction::Toward
            } else {
                Direction::Away
            };
            // The table-400 return, at this printer's speed (the Pro's is
            // the seek profile; the original's Wellprint's slower one).
            let back = Profile {
                table_len: 400,
                divider: self.io.model().maintenance().clean_return_divider,
            };
            c = self.x_move(steps_for(c), dir, back, false, 5_000)?;
        }
        if c.abs() >= CORRECT_AT {
            let dir = if c < 0 {
                Direction::Away
            } else {
                Direction::Toward
            };
            self.say(&format!("correction from {c} (slow park profile)"));
            c = self.x_move(steps_for(c), dir, PROFILE_PARK, false, 10_000)?;
        }
        if c.abs() > HOME_TOL {
            return Err(MaintError::Check(format!(
                "carriage at {c} after the return, not at home"
            )));
        }
        Ok(c)
    }

    /// Timed pump run of `ms` (≤ 8100 ms, ≤ 20 s per operation), only with
    /// every motor stopped. `body` runs while the pump is on (it must take
    /// the planned time itself); the pump is off when this returns, on every
    /// path.
    fn pump_with(&mut self, ms: u64, what: &str, body: impl FnOnce(&mut L) -> R<()>) -> R<()> {
        if ms > PUMP_MAX_RUN_MS {
            return Err(MaintError::Refused(format!(
                "pump run of {ms} ms exceeds {PUMP_MAX_RUN_MS} ms"
            )));
        }
        if self.pump_used_ms + ms > self.pump_limit_ms {
            return Err(MaintError::Refused(format!(
                "pump total would be {} ms (limit {} ms)",
                self.pump_used_ms + ms,
                self.pump_limit_ms
            )));
        }
        // Never while a motor moves.
        self.wait_idle(5_000)?;
        let (e, f) = (self.io.rd(0x401E)?, self.io.rd(0x401F)?);
        self.say(&format!(
            "pump on for {ms} ms: {what} (401E={e:02X} 401F={f:02X})"
        ));
        self.pump_used_ms += ms;
        let t0 = self.io.now_ms();
        let run = (|| {
            let mut g = PumpGuard::start(&mut *self.io)?;
            let r = body(g.io());
            let off = g.stop();
            r.and(off)
        })();
        let ran = self.io.now_ms() - t0;
        self.pump_used_ms = self.pump_used_ms - ms + ran.max(ms);
        self.say(&format!(
            "pump off after {ran} ms (operation total {} ms)",
            self.pump_used_ms
        ));
        run?;
        if ran > ms + PUMP_OVERRUN_MS {
            return Err(MaintError::Check(format!(
                "pump ran {ran} ms, planned {ms} ms"
            )));
        }
        Ok(())
    }

    pub fn pump(&mut self, ms: u64, what: &str) -> R<()> {
        self.pump_with(ms, what, |io| Ok(io.hold(ms)?))
    }

    /// Phase 5: pump on with the tray at 2000, head MIC block (`410B=DE`),
    /// 8 s, exit pulses, pump off, second exit pulses (MAINT_SPEC §2).
    /// From the head block's height ([`TRAY_CLEAN`]) straight up to the cap
    /// (+1350 = [`TRAY_CAP`]), carriage at home.
    fn tray_raise_to_cap(&mut self) -> R<()> {
        if self.h != Some(TRAY_CLEAN) {
            return Err(MaintError::Refused(format!(
                "tray to the cap from {TRAY_CLEAN} only (is {:?})",
                self.h
            )));
        }
        let st0 = self.wait_idle(3_000)?;
        let p = self.io.pos()?;
        if p.abs() > HOME_TOL {
            return Err(MaintError::Refused(format!(
                "tray to the cap: carriage at {p}, not at home"
            )));
        }
        let by = TRAY_CAP - TRAY_CLEAN;
        self.say(&format!("tray up {by} more, to the cap (carriage at {p})"));
        self.h = None;
        let t0 = self.io.now_ms();
        self.tray_trigger(by, 0x3A)?;
        let f = match self.wait_motion(2_500) {
            Ok(f) => f,
            Err(e) => {
                let ms = self.io.now_ms() - t0;
                self.motion_log(
                    &format!("tray up {by} to the cap"),
                    false,
                    (Some(p), None),
                    (Some(st0), None),
                    None,
                    ms,
                );
                if matches!(e, MaintError::Check(_)) {
                    crate::station::set_fault(format!("{}: tray move timed out: {e}", self.op()));
                }
                return Err(e);
            }
        };
        let a = self.io.rd(0x4A0C)?;
        let ms = self.io.now_ms() - t0;
        let good = f == 0x19 && a & 0x02 != 0;
        self.motion_log(
            &format!("tray up {by} to the cap ({by} steps)"),
            good,
            (Some(p), None),
            (Some(st0), None),
            Some((f, a)),
            ms,
        );
        if f != 0x19 || a & 0x02 == 0 {
            let what =
                format!("tray to the cap did not end as expected (400F={f:#04x} 4A0C={a:#04x})");
            crate::station::set_fault(what.clone());
            return Err(MaintError::Check(format!(
                "{}: {what}",
                crate::station::MESSAGE
            )));
        }
        self.h = Some(TRAY_CAP);
        self.say("capped");
        Ok(())
    }

    /// The head block; `second_exit`: leave it twice as the Pro's driver
    /// does (Wellprint leaves it once on the original M1630).
    fn pump_mic(&mut self, ms: u64, second_exit: bool) -> R<()> {
        if self.h != Some(TRAY_CLEAN) {
            return Err(MaintError::Refused(format!(
                "head block only at tray {TRAY_CLEAN} (is {:?})",
                self.h
            )));
        }
        self.pump_with(ms, "tray at 2000, head MIC block (410B=DE)", |io| {
            let entered = mic_enter(io);
            let held = entered.and_then(|_| Ok(io.hold(ms)?));
            // Leave DE on every path.
            let left = mic_exit(io, [0x5E, 0x5E]);
            held.and(left)
        })?;
        if !second_exit {
            return Ok(());
        }
        self.say("head block left (410B back to 1E)");
        mic_exit(self.io, [0x1E, 0x5E])
    }

    pub fn idle_motor_stop(&mut self) -> R<()> {
        let v = self.io.rd(0x4A0F)?;
        self.say(&format!("idle motor stop (4A0F was {v:02X})"));
        self.idle_stopped = true;
        self.wr(&IDLE_STOP)
    }

    /// The white-ink circulation back on, with the user's timing
    /// ([`MaintIo::loop_on_writes`]; the vendor rewrites only the loop here,
    /// not the stir).
    pub fn idle_motor_restore(&mut self) -> R<()> {
        let on = self.io.loop_on_writes();
        let hex: Vec<String> = on[1..].iter().map(|(_, v)| format!("{v:02X}")).collect();
        self.say(&format!(
            "idle motor restore (4A0F=20, 4078..7B = {})",
            hex.join(" ")
        ));
        self.wr(&on)?;
        self.idle_stopped = false;
        Ok(())
    }

    /// Cap: carriage at home, tray to the sensor if raised, then up 3350.
    pub fn cap(&mut self) -> R<()> {
        self.wait_idle(5_000)?;
        let p = self.settled()?;
        if p.abs() > HOME_TOL {
            return Err(MaintError::Refused(format!(
                "cap: carriage at {p}, not at home"
            )));
        }
        self.lower()?;
        self.panel_title("Move Tray");
        self.tray_up(TRAY_CAP)?;
        self.say("capped");
        Ok(())
    }

    /// Acknowledge pending panel keys (`4008=15`, `4008=11`, through
    /// [`guarded_write`]) until `0x400D` reads idle, waiting up to
    /// [`DRAIN_WAIT_MS`] for a held key. Returns the last value read; any
    /// value that is not a key code is never acknowledged.
    fn drain_keys(&mut self) -> R<u8> {
        let start = self.io.now_ms();
        loop {
            let v = self.io.rd(KEY_REG)?;
            if v == KEY_IDLE || !is_key_code(v) {
                return Ok(v);
            }
            self.say(&format!("acknowledging the panel key {v:#04x}"));
            let a = guarded_write(self.io, &[(HOST_CTRL, KEY_ACK[0])], Allow::default());
            let b = guarded_write(self.io, &[(HOST_CTRL, KEY_ACK[1])], Allow::default());
            a?;
            b?;
            if self.io.now_ms().saturating_sub(start) >= DRAIN_WAIT_MS {
                return Ok(self.io.rd(KEY_REG)?);
            }
            self.io.pause(50);
        }
    }

    /// Ready to start: no blocking state, no motor busy, `0x400D == 0x60`,
    /// carriage at home.
    fn precheck(&mut self) -> R<i32> {
        let f = self.io.rd(0x400F)?;
        if crate::printer::status_blocking(f) {
            return Err(MaintError::Refused(format!(
                "printer reports a blocking state (400F={f:#04x}): cover open or something in the way?"
            )));
        }
        if f & 0x01 == 0 {
            return Err(MaintError::Refused(format!(
                "a motor is busy (400F={f:#04x})"
            )));
        }
        // A panel key pressed earlier stays latched in 400D until it is
        // acknowledged: acknowledge first, then check (CAPTURE010 §6.1).
        let d = self.drain_keys()?;
        if is_key_code(d) {
            return Err(MaintError::Refused(format!(
                "a front-panel key is held down (400D={d:#04x}): release it and try again"
            )));
        }
        if d != KEY_IDLE {
            return Err(MaintError::Refused(format!(
                "printer not ready (400D={d:#04x}, expected 0x60): start it up first"
            )));
        }
        let p = self.settled()?;
        if p.abs() > HOME_TOL {
            return Err(MaintError::Refused(format!(
                "carriage at {p}, not at home: run `opendtf park` first"
            )));
        }
        self.say(&format!(
            "status ok: 400F={f:02X} 400D={d:02X}, carriage at {p}"
        ));
        self.started = true;
        Ok(p)
    }

    /// After an error: pump off, idle motor back, tray to the sensor,
    /// carriage home, cap. Every step is logged; stops at the first step
    /// that cannot be done safely.
    pub fn abort(&mut self) -> R<()> {
        self.say("ABORT 1/6: pump off");
        if let Err(e) = pump_off_io(self.io) {
            self.say(&format!("  pump off failed: {e}; retrying"));
            pump_off_io(self.io)?;
        }
        if self.io.rd(0x410B).map_or(true, |v| v == 0xDE) {
            self.say("ABORT: leaving the head block (410B)");
            mic_exit(self.io, [0x5E, 0x5E])?;
        }
        self.say("ABORT 2/6: idle motor restore");
        self.idle_motor_restore()?;
        self.say("ABORT 3/6: wait for motors to stop");
        self.wait_idle(10_000)?;
        self.say("ABORT 4/6: tray down to its sensor");
        self.lower()?;
        self.say("ABORT 5/6: carriage home");
        self.return_home()?;
        self.say("ABORT 6/6: cap");
        self.cap()?;
        self.say("abort done: pump off, head capped");
        Ok(())
    }

    // ── operations ───────────────────────────────────────────────────

    /// The vendor's head clean, phases 1–7 with the CAPTURE006 corrections,
    /// without the flash bookkeeping.
    fn clean_inner(&mut self) -> R<()> {
        self.title = "Clean...";
        self.precheck()?;
        pump_off_io(self.io)?;
        self.step(0.0, "head cleaning");
        let capped = self.tray_off_sensor()?;
        self.h = Some(if capped { TRAY_CAP } else { 0 });

        self.step(12.5, "idle motor stop, capped suction pulse");
        self.idle_motor_stop()?;
        self.clean_after_idle_stop(capped)
    }

    /// The head clean from the capped suction pulse on (idle motor already
    /// stopped): pulse, soak, wipe, drains, head block, idle motor back, cap.
    fn clean_after_idle_stop(&mut self, capped: bool) -> R<()> {
        let pump = &self.io.model().printer().pump;
        let (pulse, drain, mic, final_drain) = (
            pump.clean_pulse_ms,
            pump.clean_drain_ms,
            pump.clean_mic_ms,
            pump.clean_final_drain_ms,
        );
        if capped {
            self.pump(pulse, "capped pulse")?;
        } else {
            self.say("not capped: no capped pulse");
        }

        self.step(25.0, "soak 4 s");
        self.io.hold(4_000)?;

        self.step(37.5, "uncap, wipe, return");
        self.lower()?;
        let c = self.x_move(
            WIPE_START_STEPS,
            Direction::Away,
            PROFILE_SEEK,
            false,
            4_000,
        )?;
        if !(WIPE_START_RANGE.0..=WIPE_START_RANGE.1).contains(&c) {
            return Err(MaintError::Check(format!(
                "wipe start at {c}, expected {WIPE_START_RANGE:?}"
            )));
        }
        self.tray_up(TRAY_WIPE)?;
        let model = self.io.model();
        let sweep = model.maintenance().wipe_sweep_steps;
        let c = self.x_move(sweep, Direction::Away, PROFILE_SEEK, true, 4_000)?;
        let end = sweep_end_range(model);
        if !(end.0..=end.1).contains(&c) {
            return Err(MaintError::Check(format!(
                "sweep ended at {c}, expected {end:?}"
            )));
        }
        self.panel_title("Move Tray");
        self.tray_down()?;
        self.step(37.5, "carriage return");
        self.return_home()?;

        self.step(50.0, "drain");
        self.step(62.5, "drain 4 s, cap open");
        self.pump(drain, "drain, tray at the sensor")?;

        self.step(75.0, "tray to 2000, pump 8 s with the head block");
        self.tray_up(TRAY_CLEAN)?;
        let cap_from_clean = self.io.model().maintenance().cap_from_clean;
        self.pump_mic(mic, !cap_from_clean)?;

        if cap_from_clean {
            // As Wellprint cleans the original M1630: from the head block's
            // 2000 straight up to the cap (+1350), no drain.
            self.step(87.5, "tray up to the cap");
            self.tray_raise_to_cap()?;
            self.step(100.0, "idle motor restore");
            self.idle_motor_restore()?;
            self.say(&format!(
                "head cleaning done: pump {:.1} s in total, head capped",
                self.pump_used_ms as f64 / 1000.0
            ));
            return Ok(());
        }
        if final_drain == 0 {
            // No final drain (e.g. the original M1630, as Wellprint cleans).
            self.step(87.5, "tray down");
            self.tray_down()?;
        } else {
            self.step(87.5, "tray down, drain 6 s");
            self.tray_down()?;
            self.pump(final_drain, "drain, tray at the sensor")?;
        }

        self.step(100.0, "idle motor restore, cap");
        self.idle_motor_restore()?;
        self.cap()?;
        self.say(&format!(
            "head cleaning done: pump {:.1} s in total, head capped",
            self.pump_used_ms as f64 / 1000.0
        ));
        Ok(())
    }

    /// Power ink flushing (CAPTURE013): with the head capped at home, a 5 s
    /// capped pump and an 8.3 s soak, then the normal head clean from its
    /// capped pulse on. Pump total ≈ 23.4 s, inside its own 24 s budget. The
    /// vendor's flash bookkeeping at the end is left out.
    fn power_flush_inner(&mut self) -> R<()> {
        self.title = "Clean...";
        self.precheck()?;
        pump_off_io(self.io)?;
        self.step(0.0, "power flush");
        if !self.tray_off_sensor()? {
            return Err(MaintError::Refused(
                "power flush: the head isn't capped. Run Home & cap first.".into(),
            ));
        }
        self.h = Some(TRAY_CAP);
        self.pump_limit_ms = POWER_FLUSH_PUMP_MAX_MS;

        let pump = self.io.model().printer().pump.clone();
        if pump.flush == opendtf_protocol::printers::Flush::CappedRun {
            // One capped run (e.g. the original M1630, as Wellprint flushes).
            self.step(10.0, "idle motor stop, pump through the cap");
            self.idle_motor_stop()?;
            self.pump(pump.flush_pump_ms, "power flush, capped (one run)")?;
            self.io.hold(125)?;
            pump_off_io(self.io)?;
            self.step(100.0, "idle motor restore");
            self.idle_motor_restore()?;
            self.say(&format!(
                "power flush done: pump {:.1} s in total, head capped",
                self.pump_used_ms as f64 / 1000.0
            ));
            return Ok(());
        }
        self.step(5.0, "idle motor stop, pump 5 s through the cap");
        self.idle_motor_stop()?;
        self.pump(pump.flush_pump_ms, "power flush, capped")?;
        self.step(10.0, "soak 8.3 s, capped");
        self.io.hold(pump.flush_soak_ms)?;
        self.step(15.0, "head clean");
        self.clean_after_idle_stop(true)?;
        self.say(&format!(
            "power flush done: pump {:.1} s in total, head capped",
            self.pump_used_ms as f64 / 1000.0
        ));
        Ok(())
    }

    fn load_ink_inner(&mut self) -> R<()> {
        self.title = "Load Ink";
        self.precheck()?;
        pump_off_io(self.io)?;
        self.step(0.0, "load ink");
        if !self.tray_off_sensor()? {
            self.say("head not capped: capping first");
            self.h = Some(0);
            self.cap()?;
        } else {
            self.h = Some(TRAY_CAP);
        }
        self.step(10.0, "idle motor stop, pump 5 s through the cap");
        self.idle_motor_stop()?;
        let load = self.io.model().printer().pump.load_ink_ms;
        self.pump(load, "load ink, capped")?;
        // The vendor writes the off a second time, 125 ms later.
        self.io.hold(125)?;
        pump_off_io(self.io)?;
        self.step(100.0, "idle motor restore");
        self.idle_motor_restore()?;
        self.say("load ink done, head capped");
        Ok(())
    }

    fn tray_test_inner(&mut self, height: u32) -> R<()> {
        if height != TRAY_JOB && height != TRAY_CLEAN {
            return Err(MaintError::Refused(format!(
                "tray test height must be {TRAY_JOB} or {TRAY_CLEAN}"
            )));
        }
        self.title = "Move Tray";
        self.precheck()?;
        pump_off_io(self.io)?;
        self.step(0.0, "tray test (no pump)");
        self.lower()?;
        self.step(25.0, &format!("tray up {height}"));
        self.tray_up(height)?;
        self.step(
            50.0,
            &format!("holding at {height} for 5 s: look at the cap and the head"),
        );
        self.io.hold(TRAY_TEST_HOLD_MS)?;
        self.step(75.0, "tray down");
        self.tray_down()?;
        self.step(90.0, "cap");
        self.cap()?;
        self.step(100.0, "tray test done, head capped");
        Ok(())
    }

    /// Run `f`; on error log it and (once anything was done) abort; on every
    /// path switch the pump off.
    fn run(&mut self, f: impl FnOnce(&mut Self) -> R<()>) -> R<()> {
        let r = f(self);
        if let Err(e) = &r {
            self.say(&format!("ERROR: {e}"));
        }
        if r.is_err() && !self.started {
            self.say("nothing was moved or switched on");
        } else if r.is_err()
            && let Err(e2) = self.abort()
        {
            self.say(&format!(
                "ABORT STOPPED: {e2}. The head may not be capped: switch the printer off."
            ));
        }
        if let Err(e) = pump_off_io(self.io) {
            self.say(&format!(
                "WARNING: could not confirm the pump is off: {e}. Switch the printer off."
            ));
        }
        r
    }
}

/// `412C`… `4134`, `410B = R|10` twice, `410B = DE`.
fn mic_enter<L: MaintIo + ?Sized>(io: &mut L) -> R<()> {
    let a = Allow::default();
    guarded_write(io, &le::<4>(0x412C, 0x0019_FFCE), a)?;
    guarded_write(io, &HEAD_CONSTANTS, a)?;
    guarded_write(io, &le::<2>(0x4160, 0xFFFF), a)?;
    guarded_write(io, &le::<4>(0x4128, 0x7F28), a)?;
    guarded_write(io, &le::<4>(0x4130, 0), a)?;
    guarded_write(io, &le::<4>(0x4134, 1), a)?;
    let b = io.rd(0x410B)? | 0x10;
    guarded_write(io, &[(0x410B, b)], a)?;
    let b = io.rd(0x410B)? | 0x10;
    guarded_write(io, &[(0x410B, b)], a)?;
    guarded_write(
        io,
        &[(0x410B, 0xDE)],
        Allow {
            pump: false,
            de: true,
        },
    )
}

/// `R 410B; 4134=1; 410B = p0, p1; 4108=0C; 410B=1E`. Every write is
/// attempted even if an earlier one failed (it leaves the head block); the
/// first error is returned.
fn mic_exit<L: MaintIo + ?Sized>(io: &mut L, p: [u8; 2]) -> R<()> {
    let a = Allow::default();
    let mut first: R<()> = io.rd(0x410B).map(|_| ()).map_err(Into::into);
    let mut w = le::<4>(0x4134, 1).to_vec();
    w.extend([
        (0x410B, p[0]),
        (0x410B, p[1]),
        (0x4108, 0x0C),
        (0x410B, 0x1E),
    ]);
    // 4134 as one transfer, then each 410B/4108 write on its own.
    let groups: [&[(u16, u8)]; 5] = [&w[..4], &w[4..5], &w[5..6], &w[6..7], &w[7..8]];
    for g in groups {
        let r = guarded_write(io, g, a);
        if first.is_ok() {
            first = r;
        }
    }
    first
}

/// Full head clean on any [`MaintIo`] (the printer or the simulator).
pub fn clean<L: MaintIo + ?Sized>(io: &mut L, log: &mut dyn FnMut(&str)) -> R<()> {
    Maint::new(io, log).run(|m| m.clean_inner())
}

/// Power ink flushing on any [`MaintIo`] (CAPTURE013).
pub fn power_flush<L: MaintIo + ?Sized>(io: &mut L, log: &mut dyn FnMut(&str)) -> R<()> {
    Maint::new(io, log).run(|m| m.power_flush_inner())
}

/// Load ink on any [`MaintIo`].
pub fn load_ink<L: MaintIo + ?Sized>(io: &mut L, log: &mut dyn FnMut(&str)) -> R<()> {
    Maint::new(io, log).run(|m| m.load_ink_inner())
}

pub use opendtf_protocol::startup_m1630::{
    WHITE_INTERVAL_MIN_RANGE, WHITE_WORK_S_RANGE, WhiteTiming,
};

/// Inside the allowed ranges?
fn check_timing(t: &WhiteTiming) -> Result<(), String> {
    if t.valid() {
        Ok(())
    } else {
        Err(format!(
            "white-ink timing {t:?} is outside {WHITE_INTERVAL_MIN_RANGE:?} min / \
             {WHITE_WORK_S_RANGE:?} s"
        ))
    }
}

/// Set the white-ink timing as the vendor's end-of-start-up block does:
/// the idle-motor mode off, the stir set, then the circulation on with its
/// timing (CAPTURE015/016). No pump, no moves.
pub fn white_timing_set<L: MaintIo + ?Sized>(
    io: &mut L,
    t: WhiteTiming,
    log: &mut dyn FnMut(&str),
) -> R<()> {
    check_timing(&t).map_err(MaintError::Refused)?;
    let circulation = io.model().white_circulation();
    let (stir, on) = if circulation {
        (t.stir(), t.loop_on())
    } else {
        (t.stir(), opendtf_protocol::startup_m1630::WHITE_LOOP_OFF)
    };
    Maint::new(io, log).run(|m| {
        m.idle_motor_stop()?;
        m.say(&format!(
            "white stir: {} s every {} min (40C3..C6)",
            t.stir_for_s, t.stir_every_min
        ));
        m.wr(&stir)?;
        if circulation {
            m.say(&format!(
                "white circulation on: {} s every {} min (4A0F=20, 4078..7B)",
                t.loop_for_s, t.loop_every_min
            ));
        } else {
            m.say("white circulation kept off (this printer's profile; 4A0F=00, 4078..7B=00)");
        }
        m.wr(&on)?;
        m.idle_stopped = false;
        Ok(())
    })
}

/// White-ink circulation restart on any [`MaintIo`]: the idle-motor mode
/// off, then back on with the same values, exactly as the vendor driver does
/// around a clean (CAPTURE006). No pump, no carriage or tray move. The
/// printer's firmware then runs the circulation on its own timing.
pub fn white_loop_restart<L: MaintIo + ?Sized>(io: &mut L, log: &mut dyn FnMut(&str)) -> R<()> {
    Maint::new(io, log).run(|m| {
        m.idle_motor_stop()?;
        m.idle_motor_restore()
    })
}

/// Tray test on any [`MaintIo`].
pub fn tray_test<L: MaintIo + ?Sized>(io: &mut L, height: u32, log: &mut dyn FnMut(&str)) -> R<()> {
    Maint::new(io, log).run(|m| m.tray_test_inner(height))
}

impl Printer {
    /// Head cleaning (CAPTURE006 §5.4). ≈ 37 s, 18.3 s of pump.
    pub fn clean(&mut self, log: &mut dyn FnMut(&str)) -> Result<(), MaintError> {
        let r = clean(self, log);
        let _ = self.pump_off();
        r
    }

    /// Power ink flushing (CAPTURE013): ≈ 50 s, 23.4 s of pump.
    pub fn power_flush(&mut self, log: &mut dyn FnMut(&str)) -> Result<(), MaintError> {
        let r = power_flush(self, log);
        let _ = self.pump_off();
        r
    }

    /// Load ink (CAPTURE006 §5.3): 5 s pump through the cap. ≈ 6 s.
    pub fn load_ink(&mut self, log: &mut dyn FnMut(&str)) -> Result<(), MaintError> {
        let r = load_ink(self, log);
        let _ = self.pump_off();
        r
    }

    /// Set the white-ink timing (see [`white_timing_set`]).
    pub fn white_timing_set(
        &mut self,
        t: WhiteTiming,
        log: &mut dyn FnMut(&str),
    ) -> Result<(), MaintError> {
        let r = white_timing_set(self, t, log);
        if r.is_ok() {
            // Later restores (after a clean, a job) keep this timing.
            self.set_white_ink(t);
        }
        let _ = self.pump_off();
        r
    }

    /// White-ink circulation restart (see [`white_loop_restart`]).
    pub fn white_loop_restart(&mut self, log: &mut dyn FnMut(&str)) -> Result<(), MaintError> {
        let r = white_loop_restart(self, log);
        let _ = self.pump_off();
        r
    }

    /// Tray test: raise the tray to `height` (1900 or 2000) from the sensor
    /// with the carriage at home and NO pump, hold 5 s, lower, cap.
    pub fn tray_test(&mut self, height: u32, log: &mut dyn FnMut(&str)) -> Result<(), MaintError> {
        let r = tray_test(self, height, log);
        let _ = self.pump_off();
        r
    }
}

#[cfg(test)]
pub(crate) mod tests;
