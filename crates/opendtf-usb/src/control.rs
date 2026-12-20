//! Pause and cancel requests for a running print job, shared between the
//! print worker (which acts on them only at safe points) and the UI.
//!
//! The driver honors the requests at these points only
//! ([`crate::printer::Printer::print_stream_ctl`]):
//!
//! * **Cancel** during the job-start pause (pump window), at every pass
//!   boundary, and while paused. A pass that is already armed and moving
//!   always finishes first (≤ 4 s): the board fires it on its own and how to
//!   clear an armed pass was never captured (PASS_SPEC §10 q7). Cancel then
//!   runs the normal abort: pump off, head drive and fire off, carriage home
//!   with computed moves, park, cap.
//! * **Pause** at the next pass boundary: the current pass completes, its feed
//!   finishes, the carriage comes to rest at the run-out point (beyond the
//!   fire window) and nothing is armed. After [`JobControl::park_after`] the
//!   pause parks and caps the head to protect the nozzles.
//!
//! The front panel can cancel too ([`JobControl::panel_key`]): RETURN asks
//! "Cancel print? ENTER = yes, RETURN = no" (on the panel and in the app),
//! ENTER confirms through the same [`JobControl::cancel`]. The driver
//! reads the keys at pass boundaries and while paused.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::time::Duration;

use crate::keys::Key;

/// Longest a paused job waits uncapped before it parks and caps.
pub const PARK_AFTER: Duration = Duration::from_secs(60);

/// Where a job is, as the driver reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Phase {
    Running = 0,
    /// Pause requested: finishing the current pass.
    Pausing = 1,
    /// Stopped at a pass boundary, head uncapped (short pause).
    Paused = 2,
    /// Paused long enough that the head was parked and capped.
    PausedCapped = 3,
    /// Repositioning and re-validating before the next pass.
    Resuming = 4,
    /// Cancel requested or running the safe abort.
    Canceling = 5,
    /// The job has ended (done, failed or canceled).
    Ended = 6,
    /// Stopped at a pass boundary for a head clean, then continuing.
    Cleaning = 7,
}

impl Phase {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Phase::Pausing,
            2 => Phase::Paused,
            3 => Phase::PausedCapped,
            4 => Phase::Resuming,
            5 => Phase::Canceling,
            6 => Phase::Ended,
            7 => Phase::Cleaning,
            _ => Phase::Running,
        }
    }

    /// Status-bar / panel word.
    pub fn label(self) -> &'static str {
        match self {
            Phase::Running => "Printing",
            Phase::Pausing => "Pausing…",
            Phase::Paused => "Paused",
            Phase::PausedCapped => "Paused (capped)",
            Phase::Resuming => "Resuming…",
            Phase::Canceling => "Canceling…",
            Phase::Ended => "Ended",
            Phase::Cleaning => "Cleaning the head (≈ 40 s), then continuing",
        }
    }

    pub fn is_paused(self) -> bool {
        matches!(self, Phase::Paused | Phase::PausedCapped)
    }
}

/// Requests from the UI and the phase reported by the driver.
#[derive(Debug)]
pub struct JobControl {
    cancel: AtomicBool,
    pause: AtomicBool,
    phase: AtomicU8,
    park_after: Mutex<Option<Duration>>,
    /// "Cancel print?" is being asked (panel RETURN, not answered yet).
    cancel_prompt: AtomicBool,
    /// Clean the head at the next safe point (one shot).
    clean: AtomicBool,
    /// Clean the head once this many passes were printed since the last
    /// clean (`None` = only on request). Colorbox's driver: 800, counted
    /// across jobs (CAPTURE012 §4.4).
    clean_interval: Mutex<Option<u32>>,
    /// Passes printed since the last completed head clean. The app seeds it
    /// before the job (it persists across jobs and sessions); the driver
    /// adds one per printed pass and sets it to 0 after a clean.
    passes_since_clean: AtomicU32,
}

