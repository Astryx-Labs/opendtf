//! Front-panel keys and the Film Cutting Switch (`tools/capture010/CAPTURE010.md`).
//!
//! * **Keys** (proven, §1–§2): `0x400D` reads `0x60` when idle and
//!   `0x70 | code` while a key is pending (E RETURN, 1 ENTER, 5 DOWN, 6 UP,
//!   9 LEFT, 2 RIGHT). The board latches one key until the host
//!   acknowledges it with `0x4008 = 0x15` then `0x4008 = 0x11` (bit 2 =
//!   acknowledge), exactly as the vendor's idle loop does. The firmware acts
//!   on no key: the host does everything.
//! * **Film Cutting Switch** (§4): not on `0x400D`. `0x4A0D` bit 5 (`0x20`)
//!   and `0x40B3` bit 4 both follow the switch level (live read-only test,
//!   2026-12-19: set while held, clear at release). The host never writes
//!   either. [`CutSwitch`] fires once per debounced press (seen clear, then
//!   set on two consecutive polls), never while busy, never again until a
//!   release, and not within 2 s of the printer having been busy.
//!
//! Every operation that refuses on a non-idle `0x400D` (the cutter, the
//! maintenance pre-checks) first runs [`drain_keys`]: a pending key is
//! acknowledged and the register read again, so a key pressed earlier no
//! longer blocks it. Only key codes (`0x7x`) are acknowledged; any other
//! value is left alone and still refuses.

use std::time::Duration;

use crate::maint::MaintIo;
use crate::printer::{Printer, PrinterError};

/// The key register.
pub const KEY_REG: u16 = 0x400D;
/// `0x400D` with no key pending.
pub const KEY_IDLE: u8 = 0x60;
/// The host control register whose bit 2 acknowledges a key.
pub const HOST_CTRL: u16 = 0x4008;
/// The acknowledge pair, written as two transfers (vendor, 70/70 cycles).
pub const KEY_ACK: [u8; 2] = [0x15, 0x11];
/// The cut switch's trigger register and bit.
pub const CUT_SWITCH_REG: u16 = 0x4A0D;
pub const CUT_SWITCH_BIT: u8 = 0x20;
/// The cut switch's (likely) level register and bit.
pub const CUT_LEVEL_REG: u16 = 0x40B3;
pub const CUT_LEVEL_BIT: u8 = 0x10;
/// How long [`drain_keys`] waits for a held key to be released.
pub const DRAIN_WAIT_MS: u64 = 1_000;
/// After the printer was busy, the cut switch is ignored this long.
pub const CUT_SWITCH_HOLDOFF: Duration = Duration::from_secs(2);

/// A front-panel key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    Return,
    Enter,
    Down,
    Up,
    Left,
    Right,
}

impl Key {
    pub const ALL: [Key; 6] = [
        Key::Return,
        Key::Enter,
        Key::Down,
        Key::Up,
        Key::Left,
        Key::Right,
    ];

    /// The value `0x400D` reads while this key is pending.
    pub fn code(self) -> u8 {
        0x70 | match self {
            Key::Return => 0x0E,
            Key::Enter => 0x01,
            Key::Down => 0x05,
            Key::Up => 0x06,
            Key::Left => 0x09,
            Key::Right => 0x02,
        }
    }

    /// `0x400D` → key (`None` for idle and any other value).
    pub fn decode(v: u8) -> Option<Key> {
        Key::ALL.into_iter().find(|k| k.code() == v)
    }

    pub fn name(self) -> &'static str {
        match self {
            Key::Return => "RETURN",
            Key::Enter => "ENTER",
            Key::Down => "DOWN",
            Key::Up => "UP",
            Key::Left => "LEFT",
            Key::Right => "RIGHT",
        }
    }

    /// Jog and feed keys repeat while held; ENTER and RETURN never do.
    pub fn repeats(self) -> bool {
        matches!(self, Key::Down | Key::Up | Key::Left | Key::Right)
    }
}

/// What one read of `0x400D` found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyState {
    Idle,
    /// A key was pending (and has been acknowledged).
    Pressed(Key),
    /// Neither idle nor a key code: left alone (a fault code?), not acked.
    Other(u8),
}

/// Is `v` a key code (`0x7x`) the acknowledge may clear?
pub fn is_key_code(v: u8) -> bool {
    v & 0xF0 == 0x70
}

