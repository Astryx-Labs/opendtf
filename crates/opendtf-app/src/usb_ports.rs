//! Windows, advanced: USB ports for OpenDTF and for Colorbox (Settings ›
//! Printers › M1630 › USB driver › Ports…, off by default).
//!
//! The M1630 Pro reports no USB serial number, so Windows keeps a separate
//! device, with its own driver, for every USB port the printer has been
//! plugged into (instance IDs `USB\VID_04B4&PID_00F1\5&<hub>&0&<port>`). With
//! this setting on, the user picks which ports print with OpenDTF (WinUSB)
//! and which with Colorbox (Lancelot's CyUSB3), and then moves the cable
//! instead of switching drivers. The driver scripts' `-ThisPortOnly` mode
//! changes only the port the printer is in now; with the setting off, the
//! switch works as before (one driver for the printer, any port).
//!
//! A port is known by its Windows location path (`PCIROOT(0)#PCI(1400)#
//! USBROOT(0)#USB(7)`, plus any hub), which stays the same across replugs and
//! reboots; "Port 7" is only its label. Listing the ports needs no
//! administrator rights. Every driver change goes through the driver switch
//! ([`crate::driver`]), which asks Windows for permission.

use serde::{Deserialize, Serialize};
use std::sync::Mutex;

use crate::driver::{DriverKind, Target};

/// Which program a port is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortUse {
    OpenDtf,
    Colorbox,
}

impl PortUse {
    pub fn label(self) -> &'static str {
        match self {
            PortUse::OpenDtf => "OpenDTF",
            PortUse::Colorbox => "Colorbox",
        }
    }
    /// The driver this use needs.
    pub fn target(self) -> Target {
        match self {
            PortUse::OpenDtf => Target::OpenDtf,
            PortUse::Colorbox => Target::Lancelot,
        }
    }
    fn wants(self, kind: &DriverKind) -> bool {
        matches!(
            (self, kind),
            (PortUse::OpenDtf, DriverKind::OpenDtf) | (PortUse::Colorbox, DriverKind::Lancelot)
        )
    }
}

/// What happens when the printer turns up on a port with no use set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NewPort {
    /// Ask in a dialog.
    #[default]
    Ask,
    /// Set it for OpenDTF (Windows asks for permission to switch it).
    OpenDtf,
    /// Set it for Colorbox (usually nothing to change: Windows gives a new
    /// port Lancelot's driver).
    Colorbox,
}

/// One port's saved use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortRole {
    /// Windows' location path: the port's identity.
    pub path: String,
    /// "Port 7" (for when it isn't listed).
    pub label: String,
    pub use_for: PortUse,
}

/// The saved setting.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UsbPorts {
    pub on: bool,
    pub roles: Vec<PortRole>,
    pub new_port: NewPort,
}

impl UsbPorts {
    pub fn role(&self, path: &str) -> Option<PortUse> {
        self.roles
            .iter()
            .find(|r| r.path.eq_ignore_ascii_case(path))
            .map(|r| r.use_for)
    }
    pub fn set(&mut self, path: &str, label: &str, use_for: PortUse) {
        match self
            .roles
            .iter_mut()
            .find(|r| r.path.eq_ignore_ascii_case(path))
        {
            Some(r) => {
                r.use_for = use_for;
                r.label = label.to_string();
            }
            None => self.roles.push(PortRole {
                path: path.to_string(),
                label: label.to_string(),
                use_for,
            }),
        }
    }
}

/// A USB port the printer has been plugged into, as Windows reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Port {
    pub path: String,
    /// "Port 7", or "Port 2 · hub 3" for a port that isn't on the first hub.
    pub label: String,
    /// The printer is plugged in here now.
    pub present: bool,
    /// This port's driver (Windows keeps it while the printer is unplugged).
    pub kind: DriverKind,
}

/// "Port_#0007.Hub_#0001" → "Port 7"; another hub adds " · hub N".
pub fn port_label(location_info: &str, path: &str) -> String {
    let num = |key: &str| -> Option<u32> {
        let i = location_info.find(key)? + key.len();
        let digits: String = location_info[i..]
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        digits.parse().ok()
    };
    match (num("Port_#"), num("Hub_#")) {
        (Some(p), Some(1) | None) => format!("Port {p}"),
        (Some(p), Some(h)) => format!("Port {p} · hub {h}"),
        _ => {
            // No location info: the last USB(n) in the path.
            let n = path
                .rsplit("USB(")
                .next()
                .and_then(|t| t.split(')').next())
                .filter(|t| !t.is_empty() && t.chars().all(|c| c.is_ascii_digit()));
            match n {
                Some(n) => format!("Port {n}"),
                None => "USB port".to_string(),
            }
        }
    }
}