/// What a panel key did to a running job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptChange {
    /// Ignored (every key but RETURN, and ENTER without the question).
    None,
    /// RETURN: "Cancel print?" is now asked.
    Asked,
    /// RETURN again: the question was withdrawn; the job goes on.
    Dismissed,
    /// ENTER while asked: canceled (safe stop at the next safe point).
    Canceled,
}

impl Default for JobControl {
    fn default() -> Self {
        Self {
            cancel: AtomicBool::new(false),
            pause: AtomicBool::new(false),
            phase: AtomicU8::new(Phase::Running as u8),
            park_after: Mutex::new(Some(PARK_AFTER)),
            cancel_prompt: AtomicBool::new(false),
            clean: AtomicBool::new(false),
            clean_interval: Mutex::new(None),
            passes_since_clean: AtomicU32::new(0),
        }
    }
}

impl JobControl {
    pub fn new() -> Self {
        Self::default()
    }

    /// Ask the job to stop safely. Cannot be undone.
    pub fn cancel(&self) {
        self.cancel_prompt.store(false, Ordering::SeqCst);
        self.cancel.store(true, Ordering::SeqCst);
        if self.phase() != Phase::Ended {
            self.set_phase(Phase::Canceling);
        }
    }

    /// Ask the job to pause after the current pass.
    pub fn pause(&self) {
        self.pause.store(true, Ordering::SeqCst);
        if self.phase() == Phase::Running {
            self.set_phase(Phase::Pausing);
        }
    }

    /// Withdraw a pause request (resume if paused).
    pub fn resume(&self) {
        self.pause.store(false, Ordering::SeqCst);
        if self.phase() == Phase::Pausing {
            self.set_phase(Phase::Running);
        }
    }

    /// "Cancel print?" is asked (from the panel).
    pub fn cancel_prompt(&self) -> bool {
        self.cancel_prompt.load(Ordering::SeqCst)
    }

    /// Withdraw the question (the app's "Keep printing").
    pub fn dismiss_cancel_prompt(&self) {
        self.cancel_prompt.store(false, Ordering::SeqCst);
    }

    /// A front-panel key during the job: RETURN asks "Cancel print?",
    /// ENTER then cancels, RETURN withdraws the question. Everything else
    /// is ignored. Nothing is asked once the job is canceling or has ended.
    pub fn panel_key(&self, key: Key) -> PromptChange {
        let over = self.cancel_requested() || self.phase() == Phase::Ended;
        match (key, self.cancel_prompt()) {
            _ if over => {
                self.dismiss_cancel_prompt();
                PromptChange::None
            }
            (Key::Return, false) => {
                self.cancel_prompt.store(true, Ordering::SeqCst);
                PromptChange::Asked
            }
            (Key::Return, true) => {
                self.dismiss_cancel_prompt();
                PromptChange::Dismissed
            }
            (Key::Enter, true) => {
                self.cancel();
                PromptChange::Canceled
            }
            _ => PromptChange::None,
        }
    }

