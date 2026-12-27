//! Which driver Windows has bound to a USB device, read with SetupAPI (no
//! administrator rights, no PowerShell).
//!
//! The calls: `SetupDiGetClassDevsW` (present devices of every class on the
//! `USB` enumerator), `SetupDiEnumDeviceInfo` for each, its instance id from
//! `SetupDiGetDeviceInstanceIdW` (`USB\VID_04B4&PID_00F1\…`), and for the
//! first match its service (`SetupDiGetDeviceRegistryPropertyW`,
//! `SPDRP_SERVICE`: `WinUSB`, `CYUSB3`, …), then
//! `SetupDiDestroyDeviceInfoList`.
//!
//! Elsewhere it fails with "not available".

use std::io;

/// The driver bound to a device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UsbDriver {
    /// No such device is plugged in.
    Absent,
    /// Plugged in, with no driver (service) bound.
    NoService,
    /// Plugged in, bound to this service (as Windows names it).
    Service(String),
}

/// The instance-id prefix of a USB device, as Windows writes it
/// (`USB\VID_04B4&PID_00F1`).
pub fn instance_prefix(vid: u16, pid: u16) -> String {
    format!("USB\\VID_{vid:04X}&PID_{pid:04X}")
}

/// Whether an instance id belongs to the device (case does not matter; the
/// prefix must end at a `\` or `&`, so `PID_00F1` doesn't match `PID_00F10`).
pub fn matches(instance_id: &str, vid: u16, pid: u16) -> bool {
    let p = instance_prefix(vid, pid);
    let id = instance_id.as_bytes();
    id.len() >= p.len()
        && id[..p.len()].eq_ignore_ascii_case(p.as_bytes())
        && matches!(id.get(p.len()), None | Some(b'\\') | Some(b'&'))
}

