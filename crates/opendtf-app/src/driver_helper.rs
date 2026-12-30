//! Windows: OpenDTF's own driver helper, which does the printer driver switch
//! with administrator rights, without PowerShell:
//!
//! ```text
//! OpenDTF.exe --driver-helper install|restore|check [--this-port] [--result <file>] [--message]
//! ```
//!
//! OpenDTF starts it elevated (Windows asks the user; see
//! [`crate::driver`]); the setup and the install script, already elevated,
//! start it directly. It opens no window: with `--message` it ends with a
//! message box (the setup's driver step), with `--result` it writes its
//! messages, its log lines (`LOG …`) and a last `EXIT <code>` line to the
//! file for OpenDTF to read. Each run is also logged to
//! `%ProgramData%\OpenDTF\driver.log`.
//!
//! - install: the printer's plugged-in instances (one per USB port) get
//!   Windows' own WinUSB driver ([`opendtf_win::install::bind_inbox_winusb`]).
//!   If that fails, or the printer isn't plugged in (Windows' own driver can
//!   only be set on a plugged-in printer), wdi-simple (libwdi) from the
//!   `driver\` folder makes and installs OpenDTF's own WinUSB package, as
//!   before; the log says which path ran.
//! - restore: the printer goes back to the Lancelot (Cypress CyUSB3) driver
//!   from Windows' driver store. Without `--this-port`, also OpenDTF's old
//!   driver packages are deleted and unplugged ports still set to WinUSB are
//!   cleared, so Windows sets them up afresh.
//! - check (for the uninstallers; no administrator rights, changes
//!   nothing): exit 10 when there is something to switch back (OpenDTF's
//!   old driver package is in the store, or a port is on WinUSB), else 0.
//!
//! The exit codes are install-driver.ps1's and restore-vendor-driver.ps1's,
//! so [`crate::driver::outcome_with`] says the same things: install 0 on
//! OpenDTF's driver, 2 installed but not switched, 3 Colorbox runs, 4
//! installed with the printer unplugged, 5 `--this-port` without a printer,
//! 6 an error (its message says which), 8 Windows blocked wdi-simple, a
//! wdi-simple code otherwise; restore 0 done, 1 not switched, 5 as install.
//!
//! The steps are plain Rust over [`Sys`], tested with a fake; [`RealSys`]
//! makes the Windows calls through `opendtf_win`.

use opendtf_win::install::{Instance, Node, pick_lancelot};
use std::path::PathBuf;

/// The command-line flag.
pub const FLAG: &str = "--driver-helper";

/// The printer: USB 04B4:00F1.
const VID: u16 = 0x04B4;
const PID: u16 = 0x00F1;

/// What to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Job {
    Install,
    Restore,
    Check,
}

/// A helper run, as its command line says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub job: Job,
    pub this_port: bool,
    pub result: Option<PathBuf>,
    pub message: bool,
}

/// The arguments after [`FLAG`].
pub fn parse(args: &[String]) -> Result<Request, String> {
    let job = match args.first().map(String::as_str) {
        Some("install") => Job::Install,
        Some("restore") => Job::Restore,
        Some("check") => Job::Check,
        other => return Err(format!("unknown job {other:?} (install, restore or check)")),
    };
    let mut r = Request {
        job,
        this_port: false,
        result: None,
        message: false,
    };
    let mut it = args[1..].iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--this-port" => r.this_port = true,
            "--message" => r.message = true,
            "--result" => {
                r.result = Some(PathBuf::from(
                    it.next().ok_or("--result needs a file".to_string())?,
                ));
            }
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    Ok(r)
}

/// The command line for `r` (after the program).
pub fn args(r: &Request) -> Vec<String> {
    let mut a = vec![
        FLAG.to_string(),
        match r.job {
            Job::Install => "install",
            Job::Restore => "restore",
            Job::Check => "check",
        }
        .to_string(),
    ];
    if r.this_port {
        a.push("--this-port".into());
    }
    if r.message {
        a.push("--message".into());
    }
    if let Some(f) = &r.result {
        a.push("--result".into());
        a.push(f.to_string_lossy().into_owned());
    }
    a
}

/// How a run ended.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    pub code: i32,
    /// For the user (the result file, the message box).
    pub messages: Vec<String>,
    /// For the log: the path taken, the instances, the drivers before and
    /// after.
    pub log: Vec<String>,
}

impl Report {
    fn say(&mut self, m: impl Into<String>) {
        self.messages.push(m.into());
    }
    fn log(&mut self, l: impl Into<String>) {
        self.log.push(l.into());
    }
    fn end(mut self, code: i32) -> Report {
        self.code = code;
        self
    }

    /// The result file: messages, `LOG …` lines, then `EXIT <code>`.
    pub fn result_text(&self) -> String {
        let mut s = String::new();
        for m in &self.messages {
            s.push_str(m);
            s.push('\n');
        }
        for l in &self.log {
            s.push_str("LOG ");
            s.push_str(&l.replace(['\r', '\n'], " "));
            s.push('\n');
        }
        s.push_str(&format!("EXIT {}\n", self.code));
        s
    }
}

