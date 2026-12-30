//! Installing a USB device's driver, for OpenDTF's printer driver switch
//! (needs administrator rights; OpenDTF runs it in its elevated helper).
//!
//! OpenDTF's driver is Windows' own WinUSB: the in-box, Microsoft-signed
//! `winusb.inf` ("WinUsb Device", hardware id `USB\MS_COMP_WINUSB`). It
//! matches no printer by id, so it is picked the way Device Manager's "Let me
//! pick" does, for one device instance at a time:
//!
//! 1. `SetupDiCreateDeviceInfoList` and `SetupDiOpenDeviceInfoW` open the
//!    instance (`USB\VID_04B4&PID_00F1\…`).
//! 2. `SetupDiSetDeviceInstallParamsW` with `DI_ENUMSINGLEINF`,
//!    `DI_FLAGSEX_ALLOWEXCLUDEDDRVS` and `DriverPath` =
//!    `%SystemRoot%\INF\winusb.inf`, then `SetupDiBuildDriverInfoList
//!    (SPDIT_CLASSDRIVER)` lists that INF's drivers only;
//!    `SetupDiEnumDriverInfoW` and `SetupDiGetDriverInfoDetailW` find the
//!    `USB\MS_COMP_WINUSB` one ([`pick_winusb`]).
//! 3. A class driver list only holds drivers of the device's own setup class.
//!    A device on another class's driver (the Lancelot driver's class is
//!    "USB") gets none: then its class is set to WinUSB's ("USBDevice",
//!    `SetupDiSetDeviceRegistryPropertyW(SPDRP_CLASSGUID)`), the list is built
//!    again, and the old class is put back if the install fails.
//! 4. `DiInstallDevice(DIIDFLAG_NOFINISHINSTALLUI)` installs the driver on
//!    that instance; if it refuses, `SetupDiSetSelectedDriverW` and
//!    `SetupDiCallClassInstaller(DIF_INSTALLDEVICE)`.
//!
//! nusb opens a whole (non-composite) WinUSB device through
//! `GUID_DEVINTERFACE_USB_DEVICE`, which the USB hub driver registers for
//! every device, so no `DeviceInterfaceGUIDs` value is written.
//!
//! Back to the Lancelot driver: `SetupDiBuildDriverInfoList
//! (SPDIT_COMPATDRIVER)` lists the driver store's drivers for the instance,
//! [`pick_lancelot`] finds the Cypress one (original INF name `cyusb3.inf`,
//! read with `SetupGetInfInformationW` and
//! `SetupQueryInfOriginalFileInformationW`), and it is installed as above.
//! `SetupDiCallClassInstaller(DIF_REMOVE)` removes an instance (Windows sets
//! it up afresh when it comes back) and `CM_Reenumerate_DevNode` on the root
//! asks Windows to look for devices. Old OpenDTF driver packages
//! (`opendtf_printer.inf`, made by libwdi) are deleted with
//! `SetupUninstallOEMInfW(SUOI_FORCEDELETE)`.
//!
//! [`run_elevated`] starts a program with administrator rights
//! (`ShellExecuteExW`, verb `runas`: Windows asks the user) and waits for its
//! exit code; [`message`] shows a message box (`MessageBoxW`).
//!
//! The choices ([`pick_winusb`], [`pick_lancelot`]) and the command line
//! ([`command_line`]) are plain Rust, tested everywhere. Elsewhere every call
//! fails with "not available".

use std::io;
use std::path::Path;

/// WinUSB's setup class ("Universal Serial Bus devices", `USBDevice`).
pub const USBDEVICE_CLASS: &str = "{88BAE032-5A81-49F0-BC3D-A4FF138216D6}";

/// The in-box WinUSB driver's hardware id.
pub const WINUSB_HARDWARE_ID: &str = "USB\\MS_COMP_WINUSB";

/// One USB device instance (one per USB port the device was plugged into).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instance {
    /// `USB\VID_04B4&PID_00F1\…`
    pub id: String,
    /// Plugged in now.
    pub present: bool,
    /// The bound driver's service (`WinUSB`, `CYUSB3`), `None` without one.
    pub service: Option<String>,
    /// Its setup class GUID (`{…}`), empty when it has none.
    pub class: String,
    /// Where it is plugged in, as Windows words it (`Port_#0007.Hub_#0001`).
    pub location_info: String,
    /// Its first location path (`PCIROOT(0)#PCI(1400)#USBROOT(0)#USB(7)`):
    /// the port's identity across replugs and restarts.
    pub location_path: String,
    /// The bound driver's INF by its original name (`cyusb3.inf`,
    /// `winusb.inf`), empty without one.
    pub driver_inf: String,
}

/// A driver Windows can install on a device.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Node {
    pub description: String,
    pub manufacturer: String,
    pub provider: String,
    /// The INF it comes from (`C:\Windows\INF\winusb.inf`, `…\oem12.inf`).
    pub inf: String,
    /// The INF's name before Windows copied it to the store (`cyusb3.inf`).
    pub original_inf: String,
    pub section: String,
    /// The hardware id it matches by.
    pub hardware_id: String,
    pub version: u64,
}

impl Node {
    /// For the log: `"WinUsb Device" (Microsoft, winusb.inf)`.
    pub fn describe(&self) -> String {
        let file = |p: &str| p.rsplit(['\\', '/']).next().unwrap_or(p).to_string();
        let inf = if self.original_inf.is_empty()
            || file(&self.inf).eq_ignore_ascii_case(&self.original_inf)
        {
            file(&self.inf)
        } else {
            format!("{} = {}", file(&self.inf), self.original_inf)
        };
        format!("\"{}\" ({}, {inf})", self.description, self.provider)
    }
}