/// The service text read from the registry property: up to the first NUL,
/// trimmed (an empty one is no service).
pub fn service_from_wide(buf: &[u16]) -> Option<String> {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let s = String::from_utf16_lossy(&buf[..end]).trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// The driver bound to the first present USB device `vid:pid`.
pub fn usb_driver(vid: u16, pid: u16) -> io::Result<UsbDriver> {
    #[cfg(windows)]
    {
        imp::usb_driver(vid, pid)
    }
    #[cfg(not(windows))]
    {
        let _ = (vid, pid);
        Err(io::Error::new(io::ErrorKind::Unsupported, "not available"))
    }
}

#[cfg(windows)]
mod imp {
    use super::{UsbDriver, matches, service_from_wide};
    use std::io;
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        DIGCF_ALLCLASSES, DIGCF_PRESENT, HDEVINFO, SP_DEVINFO_DATA, SPDRP_SERVICE,
        SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW,
        SetupDiGetDeviceInstanceIdW, SetupDiGetDeviceRegistryPropertyW,
    };
    use windows_sys::Win32::Foundation::{
        ERROR_INSUFFICIENT_BUFFER, ERROR_INVALID_DATA, ERROR_NO_MORE_ITEMS, GetLastError,
        INVALID_HANDLE_VALUE,
    };

    /// The device list, destroyed on drop.
    struct List(HDEVINFO);

    impl Drop for List {
        fn drop(&mut self) {
            // SAFETY: `self.0` is a valid list from SetupDiGetClassDevsW,
            // destroyed once here.
            unsafe { SetupDiDestroyDeviceInfoList(self.0) };
        }
    }

    fn err(what: &str) -> io::Error {
        let e = io::Error::last_os_error();
        io::Error::new(e.kind(), format!("{what}: {e}"))
    }

    pub fn usb_driver(vid: u16, pid: u16) -> io::Result<UsbDriver> {
        let usb: Vec<u16> = "USB\0".encode_utf16().collect();
        // SAFETY: `usb` is a NUL-terminated UTF-16 string that outlives the
        // call; a null class GUID with DIGCF_ALLCLASSES and a null window
        // are allowed.
        let h = unsafe {
            SetupDiGetClassDevsW(
                std::ptr::null(),
                usb.as_ptr(),
                std::ptr::null_mut(),
                DIGCF_PRESENT | DIGCF_ALLCLASSES,
            )
        };
        if h == INVALID_HANDLE_VALUE as HDEVINFO {
            return Err(err("SetupDiGetClassDevsW"));
        }
        let list = List(h);
        for index in 0.. {
            let mut info = SP_DEVINFO_DATA {
                cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
                ..Default::default()
            };
            // SAFETY: `info` is writable with its cbSize set, as required.
            if unsafe { SetupDiEnumDeviceInfo(list.0, index, &mut info) } == 0 {
                // SAFETY: reads this thread's last error; no memory involved.
                if unsafe { GetLastError() } == ERROR_NO_MORE_ITEMS {
                    break;
                }
                return Err(err("SetupDiEnumDeviceInfo"));
            }
            let mut id = [0u16; 512];
            let mut need = 0u32;
            // SAFETY: `id` holds `id.len()` UTF-16 units for the instance id;
            // `info` came from SetupDiEnumDeviceInfo on this list.
            let ok = unsafe {
                SetupDiGetDeviceInstanceIdW(
                    list.0,
                    &info,
                    id.as_mut_ptr(),
                    id.len() as u32,
                    &mut need,
                )
            };
            if ok == 0 {
                continue; // an id longer than any USB id: not ours
            }
            let end = id.iter().position(|&c| c == 0).unwrap_or(id.len());
            if !matches(&String::from_utf16_lossy(&id[..end]), vid, pid) {
                continue;
            }
            return service(&list, &info);
        }
        Ok(UsbDriver::Absent)
    }

    fn service(list: &List, info: &SP_DEVINFO_DATA) -> io::Result<UsbDriver> {
        let mut buf = vec![0u16; 64];
        loop {
            let mut kind = 0u32;
            let mut need = 0u32;
            // SAFETY: `buf` is writable for `buf.len() * 2` bytes (the size
            // passed); `info` belongs to `list`.
            let ok = unsafe {
                SetupDiGetDeviceRegistryPropertyW(
                    list.0,
                    info,
                    SPDRP_SERVICE,
                    &mut kind,
                    buf.as_mut_ptr().cast(),
                    (buf.len() * 2) as u32,
                    &mut need,
                )
            };
            if ok != 0 {
                return Ok(service_from_wide(&buf).map_or(UsbDriver::NoService, UsbDriver::Service));
            }
            // SAFETY: reads this thread's last error; no memory involved.
            match unsafe { GetLastError() } {
                // No service value at all: no driver bound.
                ERROR_INVALID_DATA => return Ok(UsbDriver::NoService),
                ERROR_INSUFFICIENT_BUFFER if (need as usize) / 2 + 1 > buf.len() => {
                    buf = vec![0u16; need as usize / 2 + 1];
                }
                _ => return Err(err("SetupDiGetDeviceRegistryPropertyW")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instance_ids_match_the_device_only() {
        assert_eq!(instance_prefix(0x04B4, 0x00F1), "USB\\VID_04B4&PID_00F1");
        assert!(matches(
            "USB\\VID_04B4&PID_00F1\\5&2C1B&0&3",
            0x04B4,
            0x00F1
        ));
        assert!(matches("usb\\vid_04b4&pid_00f1\\abc", 0x04B4, 0x00F1));
        assert!(matches("USB\\VID_04B4&PID_00F1&MI_00\\x", 0x04B4, 0x00F1));
        assert!(matches("USB\\VID_04B4&PID_00F1", 0x04B4, 0x00F1));
        assert!(!matches("USB\\VID_04B4&PID_00F10\\x", 0x04B4, 0x00F1));
        assert!(!matches("USB\\VID_04B4&PID_00F2\\x", 0x04B4, 0x00F1));
        assert!(!matches("HID\\VID_04B4&PID_00F1\\x", 0x04B4, 0x00F1));
        assert!(!matches("USB\\VID_04B4", 0x04B4, 0x00F1));
    }

    #[test]
    fn service_text_stops_at_the_nul() {
        let w = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        assert_eq!(
            service_from_wide(&w("WinUSB\0\0junk")),
            Some("WinUSB".into())
        );
        assert_eq!(service_from_wide(&w("CYUSB3")), Some("CYUSB3".into()));
        assert_eq!(service_from_wide(&w("\0")), None);
        assert_eq!(service_from_wide(&w("  \0")), None);
        assert_eq!(service_from_wide(&[]), None);
    }

    /// The real query (Windows CI has no printer: absent, but Ok).
    #[cfg(windows)]
    #[test]
    fn the_real_query_answers() {
        let r = usb_driver(0x04B4, 0x00F1);
        assert!(r.is_ok(), "{r:?}");
    }

    #[cfg(not(windows))]
    #[test]
    fn elsewhere_it_is_not_available() {
        assert!(usb_driver(0x04B4, 0x00F1).is_err());
    }
}
