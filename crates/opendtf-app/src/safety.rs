//! What happens to the printer when the app itself fails.
//!
//! - A panic on the UI thread while a job runs: the panic hook asks the job
//!   to stop (the driver's own safe abort: return home, cap, pump off) and
//!   waits for it, at most [`ABORT_WAIT`], before the app goes down.
//! - A panic on the print worker: the worker catches it, opens the printer
//!   again if it must and runs the ordinary home-and-cap
//!   ([`recover_on`]), then reports.
//! - Panics that are caught on purpose ([`catching`]: a damaged file being
//!   imported, the worker's own guard) never stop a job.

use std::cell::Cell;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use opendtf_usb::control::{JobControl, Phase};

/// The longest the panic hook waits for a job to stop safely.
pub const ABORT_WAIT: Duration = Duration::from_secs(10);

thread_local! {
    /// `catching` calls running on this thread.
    static CATCHING: Cell<u32> = const { Cell::new(0) };
}

/// Run `f`, turning a panic into `Err` (the message), without the panic
/// hook stopping a running job.
pub fn catching<R>(f: impl FnOnce() -> R) -> Result<R, String> {
    CATCHING.with(|c| c.set(c.get() + 1));
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    CATCHING.with(|c| c.set(c.get().saturating_sub(1)));
    r.map_err(|p| panic_message(p.as_ref()))
}

/// The text of a panic payload.
pub fn panic_message(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown error".into())
}

/// The jobs on the print worker (pause/cancel handles), for the panic hook.
static JOBS: Mutex<Vec<Weak<JobControl>>> = Mutex::new(Vec::new());

/// A job started on the print worker.
pub fn register(ctl: &Arc<JobControl>) {
    let mut v = JOBS.lock().unwrap_or_else(|e| e.into_inner());
    v.retain(|w| w.strong_count() > 0);
    v.push(Arc::downgrade(ctl));
}

/// Ask each job that hasn't ended to stop, and wait (at most `wait`) until
/// they all have. True when they did.
pub fn abort_jobs(jobs: &[Arc<JobControl>], wait: Duration) -> bool {
    let running = |c: &Arc<JobControl>| c.phase() != Phase::Ended;
    for c in jobs.iter().filter(|c| running(c)) {
        c.cancel();
    }
    let t = Instant::now();
    while jobs.iter().any(running) {
        if t.elapsed() >= wait {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

/// [`abort_jobs`] on every job the print worker runs.
pub fn abort_all(wait: Duration) -> bool {
    let jobs: Vec<Arc<JobControl>> = JOBS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter_map(Weak::upgrade)
        .collect();
    abort_jobs(&jobs, wait)
}

/// Install the app's panic hook (after the default report): a panic on the
/// UI thread that nothing catches stops the running job safely first.
pub fn install_panic_hook() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        prev(info);
        let caught = CATCHING.with(|c| c.get()) > 0;
        let ui = std::thread::current().name() == Some("main");
        if ui && !caught {
            eprintln!("OpenDTF: stopping the print job safely before exiting…");
            if !abort_all(ABORT_WAIT) {
                eprintln!(
                    "OpenDTF: the print job didn't stop within {} s. Switch the printer off.",
                    ABORT_WAIT.as_secs()
                );
            }
        }
    }));
}

/// After the print worker panicked: the carriage home and capped, pump off,
/// with the ordinary manual home-and-cap (its position and travel checks).
/// A motor still finishing a move is waited for, up to ≈ 10 s.
pub fn recover_on(
    printer: &mut opendtf_usb::printer::Printer,
    log: &mut dyn FnMut(&str),
) -> Result<i32, String> {
    let t = printer.now();
    loop {
        match printer.home_and_cap(log) {
            Ok(at) => return Ok(at),
            Err(e) => {
                let e = e.to_string();
                if !e.contains("busy") || printer.now() - t >= ABORT_WAIT {
                    let _ = printer.pump_off();
                    return Err(e);
                }
                printer.sleep(Duration::from_millis(250));
            }
        }
    }
}

/// The worker's report after a panic, with how the recovery went.
pub fn crash_report(msg: &str, recovered: Result<(), String>) -> String {
    match recovered {
        Ok(()) => format!(
            "The print worker crashed ({msg}). The carriage was returned home and capped, and \
             the pump is off. Check the film before printing again."
        ),
        Err(e) => format!(
            "The print worker crashed ({msg}) and the head couldn't be capped ({e}). Switch \
             the printer off."
        ),
    }
}

/// Shared between the worker and its log after a panic (a poisoned lock
/// still holds the progress).
pub fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