fn file_is(path: &str, name: &str) -> bool {
    path.rsplit(['\\', '/'])
        .next()
        .is_some_and(|f| f.eq_ignore_ascii_case(name))
}

/// The in-box WinUSB driver among `nodes`: from `winusb.inf`, by its
/// hardware id (the description is translated on other Windows languages),
/// else by the English description.
pub fn pick_winusb(nodes: &[Node]) -> Option<usize> {
    let from_inf = |n: &Node| file_is(&n.inf, "winusb.inf");
    nodes
        .iter()
        .position(|n| from_inf(n) && n.hardware_id.eq_ignore_ascii_case(WINUSB_HARDWARE_ID))
        .or_else(|| {
            nodes
                .iter()
                .position(|n| from_inf(n) && n.description.eq_ignore_ascii_case("WinUsb Device"))
        })
}

/// The Lancelot (Cypress CyUSB3) driver among the store's `nodes`: its INF
/// was `cyusb3.inf` (any `cyusb…`), else a Cypress driver; never WinUSB or
/// OpenDTF's own package. The newest version wins.
pub fn pick_lancelot(nodes: &[Node]) -> Option<usize> {
    let ours = |n: &Node| {
        file_is(&n.inf, "winusb.inf")
            || n.original_inf.eq_ignore_ascii_case("winusb.inf")
            || n.original_inf.eq_ignore_ascii_case("opendtf_printer.inf")
    };
    let by_name = |n: &Node| n.original_inf.to_ascii_lowercase().starts_with("cyusb");
    let cypress = |n: &Node| {
        [&n.provider, &n.manufacturer, &n.description]
            .iter()
            .any(|s| s.to_ascii_lowercase().contains("cypress"))
    };
    let best = |f: &dyn Fn(&Node) -> bool| {
        nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| !ours(n) && f(n))
            .max_by_key(|(_, n)| n.version)
            .map(|(i, _)| i)
    };
    best(&by_name).or_else(|| best(&cypress))
}

/// One argument quoted for a Windows command line (the rules
/// `CommandLineToArgvW` and the Rust runtime read it back with).
pub fn quote_arg(a: &str) -> String {
    if !a.is_empty() && !a.contains([' ', '\t', '\n', '"']) {
        return a.to_string();
    }
    let mut out = String::from("\"");
    let mut slashes = 0usize;
    for c in a.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(slashes * 2 + 1));
                out.push('"');
                slashes = 0;
            }
            _ => {
                out.push_str(&"\\".repeat(slashes));
                out.push(c);
                slashes = 0;
            }
        }
    }
    out.push_str(&"\\".repeat(slashes * 2));
    out.push('"');
    out
}

/// The arguments as one command line.
pub fn command_line(args: &[String]) -> String {
    args.iter()
        .map(|a| quote_arg(a))
        .collect::<Vec<_>>()
        .join(" ")
}

/// A GUID as Windows writes it: `{88BAE032-5A81-49F0-BC3D-A4FF138216D6}`.
pub fn guid_text(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> String {
    format!(
        "{{{d1:08X}-{d2:04X}-{d3:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
        d4[0], d4[1], d4[2], d4[3], d4[4], d4[5], d4[6], d4[7]
    )
}

/// How [`bind_inbox_winusb`] went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bound {
    /// The driver installed.
    pub node: Node,
    /// Windows wants a restart to finish.
    pub reboot: bool,
    /// The steps, for the log ("class list", "class USB → USBDevice", …).
    pub steps: Vec<String>,
}

#[cfg(not(windows))]
fn unavailable() -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, "not available")
}

/// Every instance of USB device `vid:pid` Windows knows, plugged in or not.
pub fn instances(vid: u16, pid: u16) -> io::Result<Vec<Instance>> {
    #[cfg(windows)]
    {
        imp::instances(vid, pid)
    }
    #[cfg(not(windows))]
    {
        let _ = (vid, pid);
        Err(unavailable())
    }
}

/// CI: [`instances`] of any enumerator (a test device made with devgen is
/// `ROOT\…` or `SWD\…`), matched by its first hardware id.
pub fn instances_by_hardware_id(vid: u16, pid: u16) -> io::Result<Vec<Instance>> {
    #[cfg(windows)]
    {
        imp::instances_with(vid, pid, true)
    }
    #[cfg(not(windows))]
    {
        let _ = (vid, pid);
        Err(unavailable())
    }
}

/// Install Windows' own WinUSB driver on one instance (see the module notes).
pub fn bind_inbox_winusb(id: &str) -> io::Result<Bound> {
    #[cfg(windows)]
    {
        imp::bind_inbox_winusb(id)
    }
    #[cfg(not(windows))]
    {
        let _ = id;
        Err(unavailable())
    }
}

/// The driver store's drivers for one instance.
pub fn store_drivers(id: &str) -> io::Result<Vec<Node>> {
    #[cfg(windows)]
    {
        imp::store_drivers(id)
    }
    #[cfg(not(windows))]
    {
        let _ = id;
        Err(unavailable())
    }
}

/// Install one of [`store_drivers`]' drivers on the instance. `Ok(true)`:
/// Windows wants a restart to finish.
pub fn install_store_driver(id: &str, node: &Node) -> io::Result<bool> {
    #[cfg(windows)]
    {
        imp::install_store_driver(id, node)
    }
    #[cfg(not(windows))]
    {
        let _ = (id, node);
        Err(unavailable())
    }
}

/// Remove an instance: Windows sets the device up afresh (with the best
/// driver it has) when it comes back.
pub fn remove_instance(id: &str) -> io::Result<()> {
    #[cfg(windows)]
    {
        imp::remove_instance(id)
    }
    #[cfg(not(windows))]
    {
        let _ = id;
        Err(unavailable())
    }
}