    pub fn cancel_requested(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    pub fn pause_requested(&self) -> bool {
        self.pause.load(Ordering::SeqCst)
    }

    pub fn phase(&self) -> Phase {
        Phase::from_u8(self.phase.load(Ordering::SeqCst))
    }

    /// Driver side: report the phase. A requested cancel always shows as
    /// "Canceling…" until the job has ended.
    pub fn set_phase(&self, p: Phase) {
        let p = if self.cancel_requested() && p != Phase::Ended {
            Phase::Canceling
        } else {
            p
        };
        self.phase.store(p as u8, Ordering::SeqCst);
    }

    /// Clean the head at the next safe point: after a pass whose feed is
    /// written, with the carriage on the home side (CAPTURE012 §4.2).
    pub fn request_clean(&self) {
        self.clean.store(true, Ordering::SeqCst);
    }

    pub fn clean_requested(&self) -> bool {
        self.clean.load(Ordering::SeqCst)
    }

    /// Driver side: the requested clean is being done.
    pub fn take_clean_request(&self) -> bool {
        self.clean.swap(false, Ordering::SeqCst)
    }

    /// Clean during long prints: once `n` passes were printed since the
    /// last clean (`None` or 0 = off).
    pub fn set_clean_interval(&self, n: Option<u32>) {
        if let Ok(mut g) = self.clean_interval.lock() {
            *g = n.filter(|&n| n > 0);
        }
    }

    pub fn clean_interval(&self) -> Option<u32> {
        self.clean_interval.lock().map(|g| *g).unwrap_or(None)
    }

    /// Seed the counter of passes since the last clean (from the app's
    /// saved value, before the job).
    pub fn set_passes_since_clean(&self, n: u32) {
        self.passes_since_clean.store(n, Ordering::SeqCst);
    }

    /// Passes printed since the last completed head clean.
    pub fn passes_since_clean(&self) -> u32 {
        self.passes_since_clean.load(Ordering::SeqCst)
    }

    /// Driver side: one more pass printed.
    pub fn count_pass(&self) {
        self.passes_since_clean.fetch_add(1, Ordering::SeqCst);
    }

    /// Driver side: a head clean completed.
    pub fn reset_passes_since_clean(&self) {
        self.passes_since_clean.store(0, Ordering::SeqCst);
    }

    /// The pass counter reached the interval.
    pub fn clean_due(&self) -> bool {
        self.clean_interval()
            .is_some_and(|n| self.passes_since_clean() >= n)
    }

    /// How long a pause may leave the head uncapped (`None` = never park;
    /// only for tests).
    pub fn park_after(&self) -> Option<Duration> {
        self.park_after
            .lock()
            .map(|g| *g)
            .unwrap_or(Some(PARK_AFTER))
    }

    pub fn set_park_after(&self, d: Option<Duration>) {
        if let Ok(mut g) = self.park_after.lock() {
            *g = d;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_and_phases() {
        let c = JobControl::new();
        assert_eq!(c.phase(), Phase::Running);
        c.pause();
        assert!(c.pause_requested());
        assert_eq!(c.phase(), Phase::Pausing);
        c.resume();
        assert_eq!(c.phase(), Phase::Running);
        c.pause();
        c.set_phase(Phase::Paused);
        assert!(c.phase().is_paused());
        c.cancel();
        assert_eq!(c.phase(), Phase::Canceling);
        // The driver cannot report anything but Canceling until the end.
        c.set_phase(Phase::Running);
        assert_eq!(c.phase(), Phase::Canceling);
        c.set_phase(Phase::Ended);
        assert_eq!(c.phase(), Phase::Ended);
        assert_eq!(c.park_after(), Some(PARK_AFTER));
    }

    #[test]
    fn panel_return_asks_and_enter_cancels() {
        let c = JobControl::new();
        // Arrows and a bare ENTER do nothing.
        for k in [Key::Enter, Key::Left, Key::Right, Key::Up, Key::Down] {
            assert_eq!(c.panel_key(k), PromptChange::None);
        }
        assert!(!c.cancel_prompt());
        assert_eq!(c.panel_key(Key::Return), PromptChange::Asked);
        assert!(c.cancel_prompt() && !c.cancel_requested());
        // Arrows while asked: still asked.
        assert_eq!(c.panel_key(Key::Down), PromptChange::None);
        assert_eq!(c.panel_key(Key::Return), PromptChange::Dismissed);
        assert!(!c.cancel_prompt() && !c.cancel_requested());
        assert_eq!(c.panel_key(Key::Return), PromptChange::Asked);
        assert_eq!(c.panel_key(Key::Enter), PromptChange::Canceled);
        assert!(c.cancel_requested() && !c.cancel_prompt());
        assert_eq!(c.phase(), Phase::Canceling);
        // Canceling: nothing more is asked.
        assert_eq!(c.panel_key(Key::Return), PromptChange::None);
        assert!(!c.cancel_prompt());
        // The app withdraws the question.
        let c = JobControl::new();
        c.panel_key(Key::Return);
        c.dismiss_cancel_prompt();
        assert!(!c.cancel_prompt());
    }
}