/// A result file read back: the last `EXIT` code, the messages, the log
/// lines.
pub fn read_result(text: &str) -> (Option<i32>, String, Vec<String>) {
    let mut log = Vec::new();
    let mut rest = Vec::new();
    for l in text.lines() {
        match l.strip_prefix("LOG ") {
            Some(x) => log.push(x.to_string()),
            None => rest.push(l),
        }
    }
    let (code, messages) = crate::driver::split_exit_marker(&rest.join("\n"));
    (code, messages, log)
}

/// How wdi-simple went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wdi {
    /// It ran and exited with this code (0 done; a libwdi error otherwise).
    Ran(i32),
    /// It isn't in the `driver\` folder.
    Missing,
    /// Windows wouldn't run it (Smart App Control, an application control
    /// policy, an antivirus).
    Blocked(String),
    /// It didn't start for another reason.
    Failed(String),
}

/// What the helper does to Windows (the real one in [`RealSys`]).
pub trait Sys {
    fn instances(&mut self) -> Result<Vec<Instance>, String>;
    /// Colorbox's process names, when it runs.
    fn colorbox(&mut self) -> Option<String>;
    /// Windows' own WinUSB on one instance: the steps taken.
    fn bind_winusb(&mut self, id: &str) -> Result<Vec<String>, String>;
    fn store_drivers(&mut self, id: &str) -> Result<Vec<Node>, String>;
    fn install_store_driver(&mut self, id: &str, node: &Node) -> Result<(), String>;
    fn remove(&mut self, id: &str) -> Result<(), String>;
    fn rescan(&mut self);
    /// The driver store's third-party packages: (`oem12.inf`, original name).
    fn packages(&mut self) -> Vec<(String, String)>;
    fn delete_package(&mut self, oem: &str) -> Result<(), String>;
    /// wdi-simple: make and install OpenDTF's WinUSB package.
    fn wdi(&mut self) -> Wdi;
    fn wait_ms(&mut self, ms: u64);
}

const COLORBOX_BUSY: &str = "Colorbox is running and holds the printer. Close it, then try again.";
const PLUG_IN_PORT: &str = "Plug the printer into the USB port you want to set, then try again.";
const STAGED: &str = "OpenDTF's driver is installed. It's used when you plug in the printer.";

fn is_winusb(svc: &Option<String>) -> bool {
    svc.as_deref()
        .is_some_and(|s| s.eq_ignore_ascii_case("winusb"))
}

fn is_lancelot(svc: &Option<String>) -> bool {
    svc.as_deref()
        .is_some_and(|s| s.to_ascii_lowercase().starts_with("cyusb"))
}

fn svc_name(svc: &Option<String>) -> &str {
    svc.as_deref().unwrap_or("none")
}

