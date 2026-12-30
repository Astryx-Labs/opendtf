//! The few Windows system calls OpenDTF needs, behind a safe API.
//!
//! The app forbids `unsafe` code; the calls into Windows live here instead,
//! each one small and documented. On other systems every function is a
//! harmless no-op, so callers need no `cfg`.

#![deny(unsafe_op_in_unsafe_fn)]

pub mod device;
pub mod driver;
pub mod install;
pub mod print;
pub mod process;
pub mod setup;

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

/// "Windows 10.0.26300.10251": the version as `ver` writes it, read from
/// the registry (`HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion`:
/// `CurrentMajorVersionNumber`, `CurrentMinorVersionNumber`,
/// `CurrentBuildNumber`, `UBR`) with `RegGetValueW`, so no shell is started.
/// `None` elsewhere or when the values are missing.
pub fn windows_version() -> Option<String> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Registry::{
            HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
        };
        let key: Vec<u16> = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\0"
            .encode_utf16()
            .collect();
        let dword = |name: &str| -> Option<u32> {
            let n: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
            let mut v = 0u32;
            let mut size = 4u32;
            // SAFETY: both names are NUL-terminated and outlive the call;
            // `v` holds the 4 bytes passed as the size.
            let r = unsafe {
                RegGetValueW(
                    HKEY_LOCAL_MACHINE,
                    key.as_ptr(),
                    n.as_ptr(),
                    RRF_RT_REG_DWORD,
                    std::ptr::null_mut(),
                    (&mut v as *mut u32).cast(),
                    &mut size,
                )
            };
            (r == 0).then_some(v)
        };
        let text = |name: &str| -> Option<String> {
            let n: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
            let mut buf = [0u16; 64];
            let mut size = (buf.len() * 2) as u32;
            // SAFETY: as above; `buf` holds `size` bytes.
            let r = unsafe {
                RegGetValueW(
                    HKEY_LOCAL_MACHINE,
                    key.as_ptr(),
                    n.as_ptr(),
                    RRF_RT_REG_SZ,
                    std::ptr::null_mut(),
                    buf.as_mut_ptr().cast(),
                    &mut size,
                )
            };
            if r != 0 {
                return None;
            }
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            Some(String::from_utf16_lossy(&buf[..end]))
        };
        version_text(
            dword("CurrentMajorVersionNumber")?,
            dword("CurrentMinorVersionNumber")?,
            &text("CurrentBuildNumber")?,
            dword("UBR"),
        )
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// "Windows 10.0.26300.10251" from its parts (`None` for a build that isn't
/// a number).
pub fn version_text(major: u32, minor: u32, build: &str, ubr: Option<u32>) -> Option<String> {
    let build: u32 = build.trim().parse().ok()?;
    Some(match ubr {
        Some(u) => format!("Windows {major}.{minor}.{build}.{u}"),
        None => format!("Windows {major}.{minor}.{build}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_windows_version_reads_like_ver() {
        assert_eq!(
            version_text(10, 0, "26300", Some(10251)).as_deref(),
            Some("Windows 10.0.26300.10251")
        );
        assert_eq!(
            version_text(10, 0, " 19045 ", None).as_deref(),
            Some("Windows 10.0.19045")
        );
        assert_eq!(version_text(10, 0, "x", Some(1)), None);
        let v = windows_version();
        if cfg!(windows) {
            assert!(v.is_some_and(|v| v.starts_with("Windows 10.0.")));
        } else {
            assert_eq!(v, None);
        }
    }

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