/// The acknowledge on any [`MaintIo`]: `4008=15`, then `4008=11`, two
/// transfers. The second write runs even if the first failed, so `0x4008`
/// is never left at `0x15`.
pub fn ack_io<L: MaintIo + ?Sized>(io: &mut L) -> Result<(), PrinterError> {
    let a = io.wr(&[(HOST_CTRL, KEY_ACK[0])]);
    let b = io.wr(&[(HOST_CTRL, KEY_ACK[1])]);
    a.and(b)
}

/// Read `0x400D`; acknowledge a pending key.
pub fn poll_key_io<L: MaintIo + ?Sized>(io: &mut L) -> Result<KeyState, PrinterError> {
    let v = io.rd(KEY_REG)?;
    if v == KEY_IDLE {
        return Ok(KeyState::Idle);
    }
    if !is_key_code(v) {
        return Ok(KeyState::Other(v));
    }
    ack_io(io)?;
    Ok(match Key::decode(v) {
        Some(k) => KeyState::Pressed(k),
        None => KeyState::Other(v),
    })
}

/// Acknowledge pending keys until `0x400D` reads idle, waiting up to
/// `wait_ms` for a held key to be released. Returns the last value read:
/// [`KEY_IDLE`], a key code still held after `wait_ms`, or any other value
/// (never acknowledged). Callers refuse on anything but [`KEY_IDLE`].
pub fn drain_keys<L: MaintIo + ?Sized>(io: &mut L, wait_ms: u64) -> Result<u8, PrinterError> {
    let start = io.now_ms();
    loop {
        let v = io.rd(KEY_REG)?;
        if v == KEY_IDLE || !is_key_code(v) {
            return Ok(v);
        }
        ack_io(io)?;
        if io.now_ms().saturating_sub(start) >= wait_ms {
            // Read once more after the last acknowledge.
            return io.rd(KEY_REG);
        }
        io.pause(50);
    }
}

/// Edge detector for the Film Cutting Switch (`0x4A0D` bit 5).
///
/// Live read-only test on the Mac (2026-12-19): **`4A0D` bit 5 and `40B3`
/// bit 4 follow the switch level** (set while held, clear at release; not
/// latched, not clear-on-read), and a short tap was missed by a 100 ms
/// poll. So the switch must be polled fast (the app: every 40 ms) and held
/// briefly. A press fires once when the bit has been seen clear and then
/// set on [`CUT_SWITCH_DEBOUNCE`] consecutive polls; it never fires again
/// until a release (clear) is seen, never while the printer is busy, and
/// not within [`CUT_SWITCH_HOLDOFF`] of the printer having been busy. A
/// bit already set at the first read, or after a busy period, does not
/// fire: it must be seen clear first.
#[derive(Debug, Clone, Default)]
pub struct CutSwitch {
    /// A clear bit was seen since the last press / busy period.
    armed: bool,
    /// Consecutive polls with the bit set.
    set_polls: u32,
    /// When the printer was last seen busy.
    busy_at: Option<Duration>,
}

/// Consecutive set polls that make a press (debounce).
pub const CUT_SWITCH_DEBOUNCE: u32 = 2;

/// One read of the cut switch registers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CutSwitchRead {
    pub r4a0d: u8,
    pub r40b3: u8,
    /// A press to act on.
    pub fired: bool,
}

impl CutSwitch {
    pub fn new() -> Self {
        Self::default()
    }

    /// The printer is busy (a job, maintenance, start-up, a manual action,
    /// or the cut itself): disarm, start the hold-off.
    pub fn busy(&mut self, now: Duration) {
        self.armed = false;
        self.set_polls = 0;
        self.busy_at = Some(now);
    }

    /// Feed one `0x4A0D` value read at `now`; `true` = act on a press.
    pub fn update(&mut self, r4a0d: u8, now: Duration) -> bool {
        if r4a0d & CUT_SWITCH_BIT == 0 {
            // Released (or never pressed): the next press may fire.
            self.armed = true;
            self.set_polls = 0;
            return false;
        }
        if !self.armed {
            return false;
        }
        let held_off = self
            .busy_at
            .is_some_and(|t| now.saturating_sub(t) < CUT_SWITCH_HOLDOFF);
        if held_off {
            // Pressed during the hold-off: ignored until released.
            self.armed = false;
            self.set_polls = 0;
            return false;
        }
        self.set_polls += 1;
        if self.set_polls >= CUT_SWITCH_DEBOUNCE {
            // One press, one cut: nothing more until a release.
            self.armed = false;
            self.set_polls = 0;
            return true;
        }
        false
    }
}

impl Printer {
    /// The key acknowledge (`4008=15`, `4008=11`).
    pub fn ack_key(&mut self) -> Result<(), PrinterError> {
        ack_io(self)
    }