/// Ask Windows to look for devices again (as Device Manager's "Scan for
/// hardware changes"), and wait for it.
pub fn rescan() -> io::Result<()> {
    #[cfg(windows)]
    {
        imp::rescan()
    }
    #[cfg(not(windows))]
    {
        Err(unavailable())
    }
}

/// The driver store's third-party packages: (`oem12.inf`, original name).
pub fn oem_packages() -> io::Result<Vec<(String, String)>> {
    #[cfg(windows)]
    {
        imp::oem_packages()
    }
    #[cfg(not(windows))]
    {
        Err(unavailable())
    }
}

/// Delete a third-party package (`oem12.inf`) from the driver store, also
/// when a device uses it.
pub fn delete_package(oem: &str) -> io::Result<()> {
    #[cfg(windows)]
    {
        imp::delete_package(oem)
    }
    #[cfg(not(windows))]
    {
        let _ = oem;
        Err(unavailable())
    }
}

/// Start `exe` with administrator rights (Windows asks the user) and wait
/// for it: its exit code (`None` if Windows gave no process to wait on).
/// Declined: an error with raw code 1223 (`ERROR_CANCELLED`).
pub fn run_elevated(exe: &Path, args: &[String]) -> io::Result<Option<u32>> {
    #[cfg(windows)]
    {
        imp::run_elevated(exe, &command_line(args))
    }
    #[cfg(not(windows))]
    {
        let _ = (exe, args);
        Err(unavailable())
    }
}