/// For the log: each instance, plugged in or not, with its driver.
fn listing(list: &[Instance]) -> String {
    if list.is_empty() {
        return "none".into();
    }
    list.iter()
        .map(|i| {
            format!(
                "{} ({}, {})",
                i.id,
                if i.present {
                    "plugged in"
                } else {
                    "not plugged in"
                },
                svc_name(&i.service)
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn present(list: &[Instance]) -> Vec<Instance> {
    list.iter().filter(|i| i.present).cloned().collect()
}

/// The plugged-in instances after a switch, re-read until `done` holds for
/// all of them (and at least one is plugged in) or `secs` pass.
fn settle(sys: &mut dyn Sys, secs: u64, done: impl Fn(&Instance) -> bool) -> Vec<Instance> {
    let mut now = Vec::new();
    for _ in 0..secs * 2 {
        now = sys.instances().map(|l| present(&l)).unwrap_or_default();
        if !now.is_empty() && now.iter().all(&done) {
            break;
        }
        sys.wait_ms(500);
    }
    now
}

/// The messages for a wdi-simple run that didn't succeed (`None`: it did).
fn wdi_failed(r: &mut Report, w: &Wdi, native: Option<&str>) -> Option<i32> {
    match w {
        Wdi::Ran(0) => None,
        Wdi::Ran(c) => {
            r.say(format!(
                "The printer driver couldn't be installed (code {c}). Close Colorbox, plug in the printer and try again."
            ));
            Some(*c)
        }
        Wdi::Blocked(e) => {
            r.say(format!(
                "Windows blocked OpenDTF's driver installer (wdi-simple.exe): {e}"
            ));
            Some(8)
        }
        Wdi::Missing | Wdi::Failed(_) => {
            let why = match (w, native) {
                (_, Some(n)) => n.to_string(),
                (Wdi::Failed(e), None) => e.clone(),
                _ => "wdi-simple.exe is missing".to_string(),
            };
            r.say(format!("The driver install stopped with an error: {why}"));
            Some(6)
        }
    }
}

/// Every-port coverage (the owner decides): `false` gives the printer's
/// plugged-in port(s) Windows' own WinUSB, and a port used later comes up
/// on the Lancelot driver (or none) with OpenDTF's Install driver… row;
/// `true` runs wdi-simple first outside "this port only", as before 1.14,
/// so OpenDTF's package covers every port, with Windows' own WinUSB as the
/// fallback when wdi-simple is missing or blocked.
pub const WDI_FIRST_FOR_ALL_PORTS: bool = false;

/// Install: the printer gets OpenDTF's driver (WinUSB).
pub fn install(sys: &mut dyn Sys, this_port: bool) -> Report {
    install_with(sys, this_port, WDI_FIRST_FOR_ALL_PORTS)
}

/// [`install`], choosing every-port coverage.
pub fn install_with(sys: &mut dyn Sys, this_port: bool, wdi_first: bool) -> Report {
    let mut r = Report::default();
    r.log(format!(
        "driver helper: install{}",
        if this_port { " (this port only)" } else { "" }
    ));
    if let Some(names) = sys.colorbox() {
        r.log(format!("Colorbox is running: {names}"));
        r.say(COLORBOX_BUSY);
        return r.end(3);
    }
    let before = match sys.instances() {
        Ok(l) => l,
        Err(e) => {
            r.say(format!("The driver install stopped with an error: {e}"));
            return r.end(6);
        }
    };
    r.log(format!("before: {}", listing(&before)));
    let plugged = present(&before);
    if plugged.is_empty() {
        if this_port {
            r.say(PLUG_IN_PORT);
            return r.end(5);
        }
        // Windows' own driver goes on a plugged-in printer only: OpenDTF's
        // package waits in the driver store instead.
        r.log("path: wdi-simple (the printer isn't plugged in)");
        let w = sys.wdi();
        r.log(format!("wdi-simple: {w:?}"));
        if w == Wdi::Missing {
            r.say(PLUG_IN_PORT);
            return r.end(5);
        }
        if let Some(c) = wdi_failed(&mut r, &w, None) {
            return r.end(c);
        }
        r.say(STAGED);
        return r.end(4);
    }
    let mut failed: Option<String> = None;
    let mut wdi_done = false;
    if wdi_first && !this_port {
        r.log("path: wdi-simple (every port)");
        let w = sys.wdi();
        r.log(format!("wdi-simple: {w:?}"));
        match w {
            Wdi::Ran(0) => wdi_done = true,
            // Blocked or missing: Windows' own WinUSB instead (this port).
            Wdi::Missing | Wdi::Blocked(_) | Wdi::Failed(_) => {}
            Wdi::Ran(_) => {
                let c = wdi_failed(&mut r, &w, None).unwrap_or(6);
                return r.end(c);
            }
        }
    }
    let targets: Vec<Instance> = if wdi_done {
        Vec::new()
    } else {
        plugged
            .iter()
            .filter(|i| !is_winusb(&i.service))
            .cloned()
            .collect()
    };
    for i in &targets {
        r.log(format!(
            "path: Windows' own WinUSB (winusb.inf) on {}, driver before: {}",
            i.id,
            svc_name(&i.service)
        ));
        match sys.bind_winusb(&i.id) {
            Ok(steps) => r.log(format!("bound {}: {}", i.id, steps.join("; "))),
            Err(e) => {
                r.log(format!("Windows' own WinUSB failed on {}: {e}", i.id));
                failed.get_or_insert(e);
            }
        }
    }
    if let Some(native) = &failed
        && wdi_first
    {
        // wdi-simple already didn't run.
        r.say(format!(
            "The driver install stopped with an error: {native}"
        ));
        return r.end(6);
    }
    if let Some(native) = &failed {
        r.log("path: wdi-simple (fallback)");
        let w = sys.wdi();
        r.log(format!("wdi-simple: {w:?}"));
        if let Some(c) = wdi_failed(&mut r, &w, Some(native)) {
            return r.end(c);
        }
    }
    let after = settle(sys, 15, |i| is_winusb(&i.service));
    r.log(format!("after: {}", listing(&after)));
    if !after.is_empty() && after.iter().all(|i| is_winusb(&i.service)) {
        r.say(if this_port {
            "This USB port now uses OpenDTF's driver. The printer's other ports keep theirs."
        } else {
            "The printer now uses OpenDTF's driver. To print from Colorbox again, switch back in Settings > Printers > M1630 > USB driver."
        });
        return r.end(0);
    }
    if after.is_empty() {
        r.say(STAGED);
        return r.end(4);
    }
    r.say(if this_port {
        "OpenDTF's driver is installed, but this port didn't switch. Close Colorbox, replug the printer and try again."
    } else {
        "OpenDTF's driver is installed, but the printer didn't switch. Close Colorbox, then use Settings > Printers > M1630 > USB driver > Use with OpenDTF."
    });
    r.end(2)
}

/// Install the Lancelot driver on one instance: `Ok(false)` when the store
/// has none.
fn to_lancelot(sys: &mut dyn Sys, r: &mut Report, id: &str) -> Result<bool, String> {
    let nodes = sys.store_drivers(id)?;
    r.log(format!(
        "store drivers for {id}: [{}]",
        nodes
            .iter()
            .map(Node::describe)
            .collect::<Vec<_>>()
            .join(", ")
    ));
    let Some(i) = pick_lancelot(&nodes) else {
        return Ok(false);
    };
    sys.install_store_driver(id, &nodes[i])?;
    r.log(format!("installed {} on {id}", nodes[i].describe()));
    Ok(true)
}

/// OpenDTF's old driver packages (made by wdi-simple), never another's.
fn our_packages(sys: &mut dyn Sys) -> Vec<String> {
    sys.packages()
        .into_iter()
        .filter(|(_, orig)| orig.eq_ignore_ascii_case("opendtf_printer.inf"))
        .map(|(oem, _)| oem)
        .collect()
}

/// Check: 10 when there is something to switch back, else 0.
pub fn check(sys: &mut dyn Sys) -> Report {
    let mut r = Report::default();
    let list = sys.instances().unwrap_or_default();
    let ours = our_packages(sys);
    r.log(format!(
        "driver helper: check: {}; OpenDTF packages: {}",
        listing(&list),
        if ours.is_empty() {
            "none".to_string()
        } else {
            ours.join(", ")
        }
    ));
    let something = !ours.is_empty() || list.iter().any(|i| is_winusb(&i.service));
    r.end(if something { 10 } else { 0 })
}

/// Restore: the printer goes back to the Lancelot driver.
pub fn restore(sys: &mut dyn Sys, this_port: bool) -> Report {
    let mut r = Report::default();
    r.log(format!(
        "driver helper: restore{}",
        if this_port { " (this port only)" } else { "" }
    ));
    let before = match sys.instances() {
        Ok(l) => l,
        Err(e) => {
            r.say(format!("The driver switch stopped with an error: {e}"));
            return r.end(6);
        }
    };
    r.log(format!("before: {}", listing(&before)));
    let plugged = present(&before);
    if this_port {
        if plugged.is_empty() {
            r.say(PLUG_IN_PORT);
            return r.end(5);
        }
        r.log("path: Lancelot driver from the driver store (this port only)");
        for i in plugged.iter().filter(|i| !is_lancelot(&i.service)) {
            match to_lancelot(sys, &mut r, &i.id) {
                Ok(true) => {}
                Ok(false) => {
                    r.say("The Lancelot driver isn't installed on this PC, so this port can't use it. Install it from Colorbox's USB_Driver folder.");
                    return r.end(1);
                }
                Err(e) => r.log(format!("Lancelot driver failed on {}: {e}", i.id)),
            }
        }
        let after = settle(sys, 10, |i| is_lancelot(&i.service));
        r.log(format!("after: {}", listing(&after)));
        if !after.is_empty() && after.iter().all(|i| is_lancelot(&i.service)) {
            r.say("This USB port uses the Lancelot driver again: Colorbox can print on it. The printer's other ports keep their drivers.");
            return r.end(0);
        }
        r.say(format!(
            "This port didn't switch to the Lancelot driver (driver now {}). Unplug the printer, plug it back in and try again.",
            after
                .first()
                .map_or("none", |i| svc_name(&i.service))
        ));
        return r.end(1);
    }
    r.log("path: Lancelot driver from the driver store (all ports)");
    let was_winusb = before.iter().any(|i| is_winusb(&i.service));
    for i in plugged.iter().filter(|i| !is_lancelot(&i.service)) {
        match to_lancelot(sys, &mut r, &i.id) {
            Ok(true) => {}
            // No Lancelot driver: set the printer up afresh (no driver,
            // or the best one Windows has) instead of leaving WinUSB on it.
            Ok(false) if is_winusb(&i.service) => match sys.remove(&i.id) {
                Ok(()) => r.log(format!("no Lancelot driver in the store; removed {}", i.id)),
                Err(e) => r.log(format!("couldn't remove {}: {e}", i.id)),
            },
            Ok(false) => {}
            Err(e) => r.log(format!("Lancelot driver failed on {}: {e}", i.id)),
        }
    }
    let ours = our_packages(sys);
    for oem in &ours {
        match sys.delete_package(oem) {
            Ok(()) => r.log(format!("deleted OpenDTF's package {oem}")),
            Err(e) => r.log(format!("couldn't delete {oem}: {e}")),
        }
    }
    // Unplugged ports still on WinUSB: Windows would reuse that setup.
    for i in before
        .iter()
        .filter(|i| !i.present && is_winusb(&i.service))
    {
        match sys.remove(&i.id) {
            Ok(()) => r.log(format!("cleared unplugged port {}", i.id)),
            Err(e) => r.log(format!("couldn't clear {}: {e}", i.id)),
        }
    }
    sys.rescan();
    let after = if plugged.is_empty() {
        Vec::new()
    } else {
        settle(sys, 10, |i| !is_winusb(&i.service))
    };
    r.log(format!("after: {}", listing(&after)));
    let now = after.first().map(|i| i.service.clone());
    let (code, msg) = match &now {
        _ if ours.is_empty() && !was_winusb => (
            0,
            "OpenDTF's printer driver isn't installed, so there is nothing to switch back.",
        ),
        Some(s) if is_lancelot(s) => (
            0,
            "The printer uses the Lancelot driver again: Colorbox can print. OpenDTF can't reach the printer until you switch back (OpenDTF Settings > Printers > M1630 > USB driver > Use with OpenDTF).",
        ),
        None => (
            0,
            "OpenDTF's printer driver was removed. When you plug in the printer, Windows uses the Lancelot driver if it's installed.",
        ),
        Some(s) if is_winusb(s) => (
            1,
            "The printer still uses OpenDTF's driver. Unplug the printer, plug it back in and try again.",
        ),
        Some(_) => (
            1,
            "OpenDTF's printer driver was removed, but the Lancelot driver isn't installed on this PC. Reinstall it from the printer's driver package (the USB_Driver folder of the Colorbox software).",
        ),
    };
    r.say(msg);
    r.end(code)
}

/// The real thing, through `opendtf_win` (fails with "not available" off
/// Windows).
pub struct RealSys;

impl Sys for RealSys {
    fn instances(&mut self) -> Result<Vec<Instance>, String> {
        opendtf_win::install::instances(VID, PID).map_err(|e| e.to_string())
    }

    fn colorbox(&mut self) -> Option<String> {
        crate::driver::colorbox_running().ok().flatten()
    }

    fn bind_winusb(&mut self, id: &str) -> Result<Vec<String>, String> {
        let b = opendtf_win::install::bind_inbox_winusb(id).map_err(|e| e.to_string())?;
        let mut steps = b.steps;
        if b.reboot {
            steps.push("Windows wants a restart to finish".into());
        }
        Ok(steps)
    }

    fn store_drivers(&mut self, id: &str) -> Result<Vec<Node>, String> {
        opendtf_win::install::store_drivers(id).map_err(|e| e.to_string())
    }

    fn install_store_driver(&mut self, id: &str, node: &Node) -> Result<(), String> {
        opendtf_win::install::install_store_driver(id, node)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn remove(&mut self, id: &str) -> Result<(), String> {
        opendtf_win::install::remove_instance(id).map_err(|e| e.to_string())
    }

    fn rescan(&mut self) {
        let _ = opendtf_win::install::rescan();
    }

    fn packages(&mut self) -> Vec<(String, String)> {
        opendtf_win::install::oem_packages().unwrap_or_default()
    }

    fn delete_package(&mut self, oem: &str) -> Result<(), String> {
        opendtf_win::install::delete_package(oem).map_err(|e| e.to_string())
    }

    fn wdi(&mut self) -> Wdi {
        let Some(exe) = crate::driver::driver_folder().map(|d| d.join("wdi-simple.exe")) else {
            return Wdi::Missing;
        };
        if !exe.is_file() {
            return Wdi::Missing;
        }
        let dest = std::env::temp_dir().join("opendtf-usb-driver");
        let run = std::process::Command::new(&exe)
            .args([
                "--name",
                "DTF printer (OpenDTF)",
                "--manufacturer",
                "OpenDTF",
            ])
            .args(["--vid", "0x04B4", "--pid", "0x00F1", "--type", "0"])
            .args(["--inf", "opendtf_printer.inf", "--dest"])
            .arg(&dest)
            .args(["--timeout", "120000", "--progressbar"])
            .status();
        let _ = std::fs::remove_dir_all(&dest);
        match run {
            Ok(s) => Wdi::Ran(s.code().unwrap_or(-1)),
            // 4551 an application control policy (Smart App Control,
            // WDAC), 1260 a software restriction policy, 225/226 an
            // antivirus.
            Err(e) if matches!(e.raw_os_error(), Some(4551 | 1260 | 225 | 226)) => {
                Wdi::Blocked(e.to_string())
            }
            Err(e) => Wdi::Failed(e.to_string()),
        }
    }

    fn wait_ms(&mut self, ms: u64) {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
}

/// `%ProgramData%\OpenDTF\driver.log`: every run, also from the setup.
fn append_machine_log(r: &Report) {
    let Some(dir) = std::env::var_os("ProgramData").map(|p| PathBuf::from(p).join("OpenDTF"))
    else {
        return;
    };
    let _ = std::fs::create_dir_all(&dir);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut text = String::new();
    for l in r.log.iter().chain(&r.messages) {
        text.push_str(&format!("{stamp} {l}\n"));
    }
    text.push_str(&format!("{stamp} exit {}\n", r.code));
    use std::io::Write;
    let path = dir.join("driver.log");
    // A new log starts with a UTF-8 byte order mark, so Windows PowerShell
    // 5.1 reads device names in other languages right.
    let new = !path.exists();
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        if new {
            let _ = f.write_all(b"\xEF\xBB\xBF");
        }
        let _ = f.write_all(text.as_bytes());
    }
}

/// `OpenDTF.exe --driver-helper …`: the exit code.
pub fn run_cli(args: &[String]) -> i32 {
    let req = match parse(args) {
        Ok(r) => r,
        Err(e) => {
            let r = Report {
                code: 6,
                messages: vec![format!("The driver install stopped with an error: {e}")],
                log: vec![format!("driver helper: bad command line {args:?}")],
            };
            append_machine_log(&r);
            return r.code;
        }
    };
    let mut sys = RealSys;
    let r = match req.job {
        Job::Install => install(&mut sys, req.this_port),
        Job::Restore => restore(&mut sys, req.this_port),
        // Read-only and frequent (each uninstall): not logged to the file.
        Job::Check => return check(&mut sys).code,
    };
    if let Some(f) = &req.result {
        let _ = std::fs::write(f, r.result_text());
    }
    append_machine_log(&r);
    if req.message {
        opendtf_win::install::message(&r.messages.join("\n\n"), r.code != 0);
    }
    r.code
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID7: &str = "USB\\VID_04B4&PID_00F1\\5&2C1B&0&7";
    const ID3: &str = "USB\\VID_04B4&PID_00F1\\5&2C1B&0&3";

    fn inst(id: &str, present: bool, svc: Option<&str>) -> Instance {
        Instance {
            id: id.into(),
            present,
            service: svc.map(str::to_string),
            class: String::new(),
            location_info: String::new(),
            location_path: String::new(),
        }
    }

    fn lancelot_node() -> Node {
        Node {
            description: "Cypress FX3 USB StreamerExample Device".into(),
            provider: "Cypress".into(),
            inf: "C:\\Windows\\INF\\oem4.inf".into(),
            original_inf: "cyusb3.inf".into(),
            hardware_id: "USB\\VID_04B4&PID_00F1".into(),
            ..Node::default()
        }
    }

    /// A Windows in memory: binds change the instances' services.
    #[derive(Default)]
    struct FakeSys {
        list: Vec<Instance>,
        colorbox: bool,
        bind_fails: bool,
        /// The bind "works" but Windows keeps the old driver.
        bind_sticks: bool,
        lancelot_in_store: bool,
        packages: Vec<(String, String)>,
        wdi: Option<Wdi>,
        calls: Vec<String>,
    }

    impl FakeSys {
        fn set(&mut self, id: &str, svc: Option<&str>) {
            if let Some(i) = self.list.iter_mut().find(|i| i.id == id) {
                i.service = svc.map(str::to_string);
            }
        }
    }

    impl Sys for FakeSys {
        fn instances(&mut self) -> Result<Vec<Instance>, String> {
            Ok(self.list.clone())
        }
        fn colorbox(&mut self) -> Option<String> {
            self.calls.push("colorbox".into());
            self.colorbox.then(|| "Colorbox".into())
        }
        fn bind_winusb(&mut self, id: &str) -> Result<Vec<String>, String> {
            self.calls.push(format!("bind {id}"));
            if self.bind_fails {
                return Err("winusb.inf offers no WinUsb Device".into());
            }
            if !self.bind_sticks {
                self.set(id, Some("WinUSB"));
            }
            Ok(vec!["installed \"WinUsb Device\"".into()])
        }
        fn store_drivers(&mut self, id: &str) -> Result<Vec<Node>, String> {
            self.calls.push(format!("store {id}"));
            Ok(if self.lancelot_in_store {
                vec![lancelot_node()]
            } else {
                Vec::new()
            })
        }
        fn install_store_driver(&mut self, id: &str, node: &Node) -> Result<(), String> {
            self.calls
                .push(format!("install {} on {id}", node.original_inf));
            self.set(id, Some("CYUSB3"));
            Ok(())
        }
        fn remove(&mut self, id: &str) -> Result<(), String> {
            self.calls.push(format!("remove {id}"));
            // A plugged-in one comes back with no driver; an unplugged one
            // is gone.
            self.list.retain(|i| i.id != id || i.present);
            self.set(id, None);
            Ok(())
        }
        fn rescan(&mut self) {
            self.calls.push("rescan".into());
        }
        fn packages(&mut self) -> Vec<(String, String)> {
            self.packages.clone()
        }
        fn delete_package(&mut self, oem: &str) -> Result<(), String> {
            self.calls.push(format!("delete {oem}"));
            Ok(())
        }
        fn wdi(&mut self) -> Wdi {
            self.calls.push("wdi".into());
            let w = self.wdi.clone().unwrap_or(Wdi::Missing);
            if w == Wdi::Ran(0) {
                let ids: Vec<String> = self
                    .list
                    .iter()
                    .filter(|i| i.present)
                    .map(|i| i.id.clone())
                    .collect();
                for id in ids {
                    self.set(&id, Some("WinUSB"));
                }
            }
            w
        }
        fn wait_ms(&mut self, _ms: u64) {}
    }

    fn logged(r: &Report, part: &str) -> bool {
        r.log.iter().any(|l| l.contains(part))
    }

    #[test]
    fn the_command_line_reads_back() {
        let r = Request {
            job: Job::Install,
            this_port: true,
            result: Some(PathBuf::from("C:\\Temp dir\\r.txt")),
            message: false,
        };
        let a = args(&r);
        assert_eq!(a[0], FLAG);
        assert_eq!(parse(&a[1..]), Ok(r));
        assert_eq!(
            parse(&["restore".into(), "--message".into()]).map(|r| (r.job, r.message)),
            Ok((Job::Restore, true))
        );
        assert!(parse(&["uninstall".into()]).is_err());
        assert!(parse(&["install".into(), "--result".into()]).is_err());
        assert!(parse(&["install".into(), "-ThisPortOnly".into()]).is_err());
        assert!(parse(&[]).is_err());
    }

    #[test]
    fn the_result_file_carries_messages_log_and_code() {
        let r = Report {
            code: -9,
            messages: vec!["one".into(), "two".into()],
            log: vec!["path: x\ny".into()],
        };
        let (code, messages, log) = read_result(&r.result_text());
        assert_eq!(code, Some(-9));
        assert_eq!(messages, "one\ntwo");
        assert_eq!(log, vec!["path: x y".to_string()]);
    }

    #[test]
    fn install_from_lancelot_binds_windows_own_winusb() {
        let mut s = FakeSys {
            list: vec![
                inst(ID7, true, Some("CYUSB3")),
                inst(ID3, false, Some("CYUSB3")),
            ],
            ..FakeSys::default()
        };
        let r = install(&mut s, false);
        assert_eq!(r.code, 0, "{r:?}");
        assert_eq!(s.calls, vec!["colorbox".to_string(), format!("bind {ID7}")]);
        assert!(logged(
            &r,
            "path: Windows' own WinUSB (winusb.inf) on USB\\VID_04B4&PID_00F1\\5&2C1B&0&7, driver before: CYUSB3"
        ));
        assert!(logged(
            &r,
            "after: USB\\VID_04B4&PID_00F1\\5&2C1B&0&7 (plugged in, WinUSB)"
        ));
        assert!(r.messages[0].starts_with("The printer now uses OpenDTF's driver"));
    }

    #[test]
    fn install_on_an_unknown_device_and_on_winusb_already() {
        let mut s = FakeSys {
            list: vec![inst(ID7, true, None)],
            ..FakeSys::default()
        };
        assert_eq!(install(&mut s, false).code, 0);
        assert!(s.calls.contains(&format!("bind {ID7}")));
        // Already on WinUSB: nothing to bind.
        s.calls.clear();
        assert_eq!(install(&mut s, false).code, 0);
        assert_eq!(s.calls, vec!["colorbox".to_string()]);
    }

    #[test]
    fn colorbox_stops_the_install_before_anything_changes() {
        let mut s = FakeSys {
            list: vec![inst(ID7, true, Some("CYUSB3"))],
            colorbox: true,
            ..FakeSys::default()
        };
        let r = install(&mut s, false);
        assert_eq!(r.code, 3);
        assert_eq!(r.messages, vec![COLORBOX_BUSY.to_string()]);
        assert_eq!(s.calls, vec!["colorbox".to_string()]);
    }

    #[test]
    fn a_failed_bind_falls_back_to_wdi_simple_and_says_so() {
        let mut s = FakeSys {
            list: vec![inst(ID7, true, Some("CYUSB3"))],
            bind_fails: true,
            wdi: Some(Wdi::Ran(0)),
            ..FakeSys::default()
        };
        let r = install(&mut s, false);
        assert_eq!(r.code, 0, "{r:?}");
        assert!(logged(&r, "Windows' own WinUSB failed"));
        assert!(logged(&r, "path: wdi-simple (fallback)"));
        // No wdi-simple: the native error is the message.
        let mut s = FakeSys {
            list: vec![inst(ID7, true, Some("CYUSB3"))],
            bind_fails: true,
            ..FakeSys::default()
        };
        let r = install(&mut s, false);
        assert_eq!(r.code, 6);
        assert_eq!(
            r.messages,
            vec![
                "The driver install stopped with an error: winusb.inf offers no WinUsb Device"
                    .to_string()
            ]
        );
        // Blocked and libwdi errors keep their codes.
        for (w, code) in [(Wdi::Blocked("blocked".into()), 8), (Wdi::Ran(-9), -9)] {
            let mut s = FakeSys {
                list: vec![inst(ID7, true, Some("CYUSB3"))],
                bind_fails: true,
                wdi: Some(w),
                ..FakeSys::default()
            };
            assert_eq!(install(&mut s, false).code, code);
        }
    }

    #[test]
    fn a_bind_windows_ignores_ends_as_not_switched() {
        let mut s = FakeSys {
            list: vec![inst(ID7, true, Some("CYUSB3"))],
            bind_sticks: true,
            ..FakeSys::default()
        };
        assert_eq!(install(&mut s, false).code, 2);
        assert_eq!(install(&mut s, true).code, 2);
    }

    #[test]
    fn an_unplugged_printer_stages_the_package_or_asks_for_the_printer() {
        let mut s = FakeSys {
            list: vec![inst(ID7, false, Some("CYUSB3"))],
            wdi: Some(Wdi::Ran(0)),
            ..FakeSys::default()
        };
        let r = install(&mut s, false);
        assert_eq!(r.code, 4);
        assert!(logged(
            &r,
            "path: wdi-simple (the printer isn't plugged in)"
        ));
        // This port only: there's no port.
        let r = install(&mut s, true);
        assert_eq!((r.code, r.messages[0].as_str()), (5, PLUG_IN_PORT));
        // No wdi-simple: plug the printer in.
        let mut s = FakeSys::default();
        assert_eq!(install(&mut s, false).code, 5);
    }

    #[test]
    fn this_port_only_binds_the_plugged_in_port() {
        let mut s = FakeSys {
            list: vec![
                inst(ID3, false, Some("CYUSB3")),
                inst(ID7, true, Some("CYUSB3")),
            ],
            ..FakeSys::default()
        };
        let r = install(&mut s, true);
        assert_eq!(r.code, 0);
        assert!(r.messages[0].starts_with("This USB port now uses OpenDTF's driver"));
        assert_eq!(s.list[0].service.as_deref(), Some("CYUSB3"));
    }

    #[test]
    fn restore_puts_the_lancelot_driver_back_and_cleans_up() {
        let mut s = FakeSys {
            list: vec![
                inst(ID7, true, Some("WinUSB")),
                inst(ID3, false, Some("WinUSB")),
            ],
            lancelot_in_store: true,
            packages: vec![
                ("oem4.inf".into(), "cyusb3.inf".into()),
                ("oem7.inf".into(), "opendtf_printer.inf".into()),
            ],
            ..FakeSys::default()
        };
        let r = restore(&mut s, false);
        assert_eq!(r.code, 0, "{r:?}");
        assert!(r.messages[0].starts_with("The printer uses the Lancelot driver again"));
        assert_eq!(
            s.calls,
            vec![
                format!("store {ID7}"),
                format!("install cyusb3.inf on {ID7}"),
                "delete oem7.inf".to_string(),
                format!("remove {ID3}"),
                "rescan".to_string(),
            ]
        );
        assert!(logged(
            &r,
            "installed \"Cypress FX3 USB StreamerExample Device\" (Cypress, oem4.inf = cyusb3.inf)"
        ));
    }

    #[test]
    fn restore_without_the_lancelot_driver_says_so() {
        let mut s = FakeSys {
            list: vec![inst(ID7, true, Some("WinUSB"))],
            ..FakeSys::default()
        };
        let r = restore(&mut s, false);
        assert_eq!(r.code, 1);
        assert!(r.messages[0].contains("the Lancelot driver isn't installed on this PC"));
        assert!(s.calls.contains(&format!("remove {ID7}")));
        // This port only.
        let mut s = FakeSys {
            list: vec![inst(ID7, true, Some("WinUSB"))],
            ..FakeSys::default()
        };
        let r = restore(&mut s, true);
        assert_eq!(r.code, 1);
        assert!(r.messages[0].starts_with("The Lancelot driver isn't installed on this PC"));
    }

    #[test]
    fn restore_with_nothing_to_do_or_no_printer() {
        let mut s = FakeSys {
            list: vec![inst(ID7, true, Some("CYUSB3"))],
            ..FakeSys::default()
        };
        let r = restore(&mut s, false);
        assert_eq!(r.code, 0);
        assert!(r.messages[0].contains("nothing to switch back"));
        // Unplugged, on WinUSB: cleared; Windows picks the driver later.
        let mut s = FakeSys {
            list: vec![inst(ID7, false, Some("WinUSB"))],
            ..FakeSys::default()
        };
        let r = restore(&mut s, false);
        assert_eq!(r.code, 0);
        assert!(
            r.messages[0].starts_with("OpenDTF's printer driver was removed. When you plug in")
        );
        assert_eq!(restore(&mut s, true).code, 5);
    }

    #[test]
    fn this_port_restore_leaves_the_other_ports() {
        let mut s = FakeSys {
            list: vec![
                inst(ID3, false, Some("WinUSB")),
                inst(ID7, true, Some("WinUSB")),
            ],
            lancelot_in_store: true,
            packages: vec![("oem7.inf".into(), "opendtf_printer.inf".into())],
            ..FakeSys::default()
        };
        let r = restore(&mut s, true);
        assert_eq!(r.code, 0);
        assert_eq!(s.list[0].service.as_deref(), Some("WinUSB"));
        assert!(
            !s.calls
                .iter()
                .any(|c| c.starts_with("delete") || c.starts_with("remove"))
        );
    }

    #[test]
    fn every_port_coverage_runs_wdi_first_and_falls_back_to_windows_own() {
        let mut s = FakeSys {
            list: vec![inst(ID7, true, Some("CYUSB3"))],
            wdi: Some(Wdi::Ran(0)),
            ..FakeSys::default()
        };
        let r = install_with(&mut s, false, true);
        assert_eq!(r.code, 0);
        assert_eq!(s.calls, vec!["colorbox".to_string(), "wdi".to_string()]);
        assert!(logged(&r, "path: wdi-simple (every port)"));
        // Blocked: Windows' own WinUSB on the plugged-in port.
        let mut s = FakeSys {
            list: vec![inst(ID7, true, Some("CYUSB3"))],
            wdi: Some(Wdi::Blocked("policy".into())),
            ..FakeSys::default()
        };
        assert_eq!(install_with(&mut s, false, true).code, 0);
        assert!(s.calls.contains(&format!("bind {ID7}")));
        // This port only never runs wdi-simple first.
        let mut s = FakeSys {
            list: vec![inst(ID7, true, Some("CYUSB3"))],
            wdi: Some(Wdi::Ran(0)),
            ..FakeSys::default()
        };
        assert_eq!(install_with(&mut s, true, true).code, 0);
        assert!(!s.calls.contains(&"wdi".to_string()));
    }

    #[test]
    fn check_finds_something_to_switch_back() {
        let mut s = FakeSys {
            list: vec![inst(ID7, true, Some("CYUSB3"))],
            ..FakeSys::default()
        };
        assert_eq!(check(&mut s).code, 0);
        s.packages = vec![("oem45.inf".into(), "opendtf_printer.inf".into())];
        assert_eq!(check(&mut s).code, 10);
        s.packages.clear();
        s.list.push(inst(ID3, false, Some("WinUSB")));
        assert_eq!(check(&mut s).code, 10);
        // Changes nothing.
        assert!(s.calls.is_empty());
    }

    /// Off Windows the real helper fails cleanly (no window, an error code).
    #[cfg(not(windows))]
    #[test]
    fn elsewhere_the_real_helper_stops_with_an_error() {
        let r = install(&mut RealSys, false);
        assert_eq!(r.code, 6);
        assert!(r.messages[0].starts_with("The driver install stopped with an error"));
    }
}
