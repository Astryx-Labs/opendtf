//! The cap and wiper station's fault latch.
//!
//! A station that doesn't move as commanded (a tray-up that runs its steps
//! but never leaves the bottom sensor, a down-to-sensor that the sensor
//! stops far too early, a cap that never rises) is stopped after that one
//! move: every later station move (maintenance, the start-up, a job's
//! uncap and cap) is refused until the user asks to try it again. The
//! latch lives for the app's session, so a power cycle of the printer
//! doesn't clear it (a field report, 2027-01-01: every clean and start-up drove a
//! broken station again).

use std::sync::Mutex;

/// What the user reads when the station fails.
pub const MESSAGE: &str = "The cleaning station didn't move as expected. Check the capping \
station for ink, debris or a jam, and that it moves freely. If the motor makes noise but the \
station doesn't move, contact your reseller.";

#[cfg(not(test))]
static FAULT: Mutex<Option<String>> = Mutex::new(None);

// This crate's own tests run in parallel: each keeps its own latch.
#[cfg(test)]
thread_local! {
    static FAULT: Mutex<Option<String>> = const { Mutex::new(None) };
}

fn with<T>(f: impl FnOnce(&mut Option<String>) -> T) -> Option<T> {
    #[cfg(not(test))]
    {
        FAULT.lock().ok().map(|mut g| f(&mut g))
    }
    #[cfg(test)]
    {
        FAULT.with(|m| m.lock().ok().map(|mut g| f(&mut g)))
    }
}

/// The latched fault: what failed (`None`: the station may move).
pub fn fault() -> Option<String> {
    with(|f| f.clone()).flatten()
}

/// Latch a fault: `what` is the failed move and its readings (for the log).
pub fn set_fault(what: impl Into<String>) {
    let what = what.into();
    with(|f| {
        f.get_or_insert(what);
    });
}

/// The user's deliberate retry ("Try the cleaning station again"): the
/// next station move runs once more (and latches again if it fails).
pub fn clear_fault() {
    with(|f| *f = None);
}

/// The refusal text while latched, if latched.
pub fn refusal() -> Option<String> {
    fault().map(|what| format!("{MESSAGE} (station stopped after: {what})"))
}

/// A down-to-sensor from `from` steps up that ends in `ms` is plausible
/// (the vendor's take ≈ 0.4 ms a step, CAPTURE006: 1.34 s from 3350); one
/// far quicker means the sensor tripped before the bottom.
pub fn down_plausible(from: u32, ms: u64) -> bool {
    from < 1_000 || ms >= u64::from(from) * 16 / 100
}