/// This process runs with administrator rights (an elevated token).
/// `false` elsewhere.
pub fn is_elevated() -> bool {
    #[cfg(windows)]
    {
        imp::is_elevated()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// A message box ("OpenDTF"), information or warning. Nothing elsewhere.
pub fn message(text: &str, warn: bool) {
    #[cfg(windows)]
    imp::message(text, warn);
    #[cfg(not(windows))]
    let _ = (text, warn);
}

#[cfg(windows)]
mod imp {
    use super::{Bound, Instance, Node, USBDEVICE_CLASS, guid_text, pick_winusb};
    use std::io;
    use std::path::Path;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        CM_Get_DevNode_Status, CM_LOCATE_DEVNODE_NORMAL, CM_Locate_DevNodeW,
        CM_REENUMERATE_SYNCHRONOUS, CM_Reenumerate_DevNode, CR_SUCCESS, DI_ENUMSINGLEINF,
        DI_FLAGSEX_ALLOWEXCLUDEDDRVS, DI_NEEDREBOOT, DI_NEEDRESTART, DICS_FLAG_GLOBAL,
        DIF_INSTALLDEVICE, DIF_REMOVE, DIGCF_ALLCLASSES, DIIDFLAG_NOFINISHINSTALLUI, DIREG_DRV,
        DiInstallDevice, HDEVINFO, INFINFO_INF_NAME_IS_ABSOLUTE, SETUP_DI_DRIVER_TYPE,
        SETUP_DI_REGISTRY_PROPERTY, SP_DEVINFO_DATA, SP_DEVINSTALL_PARAMS_W, SP_DRVINFO_DATA_V2_W,
        SP_DRVINFO_DETAIL_DATA_W, SP_INF_INFORMATION, SP_ORIGINAL_FILE_INFO_W, SPDIT_CLASSDRIVER,
        SPDIT_COMPATDRIVER, SPDRP_CLASSGUID, SPDRP_HARDWAREID, SPDRP_LOCATION_INFORMATION,
        SPDRP_LOCATION_PATHS, SPDRP_SERVICE, SUOI_FORCEDELETE, SetupDiBuildDriverInfoList,
        SetupDiCallClassInstaller, SetupDiCreateDeviceInfoList, SetupDiDestroyDeviceInfoList,
        SetupDiEnumDeviceInfo, SetupDiEnumDriverInfoW, SetupDiGetClassDevsW,
        SetupDiGetDeviceInstallParamsW, SetupDiGetDeviceInstanceIdW,
        SetupDiGetDeviceRegistryPropertyW, SetupDiGetDriverInfoDetailW, SetupDiOpenDevRegKey,
        SetupDiOpenDeviceInfoW, SetupDiSetDeviceInstallParamsW, SetupDiSetDeviceRegistryPropertyW,
        SetupDiSetSelectedDriverW, SetupGetInfInformationW, SetupQueryInfOriginalFileInformationW,
        SetupUninstallOEMInfW,
    };
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_INSUFFICIENT_BUFFER, ERROR_NO_MORE_ITEMS, GetLastError,
        INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, INFINITE, WaitForSingleObject,
    };
    use windows_sys::Win32::UI::Shell::{
        SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
        ShellExecuteExW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MessageBoxW, SW_HIDE,
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    fn text(w: &[u16]) -> String {
        let end = w.iter().position(|&c| c == 0).unwrap_or(w.len());
        String::from_utf16_lossy(&w[..end])
    }

    fn err(what: &str) -> io::Error {
        let e = io::Error::last_os_error();
        io::Error::new(e.kind(), format!("{what}: {e}"))
    }

    /// A device information set (with its driver lists), destroyed on drop.
    struct Set(HDEVINFO);

    impl Drop for Set {
        fn drop(&mut self) {
            // SAFETY: `self.0` is a valid set, destroyed once here (this also
            // frees its driver lists).
            unsafe { SetupDiDestroyDeviceInfoList(self.0) };
        }
    }

    /// One instance, opened in a set of its own.
    struct Dev {
        set: Set,
        info: SP_DEVINFO_DATA,
    }

    fn open(id: &str) -> io::Result<Dev> {
        // SAFETY: a null class and window are allowed; checked below.
        let h = unsafe { SetupDiCreateDeviceInfoList(null(), null_mut()) };
        if h == INVALID_HANDLE_VALUE as HDEVINFO {
            return Err(err("SetupDiCreateDeviceInfoList"));
        }
        let set = Set(h);
        let mut info = SP_DEVINFO_DATA {
            cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
            ..Default::default()
        };
        let w = wide(id);
        // SAFETY: `w` is NUL-terminated and outlives the call; `info` is
        // writable with cbSize set.
        if unsafe { SetupDiOpenDeviceInfoW(set.0, w.as_ptr(), null_mut(), 0, &mut info) } == 0 {
            return Err(err("SetupDiOpenDeviceInfoW"));
        }
        Ok(Dev { set, info })
    }

    fn class_of(info: &SP_DEVINFO_DATA) -> String {
        let g = info.ClassGuid;
        if g.data1 == 0 && g.data2 == 0 && g.data3 == 0 && g.data4 == [0; 8] {
            return String::new();
        }
        guid_text(g.data1, g.data2, g.data3, g.data4)
    }

    /// A text registry property, or a list's first string (`None`: not
    /// set).
    fn property(
        set: HDEVINFO,
        info: &SP_DEVINFO_DATA,
        p: SETUP_DI_REGISTRY_PROPERTY,
    ) -> Option<String> {
        let mut buf = vec![0u16; 128];
        loop {
            let mut need = 0u32;
            // SAFETY: `buf` is writable for the byte size passed; `info`
            // belongs to `set`.
            let ok = unsafe {
                SetupDiGetDeviceRegistryPropertyW(
                    set,
                    info,
                    p,
                    null_mut(),
                    buf.as_mut_ptr().cast(),
                    (buf.len() * 2) as u32,
                    &mut need,
                )
            };
            if ok != 0 {
                let s = text(&buf).trim().to_string();
                return (!s.is_empty()).then_some(s);
            }
            // SAFETY: reads this thread's last error.
            if unsafe { GetLastError() } == ERROR_INSUFFICIENT_BUFFER
                && (need as usize) / 2 + 1 > buf.len()
            {
                buf = vec![0u16; need as usize / 2 + 1];
                continue;
            }
            return None;
        }
    }

    pub fn instances(vid: u16, pid: u16) -> io::Result<Vec<Instance>> {
        instances_with(vid, pid, false)
    }

    /// The bound driver's INF, by its original name (`InfPath` in the
    /// driver key: `oem12.inf`, then the store's record of it).
    fn driver_inf(set: HDEVINFO, info: &SP_DEVINFO_DATA) -> String {
        use windows_sys::Win32::System::Registry::{KEY_READ, RegCloseKey, RegQueryValueExW};
        // SAFETY: `info` belongs to `set`; the key is closed below.
        let key =
            unsafe { SetupDiOpenDevRegKey(set, info, DICS_FLAG_GLOBAL, 0, DIREG_DRV, KEY_READ) };
        if std::ptr::eq(key, INVALID_HANDLE_VALUE) {
            return String::new();
        }
        let name = wide("InfPath");
        let mut buf = [0u16; 260];
        let mut size = (buf.len() * 2) as u32;
        // SAFETY: `buf` holds `size` bytes; `key` is open.
        let r = unsafe {
            RegQueryValueExW(
                key,
                name.as_ptr(),
                null(),
                null_mut(),
                buf.as_mut_ptr().cast(),
                &mut size,
            )
        };
        // SAFETY: `key` was opened above, closed once.
        unsafe { RegCloseKey(key) };
        if r != 0 {
            return String::new();
        }
        let oem = text(&buf);
        if oem.is_empty() {
            return oem;
        }
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
        original_name(&format!("{root}\\INF\\{oem}"))
            .filter(|o| !o.is_empty())
            .unwrap_or(oem)
    }

    pub fn instances_with(vid: u16, pid: u16, by_hardware_id: bool) -> io::Result<Vec<Instance>> {
        let usb = wide("USB");
        // SAFETY: `usb` is NUL-terminated and outlives the call; a null class
        // with DIGCF_ALLCLASSES (and no DIGCF_PRESENT: unplugged ones too).
        // By hardware id (CI): every enumerator.
        let h = unsafe {
            SetupDiGetClassDevsW(
                null(),
                if by_hardware_id { null() } else { usb.as_ptr() },
                null_mut(),
                DIGCF_ALLCLASSES,
            )
        };
        if h == INVALID_HANDLE_VALUE as HDEVINFO {
            return Err(err("SetupDiGetClassDevsW"));
        }
        let set = Set(h);
        let mut out = Vec::new();
        for index in 0.. {
            let mut info = SP_DEVINFO_DATA {
                cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
                ..Default::default()
            };
            // SAFETY: `info` is writable with cbSize set.
            if unsafe { SetupDiEnumDeviceInfo(set.0, index, &mut info) } == 0 {
                // SAFETY: reads this thread's last error.
                if unsafe { GetLastError() } == ERROR_NO_MORE_ITEMS {
                    break;
                }
                return Err(err("SetupDiEnumDeviceInfo"));
            }
            let mut id = [0u16; 512];
            let mut need = 0u32;
            // SAFETY: `id` holds `id.len()` units; `info` is from this set.
            let ok = unsafe {
                SetupDiGetDeviceInstanceIdW(
                    set.0,
                    &info,
                    id.as_mut_ptr(),
                    id.len() as u32,
                    &mut need,
                )
            };
            if ok == 0 {
                continue;
            }
            let id = text(&id);
            let hw = if by_hardware_id {
                property(set.0, &info, SPDRP_HARDWAREID).unwrap_or_default()
            } else {
                id.clone()
            };
            if !crate::device::matches(&hw, vid, pid) {
                continue;
            }
            let (mut status, mut problem) = (0u32, 0u32);
            // SAFETY: both out values are writable; DevInst is from this set.
            let present =
                unsafe { CM_Get_DevNode_Status(&mut status, &mut problem, info.DevInst, 0) }
                    == CR_SUCCESS;
            out.push(Instance {
                id,
                present,
                service: property(set.0, &info, SPDRP_SERVICE),
                class: class_of(&info),
                location_info: property(set.0, &info, SPDRP_LOCATION_INFORMATION)
                    .unwrap_or_default(),
                // A list of strings: `property` keeps the first.
                location_path: property(set.0, &info, SPDRP_LOCATION_PATHS).unwrap_or_default(),
                driver_inf: driver_inf(set.0, &info),
            });
        }
        Ok(out)
    }

    /// Point the instance's driver search at one INF (or the store, `None`).
    fn search(dev: &Dev, inf: Option<&str>) -> io::Result<()> {
        let mut p = SP_DEVINSTALL_PARAMS_W {
            cbSize: std::mem::size_of::<SP_DEVINSTALL_PARAMS_W>() as u32,
            ..Default::default()
        };
        // SAFETY: `p` is writable with cbSize set; `info` is in the set.
        if unsafe { SetupDiGetDeviceInstallParamsW(dev.set.0, &dev.info, &mut p) } == 0 {
            return Err(err("SetupDiGetDeviceInstallParamsW"));
        }
        p.FlagsEx |= DI_FLAGSEX_ALLOWEXCLUDEDDRVS;
        if let Some(inf) = inf {
            let w: Vec<u16> = inf.encode_utf16().collect();
            if w.len() >= p.DriverPath.len() {
                return Err(io::Error::other("INF path too long"));
            }
            p.Flags |= DI_ENUMSINGLEINF;
            p.DriverPath = [0; 260];
            p.DriverPath[..w.len()].copy_from_slice(&w);
        }
        // SAFETY: `p` is a valid parameter block read just above.
        if unsafe { SetupDiSetDeviceInstallParamsW(dev.set.0, &dev.info, &p) } == 0 {
            return Err(err("SetupDiSetDeviceInstallParamsW"));
        }
        Ok(())
    }

    /// The INF's original name (`cyusb3.inf` for `…\oem12.inf`).
    pub fn original_name(inf: &str) -> Option<String> {
        let w = wide(inf);
        let mut need = 0u32;
        // SAFETY: a size query (null buffer, size 0); `w` outlives the call.
        unsafe {
            SetupGetInfInformationW(
                w.as_ptr().cast(),
                INFINFO_INF_NAME_IS_ABSOLUTE,
                null_mut(),
                0,
                &mut need,
            )
        };
        if need == 0 {
            return None;
        }
        // u64s: aligned for the structure.
        let mut buf = vec![0u64; (need as usize).div_ceil(8) + 1];
        let info = buf.as_mut_ptr().cast::<SP_INF_INFORMATION>();
        // SAFETY: `buf` holds at least `need` bytes.
        if unsafe {
            SetupGetInfInformationW(
                w.as_ptr().cast(),
                INFINFO_INF_NAME_IS_ABSOLUTE,
                info,
                need,
                &mut need,
            )
        } == 0
        {
            return None;
        }
        let mut orig = SP_ORIGINAL_FILE_INFO_W {
            cbSize: std::mem::size_of::<SP_ORIGINAL_FILE_INFO_W>() as u32,
            ..Default::default()
        };
        // SAFETY: `info` was filled just above; `orig` is writable with
        // cbSize set.
        if unsafe { SetupQueryInfOriginalFileInformationW(info, 0, null(), &mut orig) } == 0 {
            return None;
        }
        Some(text(&orig.OriginalInfName))
    }

    /// The instance's driver list of `kind`, with each driver's details.
    fn drivers(
        dev: &mut Dev,
        kind: SETUP_DI_DRIVER_TYPE,
    ) -> io::Result<Vec<(SP_DRVINFO_DATA_V2_W, Node)>> {
        // SAFETY: `info` belongs to the set; Windows fills the set's list.
        if unsafe { SetupDiBuildDriverInfoList(dev.set.0, &mut dev.info, kind) } == 0 {
            return Err(err("SetupDiBuildDriverInfoList"));
        }
        let mut out = Vec::new();
        for i in 0.. {
            let mut d = SP_DRVINFO_DATA_V2_W {
                cbSize: std::mem::size_of::<SP_DRVINFO_DATA_V2_W>() as u32,
                ..Default::default()
            };
            // SAFETY: `d` is writable with cbSize set.
            if unsafe { SetupDiEnumDriverInfoW(dev.set.0, &dev.info, kind, i, &mut d) } == 0 {
                break;
            }
            let mut need = 0u32;
            // SAFETY: a size query (null buffer, size 0).
            unsafe {
                SetupDiGetDriverInfoDetailW(dev.set.0, &dev.info, &d, null_mut(), 0, &mut need)
            };
            let size = (need as usize).max(std::mem::size_of::<SP_DRVINFO_DETAIL_DATA_W>());
            let mut buf = vec![0u64; size.div_ceil(8)];
            let det = buf.as_mut_ptr().cast::<SP_DRVINFO_DETAIL_DATA_W>();
            // SAFETY: `buf` is u64-aligned and holds `size` bytes, at least
            // the structure; cbSize is the structure's own size, as required.
            unsafe { (*det).cbSize = std::mem::size_of::<SP_DRVINFO_DETAIL_DATA_W>() as u32 };
            // SAFETY: as above; Windows writes at most `size` bytes.
            let ok = unsafe {
                SetupDiGetDriverInfoDetailW(dev.set.0, &dev.info, &d, det, size as u32, &mut need)
            };
            let mut node = Node {
                description: text(&d.Description),
                manufacturer: text(&d.MfgName),
                provider: text(&d.ProviderName),
                version: d.DriverVersion,
                ..Node::default()
            };
            if ok != 0 {
                // SAFETY: filled by the call above, within `buf`.
                let det_ref = unsafe { &*det };
                node.inf = text(&det_ref.InfFileName);
                node.section = text(&det_ref.SectionName);
                // HardwareID: a list of strings from this offset to `need`.
                let off = std::mem::offset_of!(SP_DRVINFO_DETAIL_DATA_W, HardwareID);
                let end = (need as usize).min(size);
                if end > off {
                    // SAFETY: bytes `off..end` lie inside `buf`; read as
                    // bytes, so no alignment is needed.
                    let bytes = unsafe {
                        std::slice::from_raw_parts(buf.as_ptr().cast::<u8>().add(off), end - off)
                    };
                    let units: Vec<u16> = bytes
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|c| u16::from_le_bytes(*c))
                        .collect();
                    node.hardware_id = text(&units);
                }
                node.original_inf = original_name(&node.inf).unwrap_or_default();
            }
            out.push((d, node));
        }
        Ok(out)
    }

    /// Install driver `d` (from the set's list) on the instance.
    fn install(dev: &mut Dev, d: &mut SP_DRVINFO_DATA_V2_W) -> io::Result<bool> {
        let mut reboot = 0;
        // SAFETY: `d` comes from this instance's driver list; no window.
        if unsafe {
            DiInstallDevice(
                null_mut(),
                dev.set.0,
                &dev.info,
                d,
                DIIDFLAG_NOFINISHINSTALLUI,
                &mut reboot,
            )
        } != 0
        {
            return Ok(reboot != 0);
        }
        let first = err("DiInstallDevice");
        // SAFETY: as above.
        if unsafe { SetupDiSetSelectedDriverW(dev.set.0, &mut dev.info, d) } == 0 {
            return Err(io::Error::new(
                first.kind(),
                format!("{first}; {}", err("SetupDiSetSelectedDriverW")),
            ));
        }
        // SAFETY: `info` is in the set, with a driver selected.
        if unsafe { SetupDiCallClassInstaller(DIF_INSTALLDEVICE, dev.set.0, &dev.info) } == 0 {
            return Err(io::Error::new(
                first.kind(),
                format!("{first}; {}", err("DIF_INSTALLDEVICE")),
            ));
        }
        let mut p = SP_DEVINSTALL_PARAMS_W {
            cbSize: std::mem::size_of::<SP_DEVINSTALL_PARAMS_W>() as u32,
            ..Default::default()
        };
        // SAFETY: `p` is writable with cbSize set.
        let ok = unsafe { SetupDiGetDeviceInstallParamsW(dev.set.0, &dev.info, &mut p) } != 0;
        Ok(ok && p.Flags & (DI_NEEDREBOOT | DI_NEEDRESTART) != 0)
    }

    fn winusb_inf() -> String {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
        format!("{root}\\INF\\winusb.inf")
    }

    /// The instance opened with winusb.inf's class drivers listed.
    fn winusb_list(id: &str) -> io::Result<(Dev, Vec<(SP_DRVINFO_DATA_V2_W, Node)>)> {
        let mut dev = open(id)?;
        search(&dev, Some(&winusb_inf()))?;
        let list = drivers(&mut dev, SPDIT_CLASSDRIVER)?;
        Ok((dev, list))
    }

    fn set_class(dev: &mut Dev, class: &str) -> io::Result<()> {
        let w = wide(class);
        // SAFETY: `w` is a NUL-terminated string of `w.len() * 2` bytes.
        if unsafe {
            SetupDiSetDeviceRegistryPropertyW(
                dev.set.0,
                &mut dev.info,
                SPDRP_CLASSGUID,
                w.as_ptr().cast(),
                (w.len() * 2) as u32,
            )
        } == 0
        {
            return Err(err("SetupDiSetDeviceRegistryPropertyW(ClassGUID)"));
        }
        Ok(())
    }

    pub fn bind_inbox_winusb(id: &str) -> io::Result<Bound> {
        let mut steps = Vec::new();
        let (mut dev, mut list) = winusb_list(id)?;
        let names = |l: &[(SP_DRVINFO_DATA_V2_W, Node)]| {
            l.iter()
                .map(|(_, n)| n.describe())
                .collect::<Vec<_>>()
                .join(", ")
        };
        steps.push(format!(
            "class {}: winusb.inf lists [{}]",
            if class_of(&dev.info).is_empty() {
                "none".to_string()
            } else {
                class_of(&dev.info)
            },
            names(&list)
        ));
        let mut old_class = None;
        let nodes = |l: &[(SP_DRVINFO_DATA_V2_W, Node)]| {
            l.iter().map(|(_, n)| n.clone()).collect::<Vec<_>>()
        };
        if pick_winusb(&nodes(&list)).is_none() {
            let was = class_of(&dev.info);
            if was.is_empty() || was.eq_ignore_ascii_case(USBDEVICE_CLASS) {
                return Err(io::Error::other(format!(
                    "winusb.inf offers no WinUsb Device ({})",
                    steps.join("; ")
                )));
            }
            set_class(&mut dev, USBDEVICE_CLASS)
                .map_err(|e| io::Error::new(e.kind(), format!("{e} ({})", steps.join("; "))))?;
            steps.push(format!("class {was} -> {USBDEVICE_CLASS}"));
            old_class = Some(was);
            drop(dev);
            (dev, list) = winusb_list(id)?;
            steps.push(format!("then winusb.inf lists [{}]", names(&list)));
        }
        let put_back = |old: &Option<String>, steps: &mut Vec<String>| {
            if let Some(c) = old
                && let Ok(mut d) = open(id)
            {
                match set_class(&mut d, c) {
                    Ok(()) => steps.push(format!("class put back to {c}")),
                    Err(e) => steps.push(format!("class not put back: {e}")),
                }
            }
        };
        let Some(i) = pick_winusb(&nodes(&list)) else {
            put_back(&old_class, &mut steps);
            return Err(io::Error::other(format!(
                "winusb.inf offers no WinUsb Device ({})",
                steps.join("; ")
            )));
        };
        let node = list[i].1.clone();
        match install(&mut dev, &mut list[i].0) {
            Ok(reboot) => {
                steps.push(format!("installed {}", node.describe()));
                Ok(Bound {
                    node,
                    reboot,
                    steps,
                })
            }
            Err(e) => {
                drop(dev);
                put_back(&old_class, &mut steps);
                Err(io::Error::new(
                    e.kind(),
                    format!("{e} ({})", steps.join("; ")),
                ))
            }
        }
    }

    pub fn store_drivers(id: &str) -> io::Result<Vec<Node>> {
        let mut dev = open(id)?;
        search(&dev, None)?;
        Ok(drivers(&mut dev, SPDIT_COMPATDRIVER)?
            .into_iter()
            .map(|(_, n)| n)
            .collect())
    }

    pub fn install_store_driver(id: &str, node: &Node) -> io::Result<bool> {
        let mut dev = open(id)?;
        search(&dev, None)?;
        let mut list = drivers(&mut dev, SPDIT_COMPATDRIVER)?;
        let Some((d, _)) = list.iter_mut().find(|(_, n)| {
            n.inf.eq_ignore_ascii_case(&node.inf)
                && n.section.eq_ignore_ascii_case(&node.section)
                && n.hardware_id.eq_ignore_ascii_case(&node.hardware_id)
        }) else {
            return Err(io::Error::other(format!(
                "{} is no longer offered",
                node.describe()
            )));
        };
        install(&mut dev, d)
    }

    pub fn remove_instance(id: &str) -> io::Result<()> {
        let dev = open(id)?;
        // SAFETY: `info` is in the set.
        if unsafe { SetupDiCallClassInstaller(DIF_REMOVE, dev.set.0, &dev.info) } == 0 {
            return Err(err("DIF_REMOVE"));
        }
        Ok(())
    }

    pub fn rescan() -> io::Result<()> {
        let mut root = 0u32;
        // SAFETY: `root` is writable; a null id is the root of the tree.
        if unsafe { CM_Locate_DevNodeW(&mut root, null(), CM_LOCATE_DEVNODE_NORMAL) } != CR_SUCCESS
        {
            return Err(io::Error::other("CM_Locate_DevNodeW failed"));
        }
        // SAFETY: `root` is a device node from the call above.
        match unsafe { CM_Reenumerate_DevNode(root, CM_REENUMERATE_SYNCHRONOUS) } {
            CR_SUCCESS => Ok(()),
            c => Err(io::Error::other(format!(
                "CM_Reenumerate_DevNode: CONFIGRET {c}"
            ))),
        }
    }

    pub fn oem_packages() -> io::Result<Vec<(String, String)>> {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
        let dir = Path::new(&root).join("INF");
        let mut out = Vec::new();
        for e in std::fs::read_dir(&dir)?.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let l = name.to_ascii_lowercase();
            if l.starts_with("oem") && l.ends_with(".inf") {
                let orig = original_name(&e.path().to_string_lossy()).unwrap_or_default();
                out.push((name, orig));
            }
        }
        out.sort();
        Ok(out)
    }

    pub fn delete_package(oem: &str) -> io::Result<()> {
        let w = wide(oem);
        // SAFETY: `w` is NUL-terminated and outlives the call.
        if unsafe { SetupUninstallOEMInfW(w.as_ptr(), SUOI_FORCEDELETE, null()) } == 0 {
            return Err(err("SetupUninstallOEMInfW"));
        }
        Ok(())
    }

    pub fn run_elevated(exe: &Path, params: &str) -> io::Result<Option<u32>> {
        let verb = wide("runas");
        let file = wide(&exe.to_string_lossy());
        let params = wide(params);
        // SAFETY: zeroed is a valid SHELLEXECUTEINFOW (all pointers null).
        let mut sei: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
        sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        sei.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI;
        sei.lpVerb = verb.as_ptr();
        sei.lpFile = file.as_ptr();
        sei.lpParameters = params.as_ptr();
        sei.nShow = SW_HIDE;
        // SAFETY: the strings outlive the call; `sei` is writable.
        if unsafe { ShellExecuteExW(&mut sei) } == 0 {
            return Err(io::Error::last_os_error());
        }
        if sei.hProcess.is_null() {
            return Ok(None);
        }
        // SAFETY: `hProcess` is ours (SEE_MASK_NOCLOSEPROCESS), closed once
        // below.
        unsafe { WaitForSingleObject(sei.hProcess, INFINITE) };
        let mut code = 0u32;
        // SAFETY: as above; `code` is writable.
        let ok = unsafe { GetExitCodeProcess(sei.hProcess, &mut code) } != 0;
        // SAFETY: as above.
        unsafe { CloseHandle(sei.hProcess) };
        Ok(ok.then_some(code))
    }

    pub fn is_elevated() -> bool {
        use windows_sys::Win32::Security::{
            GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
        };
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
        let mut token = std::ptr::null_mut();
        // SAFETY: the current process's pseudo handle; `token` is writable.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
            return false;
        }
        let mut e = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut n = 0u32;
        // SAFETY: `e` is writable for its size; `token` was opened above.
        let ok = unsafe {
            GetTokenInformation(
                token,
                TokenElevation,
                (&mut e as *mut TOKEN_ELEVATION).cast(),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut n,
            )
        } != 0;
        // SAFETY: `token` is ours, closed once.
        unsafe { CloseHandle(token) };
        ok && e.TokenIsElevated != 0
    }

    pub fn message(text: &str, warn: bool) {
        let t = wide(text);
        let title = wide("OpenDTF");
        let icon = if warn {
            MB_ICONWARNING
        } else {
            MB_ICONINFORMATION
        };
        // SAFETY: both strings are NUL-terminated and outlive the call.
        unsafe {
            MessageBoxW(
                null_mut(),
                t.as_ptr(),
                title.as_ptr(),
                MB_OK | icon | MB_SETFOREGROUND,
            )
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(desc: &str, inf: &str, orig: &str, hw: &str, provider: &str, v: u64) -> Node {
        Node {
            description: desc.into(),
            provider: provider.into(),
            inf: inf.into(),
            original_inf: orig.into(),
            hardware_id: hw.into(),
            version: v,
            ..Node::default()
        }
    }

    #[test]
    fn winusb_is_picked_by_its_hardware_id() {
        let inf = "C:\\Windows\\INF\\winusb.inf";
        let list = [
            node(
                "USB Billboard",
                inf,
                "winusb.inf",
                "USB\\Class_11",
                "Microsoft",
                1,
            ),
            node(
                "Gerät",
                inf,
                "winusb.inf",
                "usb\\ms_comp_winusb",
                "Microsoft",
                1,
            ),
        ];
        assert_eq!(pick_winusb(&list), Some(1));
        // English description, no hardware id read.
        let list = [node("WinUsb Device", inf, "", "", "Microsoft", 1)];
        assert_eq!(pick_winusb(&list), Some(0));
        // Not from winusb.inf: never.
        let list = [node(
            "WinUsb Device",
            "C:\\Windows\\INF\\oem3.inf",
            "x.inf",
            WINUSB_HARDWARE_ID,
            "Someone",
            1,
        )];
        assert_eq!(pick_winusb(&list), None);
        assert_eq!(pick_winusb(&[]), None);
    }

    #[test]
    fn lancelot_is_the_cypress_store_driver() {
        let list = [
            node(
                "WinUsb Device",
                "C:\\Windows\\INF\\winusb.inf",
                "winusb.inf",
                WINUSB_HARDWARE_ID,
                "Microsoft",
                9,
            ),
            node(
                "DTF printer (OpenDTF)",
                "C:\\Windows\\INF\\oem7.inf",
                "opendtf_printer.inf",
                "USB\\VID_04B4&PID_00F1",
                "OpenDTF",
                9,
            ),
            node(
                "Cypress FX3 USB StreamerExample Device",
                "C:\\Windows\\INF\\oem4.inf",
                "cyusb3.inf",
                "USB\\VID_04B4&PID_00F1",
                "Cypress",
                1,
            ),
            node(
                "Cypress FX3 USB StreamerExample Device",
                "C:\\Windows\\INF\\oem9.inf",
                "CYUSB3.INF",
                "USB\\VID_04B4&PID_00F1",
                "Cypress",
                2,
            ),
        ];
        assert_eq!(pick_lancelot(&list), Some(3));
        // Renamed INF: the Cypress provider still tells.
        let list = [
            list[1].clone(),
            node(
                "Printer",
                "C:\\Windows\\INF\\oem5.inf",
                "printer.inf",
                "USB\\VID_04B4&PID_00F1",
                "Cypress Semiconductor",
                1,
            ),
        ];
        assert_eq!(pick_lancelot(&list), Some(1));
        // Only ours: none.
        assert_eq!(pick_lancelot(&list[..1]), None);
    }

    #[test]
    fn nodes_describe_their_inf() {
        let n = node(
            "WinUsb Device",
            "C:\\Windows\\INF\\winusb.inf",
            "winusb.inf",
            "",
            "Microsoft",
            1,
        );
        assert_eq!(n.describe(), "\"WinUsb Device\" (Microsoft, winusb.inf)");
        let n = node(
            "Cy",
            "C:\\Windows\\INF\\oem4.inf",
            "cyusb3.inf",
            "",
            "Cypress",
            1,
        );
        assert_eq!(n.describe(), "\"Cy\" (Cypress, oem4.inf = cyusb3.inf)");
    }

    #[test]
    fn arguments_survive_the_command_line() {
        assert_eq!(quote_arg("install"), "install");
        assert_eq!(quote_arg(""), "\"\"");
        assert_eq!(
            quote_arg("C:\\Users\\A B\\AppData\\Local\\Temp\\r.txt"),
            "\"C:\\Users\\A B\\AppData\\Local\\Temp\\r.txt\""
        );
        assert_eq!(
            quote_arg("C:\\dir with space\\"),
            "\"C:\\dir with space\\\\\""
        );
        assert_eq!(quote_arg("say \"hi\""), "\"say \\\"hi\\\"\"");
        assert_eq!(
            command_line(&[
                "--driver-helper".into(),
                "install".into(),
                "--result".into(),
                "C:\\a b\\r.txt".into()
            ]),
            "--driver-helper install --result \"C:\\a b\\r.txt\""
        );
    }

    #[test]
    fn guids_are_written_as_windows_does() {
        assert_eq!(
            guid_text(
                0x88BA_E032,
                0x5A81,
                0x49F0,
                [0xBC, 0x3D, 0xA4, 0xFF, 0x13, 0x82, 0x16, 0xD6]
            ),
            USBDEVICE_CLASS
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn elsewhere_it_is_not_available() {
        assert!(instances(0x04B4, 0x00F1).is_err());
        assert!(bind_inbox_winusb("USB\\VID_04B4&PID_00F1\\1").is_err());
        assert!(run_elevated(Path::new("x"), &[]).is_err());
    }

    /// The real listing (Windows CI has no printer: none, but Ok).
    #[cfg(windows)]
    #[test]
    fn the_real_listing_answers() {
        let r = instances(0x04B4, 0x00F1);
        assert!(r.is_ok(), "{r:?}");
        assert!(oem_packages().is_ok());
    }
}
