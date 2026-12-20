//! Windows: which USB driver the printer uses, and switching it between
//! OpenDTF's (WinUSB) and the Lancelot driver (Cypress CyUSB3, which Colorbox
//! needs). A printer has one driver at a time, so only one of the two programs
//! can reach it.
//!
//! The switch runs the scripts the installer puts in `driver\` next to
//! `OpenDTF.exe` (`install-driver.ps1`, `restore-vendor-driver.ps1`); each
//! asks for administrator rights itself. Reading the driver needs no rights.
//! Both run on a background thread; the UI reads [`snapshot`].

use std::path::PathBuf;
use std::sync::Mutex;

/// The printer's driver, as Windows reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriverKind {
    /// WinUSB: OpenDTF can print (Colorbox can't).
    OpenDtf,
    /// The Lancelot driver (CyUSB3): Colorbox can print (OpenDTF can't).
    Lancelot,
    /// Some other driver service.
    Other(String),
    /// Plugged in without a driver.
    NoDriver,
    /// Not plugged in (or switched off).
    NotPlugged,
}

impl DriverKind {
    pub fn describe(&self) -> String {
        match self {
            Self::OpenDtf => "OpenDTF (WinUSB): OpenDTF can print".into(),
            Self::Lancelot => "Lancelot (CyUSB3): Colorbox can print".into(),
            Self::Other(s) => format!("{s} (not OpenDTF's or Lancelot's)"),
            Self::NoDriver => "No driver installed".into(),
            Self::NotPlugged => "Printer not plugged in or switched off".into(),
        }
    }
}

/// Which way to switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    OpenDtf,
    Lancelot,
}

impl Target {
    fn script(self) -> &'static str {
        match self {
            Self::OpenDtf => "install-driver.ps1",
            Self::Lancelot => "restore-vendor-driver.ps1",
        }
    }
}

/// What the UI shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DriverState {
    /// The last answer (`None` = not asked yet, or the query failed).
    pub kind: Option<DriverKind>,
    /// A query is running.
    pub querying: bool,
    /// A switch is running.
    pub switching: Option<Target>,
    /// The outcome of the last switch.
    pub note: Option<String>,
    /// The state was asked for at least once.
    asked: bool,
    /// When the last query finished (for the re-check while the printer isn't
    /// on OpenDTF's driver).
    last_query: Option<std::time::Instant>,
}

/// While the printer isn't on OpenDTF's driver, look again this often, so a
/// switch that finishes late (Windows binds the driver seconds after the
/// installer, or after Colorbox lets go) shows up without a restart.
pub const RECHECK_EVERY: std::time::Duration = std::time::Duration::from_secs(3);

/// Whether to ask Windows again now: not while a query or a switch runs, and
/// only while the printer isn't on OpenDTF's driver.
pub fn should_recheck(
    kind: Option<&DriverKind>,
    busy: bool,
    since_last: Option<std::time::Duration>,
) -> bool {
    !busy
        && !matches!(kind, Some(DriverKind::OpenDtf))
        && since_last.is_none_or(|d| d >= RECHECK_EVERY)
}

static STATE: Mutex<DriverState> = Mutex::new(DriverState {
    kind: None,
    querying: false,
    switching: None,
    note: None,
    asked: false,
    last_query: None,
});
static WAKER: std::sync::OnceLock<rune::Waker> = std::sync::OnceLock::new();
/// Screenshot scenes: show the Windows section on any OS, with an example
/// state and no queries or switches.
static DEMO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Screenshot scenes only: the printer on the Lancelot driver, ready to switch.
pub fn demo() {
    DEMO.store(true, std::sync::atomic::Ordering::Relaxed);
    with(|s| {
        *s = DriverState {
            kind: Some(DriverKind::Lancelot),
            asked: true,
            ..DriverState::default()
        }
    });
}

/// The Windows driver section is shown (on Windows, or in a demo scene).
pub fn shown() -> bool {
    cfg!(windows) || is_demo()
}

