//! Register-level access to the M1630 Pro board over USB.
//!
//! Commands go out on EP 0x02 as 4-byte ops `[value][addr_lo][addr_hi][op]`
//! (`0x80` write, `0x81` read); read replies come back on EP 0x82.

use std::time::Duration;

use opendtf_protocol::motion::{
    Limits, POSITION_REGS, XMove, Y_IDLE, Y_STATUS, YFeed, arrived, print_limits, x_move_writes,
    y_feed_writes,
};

use opendtf_protocol::profile::PrinterProfile;

use crate::{Board, UsbError, Wire};

pub const EP_CMD_OUT: u8 = 0x02;
pub const EP_CMD_IN: u8 = 0x82;
const TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, thiserror::Error)]
pub enum PrinterError {
    #[error(transparent)]
    Usb(#[from] UsbError),
    #[error("unexpected reply {0:02x?} to a read of {1:#06x}")]
    BadReply(Vec<u8>, u16),
    #[error("carriage did not settle within {0:?} (last position {1})")]
    NotSettled(Duration, i32),
    #[error("film feed did not finish within {0:?} (status {1:#04x})")]
    FeedTimeout(Duration, u8),
    #[error("feed motor is not idle (status {0:#04x}); not feeding")]
    FeedBusy(u8),
    #[error("maintenance tray: {0}")]
    Tray(String),
    #[error("carriage stopped at {got}, expected about {want}")]
    MissedTarget { got: i32, want: i32 },
    #[error("refused a write to {0:#06x}: OpenDTF never writes the printer's flash memory")]
    Flash(u16),
}

/// Every printer connection switches the cap pump off when it is dropped
/// (normal return, error or panic unwind), so no code path can leave it on.
/// `401E=00` also clears the cutter (bit 4, CAPTURE009 §3.5), which shares
/// the register: a dropped connection never leaves the cutter on either.
impl Drop for Printer {
    fn drop(&mut self) {
        let _ = self.write(&[(0x401E, 0x00)]);
    }
}

pub struct Printer {
    board: Box<dyn Wire>,
    panel_open: bool,
    /// Panel frames sent and the 0xED replies (for debugging).
    pub panel_log: Vec<String>,
    /// Print-job carriage limits: the calibrated travel from the printer
    /// profile (`printer.toml`), never above `motion::TRAVEL_CEILING`.
    pub(crate) limits: Limits,
    /// Why the profile could not be read (the safe default is in use).
    pub profile_warning: Option<String>,
    /// The panel shows "Cancel print?" (a job's panel RETURN).
    pub(crate) cancel_prompt_shown: bool,
    /// The white-ink timing the user set: every place that turns the
    /// circulation back on (after a clean, a job, a cut) uses its loop
    /// timing. The vendor's until [`Printer::set_white_ink`].
    white_ink: crate::maint::WhiteTiming,
    /// Which printer this is (pump bit, cutter, print motion). The M1630
    /// Pro until [`Printer::set_model`].
    model: opendtf_protocol::model::PrinterModel,
    /// Tests only: reposition before every pass whose pre-roll differs, as
    /// before 1.11 (to measure what skipping saves).
    pub(crate) always_reposition: bool,
    /// Tests: one move to a far pre-roll, as 1.12.6 did (no hops).
    pub(crate) no_preroll_hops: bool,
    /// Tests: ignore the printer's shortest pre-roll move (1.13.0's way).
    pub(crate) no_preroll_min: bool,
}

fn hexs(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Does `0x400F` report a blocking state (cover open, safety stop:
/// bits 2 or 5, e.g. 0x37)? 0x17 is not one: it is how a carriage move ends
/// after a stop request (a released hold, CAPTURE014 §2.1), until the next
/// move.
pub fn status_blocking(v: u8) -> bool {
    v & 0x24 != 0 && v != 0x17
}

impl Printer {
    /// Use this white-ink timing from now on wherever the circulation is
    /// turned back on (an invalid one falls back to the vendor's). Nothing
    /// is sent: see [`Printer::white_timing_set`] for that.
    /// Drive this printer as `model` from now on (its pump bit, cutter and
    /// print motion). Nothing is sent.
    pub fn set_model(&mut self, model: opendtf_protocol::model::PrinterModel) {
        self.model = model;
    }

    /// The printer model in use ([`Printer::set_model`]).
    pub fn model(&self) -> opendtf_protocol::model::PrinterModel {
        self.model
    }

    pub fn set_white_ink(&mut self, t: crate::maint::WhiteTiming) {
        self.white_ink = t.or_default();
    }

    /// The white-ink timing in use ([`Printer::set_white_ink`]).
    pub fn white_ink(&self) -> crate::maint::WhiteTiming {
        self.white_ink
    }

    /// The circulation-on writes with the timing in use (the vendor's
    /// [`opendtf_protocol::startup_m1630::WHITE_LOOP_ON`] by default).
    pub(crate) fn idle_restore(&self) -> [(u16, u8); 5] {
        if self.model.white_circulation() {
            self.white_ink.loop_on()
        } else {
            opendtf_protocol::startup_m1630::WHITE_LOOP_OFF
        }
    }

    /// Open the M1630 Pro board (04b4:00f1) and drop any stale replies.
    ///
    /// The print-job carriage limits come from the printer profile
    /// ([`PrinterProfile::load`]): 13 000 unless `opendtf travel-test` has
    /// calibrated more, never above 13 900.
    pub fn open() -> Result<Self, PrinterError> {
        let (profile, profile_warning) = PrinterProfile::load();
        let mut p = Self {
            board: Box::new(Board::open(0x04B4, 0x00F1, 0)?),
            panel_open: false,
            panel_log: Vec::new(),
            limits: profile.limits(),
            profile_warning,
            cancel_prompt_shown: false,
            white_ink: crate::maint::WhiteTiming::default(),
            model: opendtf_protocol::model::PrinterModel::Pro,
            always_reposition: false,
            no_preroll_hops: false,
            no_preroll_min: false,
        };
        p.drain();
        Ok(p)
    }

    /// A printer on another wire (the simulated board in tests and dry
    /// runs: [`crate::sim_wire::SimWire`]), with explicit carriage limits.
    /// Never touches USB unless `wire` does.
    pub fn with_wire(wire: Box<dyn Wire>, limits: Limits) -> Self {
        let mut p = Self {
            board: wire,
            panel_open: false,
            panel_log: Vec::new(),
            limits,
            profile_warning: None,
            cancel_prompt_shown: false,
            white_ink: crate::maint::WhiteTiming::default(),
            model: opendtf_protocol::model::PrinterModel::Pro,
            always_reposition: false,
            no_preroll_hops: false,
            no_preroll_min: false,
        };
        p.drain();
        p
    }

    /// Wait on the wire's clock (virtual on the simulator).
    pub fn sleep(&mut self, d: Duration) {
        self.board.sleep(d);
    }

    /// The wire's monotonic clock.
    pub fn now(&self) -> Duration {
        self.board.now()
    }

    /// Print-job carriage limits in force for this connection.
    pub fn limits(&self) -> Limits {
        self.limits
    }

    /// Use a different calibrated travel for this connection (clamped to
    /// `motion::TRAVEL_CEILING`, as everywhere).
    pub fn set_max_travel(&mut self, max_travel: i32) {
        self.limits = print_limits(max_travel);
    }

    pub fn board_mut(&mut self) -> &mut dyn Wire {
        &mut *self.board
    }

    /// Discard replies left queued on EP 0x82 by an earlier session.
    pub fn drain(&mut self) -> usize {
        let mut n = 0;
        while n < 64 {
            match self
                .board
                .bulk_in(EP_CMD_IN, 512, Duration::from_millis(30))
            {
                Ok(r) if !r.is_empty() => n += 1,
                _ => break,
            }
        }
        n
    }

    /// Read registers, **one per transfer**. The board drops replies when a
    /// single transfer carries several reads (it returned only 2 of 4 when
    /// tested on 2026-12-18), so each read is its own round trip.
    pub fn read(&mut self, addrs: &[u16]) -> Result<Vec<u8>, PrinterError> {
        let mut out = Vec::with_capacity(addrs.len());
        for a in addrs {
            let [lo, hi] = a.to_le_bytes();
            self.board
                .bulk_out(EP_CMD_OUT, &[0, lo, hi, 0x81], TIMEOUT)?;
            // Skip stale replies left by an earlier exchange (e.g. the
            // start-up replay left one answer to a 0x4008 read queued on
            // 2026-12-18): they carry their own address, so a reply for a
            // different register is discarded and the next one read.
            let mut tries = 0;
            loop {
                let reply = self.board.bulk_in(EP_CMD_IN, 512, TIMEOUT)?;
                match reply.as_slice() {
                    [v, rl, rh, 0x81] if u16::from_le_bytes([*rl, *rh]) == *a => {
                        out.push(*v);
                        break;
                    }
                    [_, _, _, 0x81] if tries < 8 => tries += 1,
                    _ => return Err(PrinterError::BadReply(reply.clone(), *a)),
                }
            }
        }
        Ok(out)
    }

    /// Write registers in one transfer, in order.
    pub fn write(&mut self, writes: &[(u16, u8)]) -> Result<(), PrinterError> {
        // The last guard for every register write: a flash address refuses
        // the whole batch before anything is sent.
        if let Some(&(a, _)) = writes
            .iter()
            .find(|(a, _)| opendtf_protocol::regs::is_flash(*a))
        {
            return Err(PrinterError::Flash(a));
        }
        let mut cmd = Vec::with_capacity(writes.len() * 4);
        for (a, v) in writes {
            let [lo, hi] = a.to_le_bytes();
            cmd.extend_from_slice(&[*v, lo, hi, 0x80]);
        }
        self.board.bulk_out(EP_CMD_OUT, &cmd, TIMEOUT)?;
        Ok(())
    }

    /// Current carriage position (signed counts; ≈5 at home).
    ///
    /// The encoder count must be **latched** first: toggle bit 3 of `0x4108`,
    /// exactly as the vendor driver does before every read of `0x417C`.
    /// Without the latch the register holds a stale snapshot (it read 5 while
    /// the carriage was at 411 on 2026-12-18).
    pub fn position(&mut self) -> Result<i32, PrinterError> {
        // Exactly the vendor's writes (always 0x00 then 0x08, never a
        // read-modify-write): keeping other bits (0x88 after a job reset,
        // 0x0C after the head set-up pulses) made the head fire the whole
        // pass at once, before the carriage reached the window.
        self.read(&[0x4108])?;
        self.write(&[(0x4108, 0x00)])?;
        self.write(&[(0x4108, 0x08)])?;
        let b = self.read(&POSITION_REGS)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// Wait until the position stops changing for `still` (or `timeout`).
    pub fn wait_settled(
        &mut self,
        still: Duration,
        timeout: Duration,
    ) -> Result<i32, PrinterError> {
        let start = self.now();
        let mut last = self.position()?;
        let mut since = self.now();
        loop {
            self.sleep(Duration::from_millis(20));
            let p = self.position()?;
            if p != last {
                last = p;
                since = self.now();
            } else if self.now() - since >= still {
                return Ok(p);
            }
            if self.now() - start > timeout {
                return Err(PrinterError::NotSettled(timeout, p));
            }
        }
    }

    /// Execute a planned move (see `opendtf_protocol::motion::plan_x`), then
    /// verify where the carriage stopped.
    pub fn execute_x(&mut self, m: &XMove) -> Result<i32, PrinterError> {
        // Same grouping as the vendor driver (capture 005): profile + length +
        // load in one transfer, then the start strobe, then idle.
        // Never move the carriage with the cap/wiper tray raised.
        if self.read(&[0x400F])?[0] & 0x02 == 0 {
            self.tray_down()
                .map_err(|e| PrinterError::Tray(e.to_string()))?;
        }
        let w = x_move_writes(m);
        let (setup, strobes) = w.split_at(w.len() - 2);
        self.write(setup)?;
        for s in strobes {
            self.write(std::slice::from_ref(s))?;
        }
        let got = self.wait_settled(Duration::from_millis(300), Duration::from_secs(5))?;
        if !arrived(m, got) {
            return Err(PrinterError::MissedTarget { got, want: m.to });
        }
        Ok(got)
    }

    /// Execute a planned forward film feed and wait until the feed motor is
    /// idle again (`0x40A0` back to `0x09`). Returns whether the busy state
    /// (anything other than idle) was seen in between, i.e. proof the board
    /// actually ran the feed.
    pub fn execute_feed(&mut self, f: &YFeed) -> Result<bool, PrinterError> {
        let st = self.read(&[Y_STATUS])?[0];
        // 0x07 = idle before the feed motor's first use (PASS_SPEC §5).
        if st != Y_IDLE && st != 0x07 {
            return Err(PrinterError::FeedBusy(st));
        }
        for group in y_feed_writes(f) {
            self.write(&group)?;
        }
        let timeout = Duration::from_secs(3);
        let start = self.now();
        let mut saw_busy = false;
        loop {
            let st = self.read(&[Y_STATUS])?[0];
            if st != Y_IDLE && st != 0x07 {
                saw_busy = true;
            } else if saw_busy || self.now() - start > Duration::from_millis(400) {
                return Ok(saw_busy);
            }
            if self.now() - start > timeout {
                return Err(PrinterError::FeedTimeout(timeout, st));
            }
        }
    }

    /// Write the four front-panel lines (the panel shows "Offline Mode"
    /// until a host writes it).
    pub fn show(&mut self, lines: [&str; 4]) -> Result<(), PrinterError> {
        use opendtf_protocol::display::{
            ACK_SETUP, HELLO, HELLO_SETUP, LINE_SETUP, SESSION_SETUP, line_frame, session_frame,
        };
        // Panel session opening, in the vendor's order; each frame is
        // followed by the 17-byte 0xED read.
        if !self.panel_open {
            for (setup, data) in [
                (SESSION_SETUP, session_frame(0x3C).to_vec()),
                (HELLO_SETUP, HELLO.to_vec()),
                (SESSION_SETUP, session_frame(0x00).to_vec()),
            ] {
                self.board.control(setup, &data, TIMEOUT)?;
                let r = self.board.control(ACK_SETUP, &[], TIMEOUT)?;
                self.panel_log
                    .push(format!("{} -> {}", hexs(&data), hexs(&r)));
            }
            self.panel_open = true;
        }
        for (i, text) in lines.iter().enumerate() {
            let f = line_frame(i as u8, text);
            self.board.control(LINE_SETUP, &f, TIMEOUT)?;
            let r = self.board.control(ACK_SETUP, &[], TIMEOUT)?;
            self.panel_log.push(format!("{} -> {}", hexs(&f), hexs(&r)));
        }
        Ok(())
    }

    /// Skip the panel session opening on the next [`Self::show`]: an earlier
    /// connection already opened it (the app re-opens the device for every
    /// panel refresh and only opens the session once).
    pub fn assume_panel_session(&mut self) {
        self.panel_open = true;
    }

    pub fn panel_is_open(&self) -> bool {
        self.panel_open
    }

    /// Cap pump off (`0x401E` bit 1 = pump, MAINT_SPEC; vendor idles at 0).
    pub fn pump_off(&mut self) -> Result<(), PrinterError> {
        self.write(&[(0x401E, 0x00)])?;
        self.write(&[(0x401F, 0x00)])
    }

    /// Panel heartbeat: the 16-byte session frame with v = 0 (Colorbox sends
    /// it every few seconds).
    pub fn panel_heartbeat(&mut self) -> Result<(), PrinterError> {
        use opendtf_protocol::display::{ACK_SETUP, SESSION_SETUP, session_frame};
        let f = session_frame(0);
        self.board.control(SESSION_SETUP, &f, TIMEOUT)?;
        let r = self.board.control(ACK_SETUP, &[], TIMEOUT)?;
        self.panel_log.push(format!("{} -> {}", hexs(&f), hexs(&r)));
        Ok(())
    }
}