/// The query's lines: `port<TAB>present<TAB>service<TAB>location info<TAB>path`.
pub fn parse_ports(out: &str) -> Vec<Port> {
    let mut v: Vec<Port> = out
        .lines()
        .filter_map(|l| {
            let mut f = l.trim_end_matches('\r').split('\t');
            if f.next()? != "port" {
                return None;
            }
            let present = f.next()? == "1";
            let svc = f.next().unwrap_or("").trim().to_ascii_lowercase();
            let info = f.next().unwrap_or("").trim();
            let path = f.next().unwrap_or("").trim();
            if path.is_empty() {
                return None;
            }
            let kind = match svc.as_str() {
                "" => DriverKind::NoDriver,
                "winusb" => DriverKind::OpenDtf,
                s if s.starts_with("cyusb") => DriverKind::Lancelot,
                s => DriverKind::Other(s.to_string()),
            };
            Some(Port {
                path: path.to_string(),
                label: port_label(info, path),
                present,
                kind,
            })
        })
        .collect();
    // Plugged in first, then by label.
    v.sort_by(|a, b| b.present.cmp(&a.present).then(a.label.cmp(&b.label)));
    v.dedup_by(|a, b| a.path.eq_ignore_ascii_case(&b.path));
    v
}

/// Lists every port the printer has used (present or not) with its driver.
/// Needs no administrator rights.
const QUERY: &str = "$ErrorActionPreference='SilentlyContinue'; $ProgressPreference='SilentlyContinue'; \
$d = Get-PnpDevice -InstanceId 'USB\\VID_04B4&PID_00F1*'; \
if ($d) { \
$props = $d | Get-PnpDeviceProperty -KeyName 'DEVPKEY_Device_Service','DEVPKEY_Device_LocationInfo','DEVPKEY_Device_LocationPaths'; \
foreach ($x in $d) { $id = $x.InstanceId; $pp = $props | Where-Object { $_.InstanceId -eq $id }; \
$p = if ($x.Present) { 1 } else { 0 }; \
$svc = ($pp | Where-Object KeyName -eq 'DEVPKEY_Device_Service').Data; \
$li = ($pp | Where-Object KeyName -eq 'DEVPKEY_Device_LocationInfo').Data; \
$lp = @(($pp | Where-Object KeyName -eq 'DEVPKEY_Device_LocationPaths').Data)[0]; \
\"port`t$p`t$svc`t$li`t$lp\" } }";

/// PowerShell's `-EncodedCommand`: the script as UTF-16LE, base64. Passed
/// this way, its quotes and backticks reach PowerShell exactly as written.
pub fn encoded(script: &str) -> String {
    use base64::Engine;
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// How a listed port stands against its saved use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// No use set yet.
    NotSet,
    /// Its driver matches its use.
    Ready,
    /// The printer is here and the driver doesn't match: Windows changed it,
    /// or the use was just changed. "Fix…" switches it.
    Changed,
    /// Not plugged in and the driver doesn't match: applied the next time
    /// the printer is plugged in here.
    WhenPlugged,
}

pub fn status(use_for: Option<PortUse>, port: &Port) -> Status {
    match use_for {
        None => Status::NotSet,
        Some(u) if u.wants(&port.kind) => Status::Ready,
        Some(_) if port.present => Status::Changed,
        Some(_) => Status::WhenPlugged,
    }
}

// ── the background query ──────────────────────────────────────────────

/// List the ports this often while the setting is on.
/// (The listing takes about 2 s on Windows; it runs on its own thread.)
pub const POLL_EVERY: std::time::Duration = std::time::Duration::from_secs(15);

#[derive(Debug, Clone, Default)]
pub struct PortsState {
    /// The last answer (`None` = not asked yet, or the query failed).
    pub ports: Option<Vec<Port>>,
    pub querying: bool,
    last: Option<std::time::Instant>,
}

static STATE: Mutex<PortsState> = Mutex::new(PortsState {
    ports: None,
    querying: false,
    last: None,
});
static DEMO: Mutex<Option<Vec<Port>>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut PortsState) -> R) -> R {
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(&mut g)
}