fn is_demo() -> bool {
    DEMO.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn set_waker(w: rune::Waker) {
    let _ = WAKER.set(w);
}

fn wake() {
    if let Some(w) = WAKER.get() {
        w();
    }
}

fn with<R>(f: impl FnOnce(&mut DriverState) -> R) -> R {
    f(&mut STATE.lock().unwrap_or_else(|p| p.into_inner()))
}

/// The current state; asks Windows the first time (in the background), and
/// again every [`RECHECK_EVERY`] while the printer isn't on OpenDTF's driver.
pub fn snapshot() -> DriverState {
    let first = with(|s| !std::mem::replace(&mut s.asked, true));
    let again = !first
        && !is_demo()
        && with(|s| {
            should_recheck(
                s.kind.as_ref(),
                s.querying || s.switching.is_some(),
                s.last_query.map(|t| t.elapsed()),
            )
        });
    if first || again {
        refresh();
    }
    with(|s| s.clone())
}

/// Ask Windows again which driver the printer uses.
pub fn refresh() {
    if is_demo() {
        return;
    }
    let start = with(|s| !std::mem::replace(&mut s.querying, true));
    if !start {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("opendtf-driver-query".into())
        .spawn(|| {
            let kind = query();
            let again = !matches!(kind, Some(DriverKind::OpenDtf));
            with(|s| {
                s.kind = kind;
                s.querying = false;
                s.last_query = Some(std::time::Instant::now());
            });
            wake();
            // Not on OpenDTF's driver yet: redraw after the interval so a
            // visible Connection page asks again (nothing is asked while it's
            // hidden: only `snapshot` starts a query).
            if again {
                std::thread::sleep(RECHECK_EVERY);
                wake();
            }
        });
    if spawned.is_err() {
        with(|s| s.querying = false);
    }
}

/// The folder with the driver scripts, when this is an installed build
/// (`driver\` next to the executable). `None` in dev builds and off Windows.
pub fn scripts_dir() -> Option<PathBuf> {
    if is_demo() {
        return Some(PathBuf::from("driver"));
    }
    if !cfg!(windows) {
        return None;
    }
    let dir = std::env::current_exe().ok()?.parent()?.join("driver");
    [Target::OpenDtf, Target::Lancelot]
        .iter()
        .all(|t| dir.join(t.script()).is_file())
        .then_some(dir)
}

/// The switch buttons can run.
pub fn can_switch() -> bool {
    scripts_dir().is_some() && with(|s| s.switching.is_none())
}

/// Switch the printer's driver (asks for administrator rights). The caller
/// lets go of the printer first; `done` runs after, on the worker thread, so
/// it can look again.
pub fn switch(to: Target, done: impl FnOnce() + Send + 'static) {
    if is_demo() {
        return;
    }
    let Some(dir) = scripts_dir() else { return };
    let start = with(|s| {
        if s.switching.is_some() {
            return false;
        }
        s.switching = Some(to);
        s.note = None;
        true
    });
    if !start {
        return;
    }
    let script = dir.join(to.script());
    let spawned = std::thread::Builder::new()
        .name("opendtf-driver-switch".into())
        .spawn(move || {
            let code = run_script(&script);
            let kind = query();
            let note = outcome(to, code, kind.as_ref());
            with(|s| {
                s.kind = kind;
                s.switching = None;
                s.note = Some(note);
                s.last_query = Some(std::time::Instant::now());
            });
            done();
            wake();
        });
    if spawned.is_err() {
        with(|s| s.switching = None);
    }
}

/// The line shown after a switch, from the script's exit code (`None` = it
/// couldn't run) and the driver Windows reports now.
pub fn outcome(to: Target, code: Option<i32>, now: Option<&DriverKind>) -> String {
    match (to, now) {
        (Target::OpenDtf, Some(DriverKind::OpenDtf)) => {
            "Switched: the printer uses OpenDTF's driver. Colorbox can't print until you switch back."
                .into()
        }
        (Target::Lancelot, Some(DriverKind::Lancelot)) => {
            "Switched: the printer uses the Lancelot driver, so Colorbox can print. OpenDTF can't reach it until you switch back."
                .into()
        }
        (Target::OpenDtf, Some(DriverKind::NotPlugged)) if code == Some(0) => {
            "OpenDTF's driver is installed. Plug in the printer; if OpenDTF can't reach it, switch again with the printer on."
                .into()
        }
        (Target::Lancelot, Some(DriverKind::NotPlugged)) if code == Some(0) => {
            "OpenDTF's driver was removed. Plug in the printer and Windows uses the Lancelot driver, if it's installed."
                .into()
        }
        // install-driver.ps1's own answers (it checks the printer after the
        // install): 2 staged but not switched, 3 Colorbox still running,
        // 4 the printer isn't connected.
        (Target::OpenDtf, _) if code == Some(2) => {
            "OpenDTF's driver is installed, but the printer didn't switch yet. Close Colorbox, then press Use with OpenDTF again."
                .into()
        }
        (Target::OpenDtf, _) if code == Some(3) => {
            "Nothing was changed: Colorbox is still running and keeps the printer busy. Close it, then press Use with OpenDTF again."
                .into()
        }
        (Target::OpenDtf, _) if code == Some(4) => {
            "OpenDTF's driver is installed; it's used when you plug in the printer. If OpenDTF can't reach it then, press Use with OpenDTF again."
                .into()
        }
        (Target::Lancelot, Some(DriverKind::NoDriver)) => {
            "OpenDTF's driver was removed, but the Lancelot driver isn't installed on this PC. Reinstall it from Colorbox's USB_Driver folder."
                .into()
        }
        _ => match code {
            None => "Couldn't run the driver switch (PowerShell didn't start).".into(),
            Some(0) => "Done. If the printer doesn't show up, unplug it, plug it back in and try again.".into(),
            Some(c) => format!(
                "The driver switch didn't finish (code {c}; cancelled?). Unplug the printer, plug it back in and try again."
            ),
        },
    }
}

/// Read the query's output (the last non-empty line).
pub fn parse_query(out: &str) -> Option<DriverKind> {
    let line = out.lines().map(str::trim).rfind(|l| !l.is_empty())?;
    Some(match line {
        "absent" => DriverKind::NotPlugged,
        "none" => DriverKind::NoDriver,
        _ => {
            let svc = line.strip_prefix("service=")?.trim();
            match svc.to_ascii_lowercase().as_str() {
                "" => DriverKind::NoDriver,
                "winusb" => DriverKind::OpenDtf,
                s if s.starts_with("cyusb") => DriverKind::Lancelot,
                _ => DriverKind::Other(svc.to_string()),
            }
        }
    })
}

/// Prints `absent`, `none` or `service=<name>` for the printer (USB
/// 04B4:00F1). Needs no administrator rights.
const QUERY: &str = "$ErrorActionPreference='SilentlyContinue'; \
$d = Get-PnpDevice -PresentOnly | Where-Object { $_.InstanceId -like 'USB\\VID_04B4&PID_00F1*' } | Select-Object -First 1; \
if (-not $d) { 'absent' } else { \
$s = (Get-PnpDeviceProperty -InstanceId $d.InstanceId -KeyName 'DEVPKEY_Device_Service').Data; \
if ($s) { \"service=$s\" } else { 'none' } }";

fn powershell() -> std::process::Command {
    let mut c = std::process::Command::new("powershell.exe");
    c.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

fn query() -> Option<DriverKind> {
    if !cfg!(windows) {
        return None;
    }
    let out = powershell().args(["-Command", QUERY]).output().ok()?;
    parse_query(&String::from_utf8_lossy(&out.stdout))
}

fn run_script(script: &std::path::Path) -> Option<i32> {
    let status = powershell()
        .arg("-File")
        .arg(script)
        .arg("-Quiet")
        .status()
        .ok()?;
    Some(status.code().unwrap_or(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_query() {
        assert_eq!(parse_query("absent\r\n"), Some(DriverKind::NotPlugged));
        assert_eq!(parse_query("none"), Some(DriverKind::NoDriver));
        assert_eq!(parse_query("service=WinUSB\r\n"), Some(DriverKind::OpenDtf));
        assert_eq!(parse_query("service=CYUSB3"), Some(DriverKind::Lancelot));
        assert_eq!(parse_query("service=CyUsb3"), Some(DriverKind::Lancelot));
        assert_eq!(
            parse_query("service=libusbK"),
            Some(DriverKind::Other("libusbK".into()))
        );
        // A warning first, the answer last.
        assert_eq!(
            parse_query("WARNING: something\n\nservice=WinUSB\n"),
            Some(DriverKind::OpenDtf)
        );
        assert_eq!(parse_query(""), None);
        assert_eq!(parse_query("garbage"), None);
    }

    #[test]
    fn outcome_reads_the_driver_after_the_switch() {
        let ok = outcome(Target::Lancelot, Some(0), Some(&DriverKind::Lancelot));
        assert!(ok.contains("Colorbox can print"), "{ok}");
        let cancelled = outcome(Target::OpenDtf, Some(1), Some(&DriverKind::Lancelot));
        assert!(cancelled.contains("code 1"), "{cancelled}");
        let missing = outcome(Target::Lancelot, Some(1), Some(&DriverKind::NoDriver));
        assert!(missing.contains("USB_Driver"), "{missing}");
        assert!(outcome(Target::OpenDtf, None, None).contains("PowerShell"));
    }

    #[test]
    fn outcome_reads_the_install_scripts_answers() {
        let lancelot = Some(&DriverKind::Lancelot);
        let staged = outcome(Target::OpenDtf, Some(2), lancelot);
        assert!(
            staged.contains("didn't switch") && staged.contains("Close Colorbox"),
            "{staged}"
        );
        let busy = outcome(Target::OpenDtf, Some(3), lancelot);
        assert!(busy.contains("Nothing was changed"), "{busy}");
        let unplugged = outcome(Target::OpenDtf, Some(4), Some(&DriverKind::NotPlugged));
        assert!(unplugged.contains("plug in the printer"), "{unplugged}");
        // A bind that landed anyway wins over the code.
        let done = outcome(Target::OpenDtf, Some(2), Some(&DriverKind::OpenDtf));
        assert!(done.starts_with("Switched"), "{done}");
        // Other codes stay errors.
        assert!(outcome(Target::OpenDtf, Some(5), lancelot).contains("code 5"));
    }

    #[test]
    fn rechecks_only_until_the_printer_is_on_opendtf() {
        use std::time::Duration;
        let s = |secs| Some(Duration::from_secs(secs));
        assert!(should_recheck(Some(&DriverKind::Lancelot), false, s(3)));
        assert!(should_recheck(Some(&DriverKind::NotPlugged), false, s(10)));
        assert!(should_recheck(None, false, None));
        assert!(
            !should_recheck(Some(&DriverKind::Lancelot), false, s(1)),
            "throttled"
        );
        assert!(
            !should_recheck(Some(&DriverKind::Lancelot), true, s(10)),
            "busy"
        );
        assert!(
            !should_recheck(Some(&DriverKind::OpenDtf), false, s(60)),
            "done"
        );
    }

    #[test]
    fn no_scripts_off_windows() {
        if !cfg!(windows) {
            assert_eq!(scripts_dir(), None);
            assert!(!can_switch());
        }
    }
}
