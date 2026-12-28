//! The few Windows system calls OpenDTF needs, behind a safe API.
//!
//! The app forbids `unsafe` code; the calls into Windows live here instead,
//! each one small and documented. On other systems every function is a
//! harmless no-op, so callers need no `cfg`.

#![deny(unsafe_op_in_unsafe_fn)]

pub mod device;
pub mod driver;
pub mod print;
pub mod process;

use std::sync::mpsc;
use std::thread::JoinHandle;

/// Keeps the computer from sleeping (the screen may still turn off) while
/// held. Windows: a thread holds `SetThreadExecutionState(ES_CONTINUOUS |
/// ES_SYSTEM_REQUIRED)` and clears it when this is dropped; if OpenDTF ends
/// without dropping it, Windows clears it with the thread. Elsewhere it does
/// nothing (`hold` returns `None`).
pub struct StayAwake {
    stop: Option<mpsc::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl StayAwake {
    /// Start holding the computer awake. `None` if this system has no such
    /// call here or Windows refused it.
    pub fn hold() -> Option<StayAwake> {
        #[cfg(windows)]
        {
            let (stop, rx) = mpsc::channel::<()>();
            let (ok_tx, ok_rx) = mpsc::channel::<bool>();
            let thread = std::thread::Builder::new()
                .name("opendtf-stay-awake".into())
                .spawn(move || {
                    use windows_sys::Win32::System::Power::{
                        ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
                    };
                    // SAFETY: takes flags by value and touches no memory of
                    // ours; it only changes this thread's power request.
                    let prev =
                        unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
                    let _ = ok_tx.send(prev != 0);
                    if prev == 0 {
                        return;
                    }
                    // Hold until told to stop (or the sender is dropped).
                    let _ = rx.recv();
                    // SAFETY: as above; ES_CONTINUOUS alone clears the request.
                    unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
                })
                .ok()?;
            if ok_rx.recv().unwrap_or(false) {
                return Some(StayAwake {
                    stop: Some(stop),
                    thread: Some(thread),
                });
            }
            let _ = thread.join();
            None
        }
        #[cfg(not(windows))]
        {
            None
        }
    }
}

impl Drop for StayAwake {
    fn drop(&mut self) {
        if let Some(s) = self.stop.take() {
            let _ = s.send(());
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Whether the computer runs on battery power: `Some(true)` on battery,
/// `Some(false)` on mains power or with no battery, `None` when Windows
/// doesn't know or on other systems.
pub fn on_battery() -> Option<bool> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
        let mut st = SYSTEM_POWER_STATUS::default();
        // SAFETY: `st` is a valid, writable SYSTEM_POWER_STATUS that outlives
        // the call; Windows fills it in and keeps no pointer to it.
        let ok = unsafe { GetSystemPowerStatus(&mut st) };
        if ok == 0 {
            return None;
        }
        // ACLineStatus: 0 offline (battery), 1 online, 255 unknown.
        match st.ACLineStatus {
            0 => Some(true),
            1 => Some(false),
            _ => None,
        }
    }
    #[cfg(not(windows))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holding_and_releasing_never_hangs() {
        // On Windows this really holds the request; elsewhere it's None.
        let a = StayAwake::hold();
        if cfg!(windows) {
            assert!(a.is_some(), "Windows accepted the request");
        } else {
            assert!(a.is_none());
        }
        drop(a);
        // A second hold after release works too.
        drop(StayAwake::hold());
    }

    #[test]
    fn the_power_source_reads_without_panicking() {
        let v = on_battery();
        if !cfg!(windows) {
            assert_eq!(v, None);
        }
    }
}