/// Screenshot scenes and tests: these ports, no queries.
pub fn demo(ports: Vec<Port>) {
    *DEMO.lock().unwrap_or_else(|e| e.into_inner()) = Some(ports);
}

pub fn snapshot() -> PortsState {
    if let Some(d) = DEMO.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        return PortsState {
            ports: Some(d),
            ..Default::default()
        };
    }
    with(|s| s.clone())
}

/// List the ports again (on a thread) if the last list is older than
/// [`POLL_EVERY`], or now with `force`.
pub fn refresh(force: bool, wake: Option<rune::Waker>) {
    if !cfg!(windows) || DEMO.lock().map(|d| d.is_some()).unwrap_or(false) {
        return;
    }
    let start = with(|s| {
        let due = force || s.last.is_none_or(|t| t.elapsed() >= POLL_EVERY);
        if s.querying || !due {
            return false;
        }
        s.querying = true;
        true
    });
    if !start {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("opendtf-usb-ports".into())
        .spawn(move || {
            let ports = query();
            with(|s| {
                if ports.is_some() {
                    s.ports = ports;
                }
                s.querying = false;
                s.last = Some(std::time::Instant::now());
            });
            if let Some(w) = wake {
                w();
            }
        });
    if spawned.is_err() {
        with(|s| s.querying = false);
    }
}

fn query() -> Option<Vec<Port>> {
    let mut c = std::process::Command::new("powershell.exe");
    c.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-EncodedCommand",
        &encoded(QUERY),
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    let out = c.output().ok()?;
    Some(parse_ports(&String::from_utf8_lossy(&out.stdout)))
}

// ── the app side ──────────────────────────────────────────────────────

use crate::State;

impl State {
    /// The setting is on and can do something here (Windows, printer tools).
    pub fn usb_ports_active(&self) -> bool {
        self.prefs.prefs.usb_ports.on
            && self.printer_tools()
            && (cfg!(windows) || DEMO.lock().map(|d| d.is_some()).unwrap_or(false))
    }

    /// Every poll: keep the driver switch's port mode in step with the
    /// setting, list the ports now and then, and handle the printer turning
    /// up on a port with no use set.
    pub fn tick_usb_ports(&mut self) -> bool {
        let on = self.usb_ports_active();
        crate::driver::set_port_mode(on);
        if !on {
            return std::mem::take(&mut self.port_prompt).is_some();
        }
        refresh(false, self.waker.clone());
        let Some(ports) = snapshot().ports else {
            return false;
        };
        let Some(here) = ports.iter().find(|p| p.present).cloned() else {
            return false;
        };
        let role = self.prefs.prefs.usb_ports.role(&here.path);
        let mut changed = false;
        match role {
            None => match self.prefs.prefs.usb_ports.new_port {
                NewPort::Ask => {
                    if self.port_prompt.as_deref() != Some(here.path.as_str())
                        && !self.port_prompt_later.contains(&here.path)
                    {
                        self.port_prompt = Some(here.path.clone());
                        changed = true;
                    }
                }
                NewPort::OpenDtf => {
                    self.set_port_use(&here.path, PortUse::OpenDtf);
                    changed = true;
                }
                NewPort::Colorbox => {
                    self.set_port_use(&here.path, PortUse::Colorbox);
                    changed = true;
                }
            },
            Some(u) if status(Some(u), &here) == Status::Changed => {
                // Say it once per port and session; the card has the fix.
                if !self.port_drift_told.contains(&here.path) {
                    self.port_drift_told.push(here.path.clone());
                    self.message = Some(format!(
                        "{} is set for {}, but its driver is {}. Fix it in Settings › M1630 › USB driver › Ports….",
                        here.label,
                        u.label(),
                        short_kind(&here.kind)
                    ));
                    changed = true;
                }
            }
            Some(_) => {}
        }
        changed
    }

    /// Set a port's use. If the printer is plugged in there and its driver
    /// doesn't match, switch it now (Windows asks for permission); a port
    /// that isn't plugged in is switched the next time it is.
    pub fn set_port_use(&mut self, path: &str, use_for: PortUse) {
        let ports = snapshot().ports.unwrap_or_default();
        let port = ports.iter().find(|p| p.path.eq_ignore_ascii_case(path));
        let label = port.map_or("USB port".to_string(), |p| p.label.clone());
        self.set_prefs(|p| p.usb_ports.set(path, &label, use_for));
        self.port_prompt = None;
        self.port_drift_told
            .retain(|p| !p.eq_ignore_ascii_case(path));
        if let Some(p) = port
            && status(Some(use_for), p) == Status::Changed
        {
            self.fix_port(path);
        }
    }

    /// "Fix…": switch the plugged-in port to its use's driver.
    pub fn fix_port(&mut self, path: &str) {
        let Some(u) = self.prefs.prefs.usb_ports.role(path) else {
            return;
        };
        let here = snapshot()
            .ports
            .unwrap_or_default()
            .into_iter()
            .find(|p| p.present);
        if here
            .as_ref()
            .is_none_or(|p| !p.path.eq_ignore_ascii_case(path))
        {
            self.message =
                Some("Plug the printer into that port first; then it can be switched.".into());
            return;
        }
        crate::driver::set_port_mode(true);
        self.switch_driver(u.target());
        refresh(true, self.waker.clone());
    }

    /// The new-port dialog's "Decide later": not asked again for this port
    /// until OpenDTF restarts.
    pub fn port_prompt_later(&mut self) {
        if let Some(p) = self.port_prompt.take() {
            self.port_prompt_later.push(p);
        }
    }

    pub fn set_usb_ports_on(&mut self, on: bool) {
        self.set_prefs(|p| p.usb_ports.on = on);
        crate::driver::set_port_mode(self.usb_ports_active());
        if on {
            refresh(true, self.waker.clone());
        } else {
            self.port_prompt = None;
        }
    }

    pub fn forget_port(&mut self, path: &str) {
        self.set_prefs(|p| {
            p.usb_ports
                .roles
                .retain(|r| !r.path.eq_ignore_ascii_case(path))
        });
    }
}

/// "OpenDTF (WinUSB)", "Lancelot (CyUSB3)", …
pub fn short_kind(k: &DriverKind) -> String {
    match k {
        DriverKind::OpenDtf => "OpenDTF (WinUSB)".into(),
        DriverKind::Lancelot => "Lancelot (CyUSB3)".into(),
        DriverKind::Other(s) => s.clone(),
        DriverKind::NoDriver => "none".into(),
        DriverKind::NotPlugged => "unknown".into(),
    }
}

/// Screenshot scenes: your two ports, port 7 for OpenDTF (here now) and
/// port 3 for Colorbox.
pub fn demo_ports(port7: DriverKind) -> Vec<Port> {
    vec![
        Port {
            path: "PCIROOT(0)#PCI(1400)#USBROOT(0)#USB(7)".into(),
            label: "Port 7".into(),
            present: true,
            kind: port7,
        },
        Port {
            path: "PCIROOT(0)#PCI(1400)#USBROOT(0)#USB(3)".into(),
            label: "Port 3".into(),
            present: false,
            kind: DriverKind::Lancelot,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUT: &str = "port\t0\tCYUSB3\tPort_#0003.Hub_#0001\tPCIROOT(0)#PCI(1400)#USBROOT(0)#USB(3)\r\n\
port\t1\tWinUSB\tPort_#0007.Hub_#0001\tPCIROOT(0)#PCI(1400)#USBROOT(0)#USB(7)\r\n\
port\t0\t\tPort_#0002.Hub_#0003\tPCIROOT(0)#PCI(1400)#USBROOT(0)#USB(1)#USB(2)\r\n\
noise\r\nport\t0\tCYUSB3\tPort_#0003.Hub_#0001\t\r\n";

    #[test]
    fn ports_are_read_with_their_driver_plugged_in_first() {
        let p = parse_ports(OUT);
        assert_eq!(p.len(), 3, "no path → skipped; noise skipped");
        assert_eq!(p[0].label, "Port 7");
        assert!(p[0].present);
        assert_eq!(p[0].kind, DriverKind::OpenDtf);
        assert_eq!(p[1].label, "Port 2 · hub 3");
        assert_eq!(p[1].kind, DriverKind::NoDriver);
        assert_eq!(p[2].label, "Port 3");
        assert_eq!(p[2].kind, DriverKind::Lancelot);
    }

    #[test]
    fn a_label_falls_back_to_the_path() {
        assert_eq!(port_label("", "PCIROOT(0)#USBROOT(0)#USB(4)"), "Port 4");
        assert_eq!(port_label("", "weird"), "USB port");
        assert_eq!(port_label("Port_#0012.Hub_#0001", ""), "Port 12");
    }

    #[test]
    fn status_compares_the_driver_with_the_use() {
        let p = parse_ports(OUT);
        let (here, away) = (&p[0], &p[2]);
        assert_eq!(status(None, here), Status::NotSet);
        assert_eq!(status(Some(PortUse::OpenDtf), here), Status::Ready);
        assert_eq!(status(Some(PortUse::Colorbox), here), Status::Changed);
        assert_eq!(status(Some(PortUse::Colorbox), away), Status::Ready);
        assert_eq!(status(Some(PortUse::OpenDtf), away), Status::WhenPlugged);
    }

    #[test]
    fn roles_are_found_by_path_whatever_the_case() {
        let mut u = UsbPorts::default();
        u.set("PCIROOT(0)#USB(7)", "Port 7", PortUse::OpenDtf);
        assert_eq!(u.role("pciroot(0)#usb(7)"), Some(PortUse::OpenDtf));
        u.set("pciroot(0)#usb(7)", "Port 7", PortUse::Colorbox);
        assert_eq!(u.roles.len(), 1);
        assert_eq!(u.role("PCIROOT(0)#USB(7)"), Some(PortUse::Colorbox));
        assert_eq!(u.role("PCIROOT(0)#USB(3)"), None);
    }

    #[test]
    fn off_by_default_and_asks_for_new_ports() {
        let u = UsbPorts::default();
        assert!(!u.on);
        assert_eq!(u.new_port, NewPort::Ask);
        let back: UsbPorts = serde_json::from_str(r#"{"on":true}"#).unwrap();
        assert!(back.on);
        assert!(back.roles.is_empty());
    }

    #[test]
    fn the_new_port_prompt_comes_once_and_later_holds() {
        let mut s = State::default();
        s.prefs.prefs.usb_ports.on = true;
        demo(demo_ports(DriverKind::Lancelot));
        if !s.usb_ports_active() {
            // Printer tools off in this build's defaults: nothing to do.
            return;
        }
        assert!(s.tick_usb_ports());
        assert!(s.port_prompt.as_deref().unwrap().ends_with("USB(7)"));
        assert!(!s.tick_usb_ports(), "asked once");
        s.port_prompt_later();
        assert!(!s.tick_usb_ports(), "later: not again this session");
        assert_eq!(s.port_prompt, None);
    }

    /// Windows (CI's runner, no printer): the driver scripts parse, the
    /// this-port-only switch stops before asking for administrator rights,
    /// and the port listing runs.
    #[cfg(windows)]
    #[test]
    fn the_windows_port_scripts_parse_and_stop_without_a_printer() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/windows");
        // The installer the update helper runs parses too, and CI's
        // end-to-end update test.
        for name in ["install.ps1", "e2e-update.ps1"] {
            let path = dir.join(name);
            let check = format!(
                "$e = $null; [void][System.Management.Automation.Language.Parser]::ParseFile('{}', [ref]$null, [ref]$e); $e.Count",
                path.display()
            );
            let out = std::process::Command::new("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-Command", &check])
                .output()
                .unwrap();
            assert_eq!(
                String::from_utf8_lossy(&out.stdout).trim(),
                "0",
                "{name} has parse errors"
            );
        }
        for script in ["install-driver.ps1", "restore-vendor-driver.ps1"] {
            let path = dir.join(script);
            let check = format!(
                "$e = $null; [void][System.Management.Automation.Language.Parser]::ParseFile('{}', [ref]$null, [ref]$e); $e.Count",
                path.display()
            );
            let out = std::process::Command::new("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-Command", &check])
                .output()
                .unwrap();
            assert_eq!(
                String::from_utf8_lossy(&out.stdout).trim(),
                "0",
                "{script} has parse errors: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            // No printer on the runner: exit 5 before any UAC prompt.
            let out = std::process::Command::new("powershell.exe")
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-File",
                ])
                .arg(&path)
                .args(["-Quiet", "-ThisPortOnly"])
                .output()
                .unwrap();
            assert_eq!(
                out.status.code(),
                Some(5),
                "{script}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        // The listing: no printer, no lines, no failure.
        assert_eq!(query(), Some(vec![]));
    }

    #[test]
    fn the_query_goes_to_powershell_encoded() {
        // "ab" as UTF-16LE: 61 00 62 00.
        assert_eq!(encoded("ab"), "YQBiAA==");
        assert!(QUERY.contains("$ProgressPreference='SilentlyContinue'"));
    }
}