    /// Read `0x400D` once; acknowledge and report a pending key.
    pub fn poll_key_state(&mut self) -> Result<KeyState, PrinterError> {
        poll_key_io(self)
    }

    /// Read `0x400D`; if a key is pending, acknowledge it and return it.
    pub fn poll_key(&mut self) -> Result<Option<Key>, PrinterError> {
        Ok(match self.poll_key_state()? {
            KeyState::Pressed(k) => Some(k),
            _ => None,
        })
    }

    /// Acknowledge pending keys until idle (see [`drain_keys`]).
    pub fn drain_keys(&mut self) -> Result<u8, PrinterError> {
        drain_keys(self, DRAIN_WAIT_MS)
    }

    /// Read `0x4A0D` and `0x40B3` and run the edge detector. While `busy`
    /// nothing fires (and the detector is reset).
    pub fn poll_cut_switch(
        &mut self,
        sw: &mut CutSwitch,
        busy: bool,
    ) -> Result<CutSwitchRead, PrinterError> {
        let r = self.read(&[CUT_SWITCH_REG, CUT_LEVEL_REG])?;
        let now = self.now();
        let fired = if busy {
            sw.busy(now);
            false
        } else {
            sw.update(r[0], now)
        };
        Ok(CutSwitchRead {
            r4a0d: r[0],
            r40b3: r[1],
            fired,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::maint::sim::Sim;
    use crate::sim_wire::sim_printer;

    #[test]
    fn key_codes_decode_and_round_trip() {
        assert_eq!(Key::decode(0x7E), Some(Key::Return));
        assert_eq!(Key::decode(0x71), Some(Key::Enter));
        assert_eq!(Key::decode(0x75), Some(Key::Down));
        assert_eq!(Key::decode(0x76), Some(Key::Up));
        assert_eq!(Key::decode(0x79), Some(Key::Left));
        assert_eq!(Key::decode(0x72), Some(Key::Right));
        assert_eq!(Key::decode(0x60), None);
        assert_eq!(Key::decode(0x37), None);
        assert_eq!(Key::decode(0x73), None);
        for k in Key::ALL {
            assert_eq!(Key::decode(k.code()), Some(k));
        }
        assert!(Key::Left.repeats() && !Key::Enter.repeats() && !Key::Return.repeats());
    }

    #[test]
    fn a_pending_key_is_decoded_and_the_ack_clears_the_latch() {
        let (mut p, sim) = sim_printer(13_000);
        assert_eq!(p.poll_key().unwrap(), None);
        sim.lock().unwrap().press_key(Key::Left.code());
        // Latched until acknowledged: a plain read keeps seeing it.
        assert_eq!(p.read(&[KEY_REG]).unwrap()[0], 0x79);
        assert_eq!(p.read(&[KEY_REG]).unwrap()[0], 0x79);
        assert_eq!(p.poll_key().unwrap(), Some(Key::Left));
        assert_eq!(p.read(&[KEY_REG]).unwrap()[0], KEY_IDLE);
        assert_eq!(p.poll_key().unwrap(), None);
        // The acknowledge is exactly 4008=15 then 4008=11.
        let s = sim.lock().unwrap();
        let w: Vec<(u16, u8)> = s
            .writes
            .iter()
            .filter(|w| w.addr == HOST_CTRL)
            .map(|w| (w.addr, w.val))
            .collect();
        assert_eq!(w, vec![(0x4008, 0x15), (0x4008, 0x11)]);
        assert_eq!(s.reg(0x4008), 0x11);
    }

    #[test]
    fn a_held_key_is_reported_again_after_the_ack_and_idle_after_release() {
        let (mut p, sim) = sim_printer(13_000);
        sim.lock().unwrap().hold_key(Key::Right.code());
        assert_eq!(p.poll_key().unwrap(), Some(Key::Right));
        assert_eq!(p.poll_key().unwrap(), Some(Key::Right));
        sim.lock().unwrap().release_key();
        // The last acknowledge, while still held, latched it once more: one
        // more report, then idle. (A held key is told apart from that stale
        // report by reading again right after the acknowledge.)
        assert_eq!(p.poll_key().unwrap(), Some(Key::Right));
        assert_eq!(p.poll_key().unwrap(), None);
        assert_eq!(p.poll_key().unwrap(), None);
    }

    #[test]
    fn other_values_are_never_acknowledged() {
        let (mut p, sim) = sim_printer(13_000);
        sim.lock().unwrap().set(KEY_REG, 0x50);
        assert_eq!(p.poll_key_state().unwrap(), KeyState::Other(0x50));
        assert_eq!(p.drain_keys().unwrap(), 0x50);
        assert!(
            !sim.lock()
                .unwrap()
                .writes
                .iter()
                .any(|w| w.addr == HOST_CTRL)
        );
    }

    #[test]
    fn drain_waits_for_a_held_key_then_gives_up() {
        let mut sim = Sim::capped();
        sim.press_key(Key::Down.code());
        assert_eq!(drain_keys(&mut sim, DRAIN_WAIT_MS).unwrap(), KEY_IDLE);
        sim.hold_key(Key::Up.code());
        let t = sim.t;
        assert_eq!(drain_keys(&mut sim, DRAIN_WAIT_MS).unwrap(), 0x76);
        assert!(sim.t - t >= DRAIN_WAIT_MS);
    }

    #[test]
    fn the_cut_switch_fires_once_per_debounced_press() {
        let s = |ms: u64| Duration::from_millis(ms);
        let mut c = CutSwitch::new();
        // Set at the very first read: never seen released, never fires.
        assert!(!c.update(0x20, s(0)));
        assert!(!c.update(0x20, s(40)));
        assert!(!c.update(0x20, s(80)));
        // Released, then held: fires on the 2nd consecutive set poll.
        assert!(!c.update(0x00, s(120)));
        assert!(!c.update(0x20, s(160)), "one poll is a bounce");
        assert!(c.update(0x20, s(200)));
        // Still held (level): never again until released.
        for t in 0..50 {
            assert!(!c.update(0x20, s(240 + 40 * t)));
        }
        // A single-poll bounce does not fire.
        assert!(!c.update(0x00, s(2_300)));
        assert!(!c.update(0x20, s(2_340)));
        assert!(!c.update(0x00, s(2_380)));
        assert!(!c.update(0x20, s(2_420)));
        assert!(c.update(0x20, s(2_460)));
        // Busy: disarmed; a press within 2 s of the last busy is ignored
        // until it is released, and must be seen clear first.
        assert!(!c.update(0x00, s(2_500)));
        c.busy(s(3_000));
        assert!(!c.update(0x20, s(3_100)));
        assert!(!c.update(0x20, s(3_140)));
        assert!(!c.update(0x00, s(3_500)));
        assert!(!c.update(0x20, s(3_540)));
        assert!(!c.update(0x20, s(3_580)), "within the hold-off");
        assert!(!c.update(0x20, s(5_100)), "held through the hold-off");
        assert!(!c.update(0x00, s(5_140)));
        assert!(!c.update(0x20, s(5_180)));
        assert!(c.update(0x20, s(5_220)));
        // Other bits do not matter.
        let mut c = CutSwitch::new();
        assert!(!c.update(0x00, s(0)));
        assert!(!c.update(0xDF, s(40)));
        assert!(!c.update(0xDF, s(80)));
    }

    #[test]
    fn poll_cut_switch_reads_both_registers_and_never_fires_busy() {
        let (mut p, sim) = sim_printer(13_000);
        let mut c = CutSwitch::new();
        let r = p.poll_cut_switch(&mut c, false).unwrap();
        assert_eq!((r.r4a0d, r.r40b3, r.fired), (0x00, 0x03, false));
        sim.lock().unwrap().cut_switch(true);
        assert!(!p.poll_cut_switch(&mut c, true).unwrap().fired, "busy");
        assert!(!p.poll_cut_switch(&mut c, true).unwrap().fired, "busy");
        sim.lock().unwrap().cut_switch(false);
        p.sleep(Duration::from_secs(3));
        assert!(!p.poll_cut_switch(&mut c, false).unwrap().fired);
        sim.lock().unwrap().cut_switch(true);
        let r = p.poll_cut_switch(&mut c, false).unwrap();
        // Both bits follow the level (live test 2026-12-19).
        assert_eq!((r.r4a0d, r.r40b3), (0x20, 0x13));
        assert!(!r.fired, "debounce: one poll");
        assert!(p.poll_cut_switch(&mut c, false).unwrap().fired);
        assert!(!p.poll_cut_switch(&mut c, false).unwrap().fired);
        sim.lock().unwrap().cut_switch(false);
        let r = p.poll_cut_switch(&mut c, false).unwrap();
        assert_eq!((r.r4a0d, r.r40b3, r.fired), (0x00, 0x03, false));
        // The host never writes either register.
        assert!(
            !sim.lock()
                .unwrap()
                .writes
                .iter()
                .any(|w| w.addr == CUT_SWITCH_REG || w.addr == CUT_LEVEL_REG)
        );
    }
}
