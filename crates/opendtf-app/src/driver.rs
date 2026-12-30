//! Windows: which USB driver the printer uses, and switching it between
//! OpenDTF's (WinUSB) and the Lancelot driver (Cypress CyUSB3, which Colorbox
//! needs). A printer has one driver at a time, so only one of the two programs
//! can reach it.
//!
//! The switch is OpenDTF's own driver helper ([`crate::driver_helper`]):
//! OpenDTF.exe started again with administrator rights (Windows asks the
//! user), which installs Windows' own WinUSB driver or puts the Lancelot
//! driver back, and writes how it went to a result file. No PowerShell.
//! Reading the driver needs no rights. Both run on a background thread; the
//! UI reads [`snapshot`].
//!
//! Before a switch to OpenDTF's driver asks Windows for permission, it checks
//! (without administrator rights) that Colorbox isn't running: Colorbox keeps
//! the printer busy, so the switch could only fail. Colorbox is closed only
//! when the user confirms it ("Close Colorbox and install driver…"), never on
//! its own.

use std::path::{Path, PathBuf};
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
    fn label(self) -> &'static str {
        match self {
            Self::OpenDtf => "OpenDTF",
            Self::Lancelot => "Lancelot",
        }
    }
}

/// Where a running switch is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Step {
    /// Looking for Colorbox (no administrator rights).
    #[default]
    Checking,
    /// Closing Colorbox (the user confirmed it).
    Closing,
    /// The driver helper runs; Windows asks for permission.
    Installing,
}

/// Why the last switch to OpenDTF's driver stopped before Windows was asked
/// for permission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Colorbox {
    /// Colorbox (or its driver helper) is running.
    Open,
    /// The user asked OpenDTF to close it, and it didn't close.
    DidntClose,
}

/// The helper's (and the scripts') exit code when Windows didn't get administrator rights (the
/// UAC prompt was declined): Win32 `ERROR_CANCELLED`.
pub const EXIT_DECLINED: i32 = 1223;

/// How a switch ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    /// Colorbox runs: the helper wasn't started (no permission asked).
    ColorboxOpen,
    /// Colorbox was to be closed first and didn't close (no permission asked).
    ColorboxDidntClose,
    /// The helper ran and exited with this code (see
    /// [`crate::driver_helper`]).
    Exited(i32),
    /// Windows didn't start the helper.
    NotStarted,
}

/// A finished switch: what to tell the user and what to log.
#[derive(Debug, Clone, PartialEq)]
pub struct Finished {
    pub to: Target,
    pub ended: Ended,
    /// For the status bar and the Printer tools and Connection pages.
    pub note: String,
    /// The log line (also written to the log when the switch ends).
    pub log: String,
    /// The driver Windows reports after the script (when `queried`).
    pub kind: Option<DriverKind>,
    pub queried: bool,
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
    /// Where the running switch is.
    pub step: Step,
    /// The outcome of the last switch.
    pub note: Option<String>,
    /// The last switch to OpenDTF stopped because of Colorbox: offer to close it.
    pub colorbox: Option<Colorbox>,
    /// OpenDTF's driver is in Windows' driver store (a switch staged or bound
    /// it), so with the printer unplugged there's nothing to install. Saved
    /// in the preferences (`driver_staged`).
    pub staged: bool,
    /// `staged` changed here (for the preferences).
    staged_changed: bool,
    /// The last switch's result, until the app picks it up ([`take_finished`]).
    finished: Option<Finished>,
    /// The state was asked for at least once.
    asked: bool,
    /// When the last query finished (for the re-check while the printer isn't
    /// on OpenDTF's driver).
    last_query: Option<std::time::Instant>,
}

/// While the printer isn't on OpenDTF's driver, look again this often, so a
/// switch that finishes late (Windows binds the driver seconds after the
/// installer, or after Colorbox lets go) shows up without a restart. Only the
/// read-only query runs again, never a switch.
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
    step: Step::Checking,
    note: None,
    colorbox: None,
    staged: false,
    staged_changed: false,
    finished: None,
    asked: false,
    last_query: None,
});
static WAKER: std::sync::OnceLock<rune::Waker> = std::sync::OnceLock::new();
/// Screenshot scenes: show the Windows section on any OS, with an example
/// state and no queries or switches.
static DEMO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Settings › M1630 › USB driver › Ports… is on: a switch changes only the USB
/// port the printer is in now (the scripts' `-ThisPortOnly`).
static PORT_MODE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_port_mode(on: bool) {
    PORT_MODE.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn port_mode() -> bool {
    PORT_MODE.load(std::sync::atomic::Ordering::Relaxed)
}

/// Switches started (tests: the re-check never starts one).
static SWITCHES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Screenshot scenes only: the printer on the Lancelot driver, ready to switch.
pub fn demo() {
    demo_with(|_| {});
}

/// Screenshot scenes only: the demo state, changed by `f`.
pub fn demo_with(f: impl FnOnce(&mut DriverState)) {
    #[cfg(test)]
    let _g = test_lock();
    DEMO.store(true, std::sync::atomic::Ordering::Relaxed);
    with(|s| {
        *s = DriverState {
            kind: Some(DriverKind::Lancelot),
            asked: true,
            ..DriverState::default()
        };
        f(s);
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

/// Tests that use the shared driver state take turns.
#[cfg(test)]
pub fn test_lock() -> std::sync::MutexGuard<'static, ()> {
    static L: Mutex<()> = Mutex::new(());
    L.lock().unwrap_or_else(|p| p.into_inner())
}

/// The current state; asks Windows the first time (in the background), and
/// again every [`RECHECK_EVERY`] while the printer isn't on OpenDTF's driver.
/// Only ever the read-only query: never a switch, never Colorbox.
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
    peek()
}

/// The current state, without asking Windows.
pub fn peek() -> DriverState {
    with(|s| s.clone())
}

/// The preferences' `driver_staged`, at start-up.
pub fn set_staged(staged: bool) {
    with(|s| s.staged = staged);
}

/// `staged` when it changed since the last call (to save it).
pub fn take_staged_change() -> Option<bool> {
    with(|s| std::mem::take(&mut s.staged_changed).then_some(s.staged))
}

/// The last switch's result, once.
pub fn take_finished() -> Option<Finished> {
    with(|s| s.finished.take())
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
                apply_kind(s, kind);
                s.querying = false;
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

/// A query's answer. A printer that shows up on another driver isn't on
/// OpenDTF's (whatever was staged earlier): show the switch again.
pub fn apply_kind(s: &mut DriverState, kind: Option<DriverKind>) {
    match &kind {
        Some(DriverKind::Lancelot | DriverKind::Other(_) | DriverKind::NoDriver) => {
            set_staged_in(s, false)
        }
        Some(DriverKind::OpenDtf) => s.colorbox = None,
        Some(DriverKind::NotPlugged) | None => {}
    }
    s.kind = kind;
    s.last_query = Some(std::time::Instant::now());
}

fn set_staged_in(s: &mut DriverState, staged: bool) {
    if s.staged != staged {
        s.staged = staged;
        s.staged_changed = true;
    }
}

/// A switch ended.
pub fn apply_finished(s: &mut DriverState, fin: Finished) {
    s.switching = None;
    s.note = Some(fin.note.clone());
    s.colorbox = match (fin.to, &fin.ended) {
        (_, Ended::ColorboxOpen) | (Target::OpenDtf, Ended::Exited(3)) => Some(Colorbox::Open),
        (_, Ended::ColorboxDidntClose) => Some(Colorbox::DidntClose),
        _ => None,
    };
    match (fin.to, &fin.ended) {
        // 0 bound, 2 staged but not bound yet, 4 staged (printer unplugged).
        (Target::OpenDtf, Ended::Exited(0 | 2 | 4)) => set_staged_in(s, true),
        (Target::Lancelot, Ended::Exited(0)) => set_staged_in(s, false),
        _ => {}
    }
    if fin.queried {
        apply_kind(s, fin.kind.clone());
    }
    s.finished = Some(fin);
}

/// The switch is there: Windows (and screenshot scenes).
pub fn available() -> bool {
    is_demo() || cfg!(windows)
}

/// Where the driver files belong: `driver\` next to OpenDTF.exe (the
/// scripts for the Start menu, and wdi-simple.exe, the helper's fallback).
pub fn driver_folder() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.join("driver"))
}

/// The switch buttons can run.
pub fn can_switch() -> bool {
    available() && idle()
}

/// No switch runs.
pub fn idle() -> bool {
    with(|s| s.switching.is_none())
}

/// What a switch does outside OpenDTF (the real ones run the driver helper;
/// tests use fakes).
pub trait Ops: Send {
    /// Whether Colorbox runs: `Ok(Some(names))`, `Ok(None)`, or `Err` when
    /// that couldn't be told. Needs no administrator rights.
    fn colorbox(&mut self) -> Result<Option<String>, String>;
    /// Close Colorbox (its windows first, then what's left): `Ok` once it's
    /// gone. Needs no administrator rights; never asks for them.
    fn close_colorbox(&mut self) -> Result<String, String>;
    /// Run the driver helper (Windows asks for permission).
    fn run(&mut self, to: Target) -> Script;
    /// The read-only driver query.
    fn query(&mut self) -> Option<DriverKind>;
    /// The switch moved on to `step`.
    fn step(&mut self, _step: Step) {}
    /// One line for the log.
    fn log(&mut self, line: &str);
}

/// The helper's exit code (`None` = it didn't start) and its messages.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Script {
    pub code: Option<i32>,
    pub output: String,
}

/// A switch, start to end: for OpenDTF's driver, Colorbox first (closed when
/// `close_first`, the user's confirmed choice; otherwise only looked for), and
/// Windows is asked for permission only once Colorbox is gone. Every end
/// writes one log line.
pub fn run_switch(to: Target, close_first: bool, ops: &mut dyn Ops) -> Finished {
    if to == Target::OpenDtf {
        if close_first {
            ops.step(Step::Closing);
            match ops.close_colorbox() {
                Ok(out) => ops.log(&format!("driver: closed Colorbox{}", tail_suffix(&out))),
                Err(out) => return stopped(to, Ended::ColorboxDidntClose, &out, ops),
            }
        } else {
            ops.step(Step::Checking);
            match ops.colorbox() {
                Ok(Some(names)) => return stopped(to, Ended::ColorboxOpen, &names, ops),
                Ok(None) => {}
                // The helper looks again itself, with administrator rights.
                Err(e) => ops.log(&format!(
                    "driver: couldn't check for Colorbox{}",
                    tail_suffix(&e)
                )),
            }
        }
    }
    ops.step(Step::Installing);
    let script = ops.run(to);
    let kind = ops.query();
    let ended = script.code.map_or(Ended::NotStarted, Ended::Exited);
    let note = outcome_with(to, &ended, kind.as_ref(), &script.output);
    let log = format!(
        "driver: switch to {} finished: {}; now: {}{}",
        to.label(),
        ended_label(to, &ended),
        kind.as_ref()
            .map_or_else(|| "unknown".to_string(), DriverKind::describe),
        tail_suffix(&script.output)
    );
    ops.log(&log);
    Finished {
        to,
        ended,
        note,
        log,
        kind,
        queried: true,
    }
}

/// Stopped before the script (Colorbox): nothing changed, nothing asked.
fn stopped(to: Target, ended: Ended, detail: &str, ops: &mut dyn Ops) -> Finished {
    let log = format!(
        "driver: switch to {} not started: {}{}",
        to.label(),
        ended_label(to, &ended),
        tail_suffix(detail)
    );
    ops.log(&log);
    Finished {
        to,
        note: outcome(to, &ended, None),
        ended,
        log,
        kind: None,
        queried: false,
    }
}

/// The exit code in the log's words.
fn ended_label(to: Target, ended: &Ended) -> String {
    match ended {
        Ended::ColorboxOpen => "Colorbox is running (Windows wasn't asked)".into(),
        Ended::ColorboxDidntClose => "Colorbox didn't close (Windows wasn't asked)".into(),
        Ended::NotStarted => "Windows didn't start the driver helper".into(),
        Ended::Exited(c) => {
            let what = match (to, *c) {
                (_, 0) => "done",
                (_, EXIT_DECLINED) => "Windows permission declined; nothing changed",
                (Target::OpenDtf, 2) => "installed; the printer is still on another driver",
                (Target::OpenDtf, 3) => "Colorbox running; nothing changed",
                (Target::OpenDtf, 4) => "staged; printer not plugged in",
                (Target::Lancelot, 1) => "not switched back",
                _ => "failed",
            };
            format!("exit {c} ({what})")
        }
    }
}

/// The last part of a script's output, on one line (for the log).
pub fn trim_tail(out: &str) -> String {
    const MAX: usize = 400;
    let one = out
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" | ");
    let n = one.chars().count();
    if n <= MAX {
        one
    } else {
        format!("…{}", one.chars().skip(n - MAX).collect::<String>())
    }
}

fn tail_suffix(out: &str) -> String {
    let t = trim_tail(out);
    if t.is_empty() {
        String::new()
    } else {
        format!(" · output: {t}")
    }
}

/// What to do when Colorbox holds the printer.
pub const COLORBOX_OPEN_NOTE: &str =
    "Close Colorbox first: it's holding the printer. Then click Install driver… again.";
/// OpenDTF tried to close Colorbox and couldn't.
pub const COLORBOX_DIDNT_CLOSE_NOTE: &str =
    "Colorbox didn't close; close it yourself and try again.";
/// The driver is in Windows; the printer isn't plugged in yet.
pub const INSTALLED_PLUG_IN: &str =
    "The driver is installed. Plug in the printer and turn it on, then it connects by itself.";

const SUPPORT_HINT: &str = "Help › Export support bundle… saves the details to send us.";

/// The line shown after a switch, from how it ended and the driver Windows
/// reports now.
pub fn outcome(to: Target, ended: &Ended, now: Option<&DriverKind>) -> String {
    outcome_with(to, ended, now, "")
}

/// What a libwdi error code (wdi-simple's exit code) means, in plain words.
pub fn wdi_error(code: i32) -> Option<&'static str> {
    Some(match code {
        -1 => "an input/output error",
        -2 => "an invalid setting",
        -3 => "access was denied",
        -4 => "the printer wasn't found (unplugged?)",
        -5 => "something it needs wasn't found",
        -6 => "the printer is busy (Colorbox?)",
        -7 => "it timed out",
        -8 => "an overflow",
        -9 => "Windows is still installing another driver",
        -10 => "it was interrupted",
        -11 => "Windows ran out of a resource",
        -12 => "this isn't supported on this PC",
        -13 => "the driver already exists",
        -14 => "it was canceled",
        -15 => "it needs administrator rights",
        -16 => "a 32-bit / 64-bit mismatch",
        -17 => "the driver file is malformed",
        -18 => "the driver's catalog is missing",
        -19 => "the driver isn't signed",
        _ => return None,
    })
}

/// The script's own message that matches `start`, from its output.
fn script_line<'a>(detail: &'a str, start: &str) -> Option<&'a str> {
    detail.lines().map(str::trim).find(|l| l.starts_with(start))
}

/// [`outcome`] with the script's output (its messages, from the result
/// file), so an error says what the script said.
pub fn outcome_with(to: Target, ended: &Ended, now: Option<&DriverKind>, detail: &str) -> String {
    let code = match ended {
        Ended::ColorboxOpen => return COLORBOX_OPEN_NOTE.into(),
        Ended::ColorboxDidntClose => return COLORBOX_DIDNT_CLOSE_NOTE.into(),
        Ended::NotStarted => {
            return format!(
                "Couldn't start the driver switch (Windows didn't start OpenDTF's driver helper). {SUPPORT_HINT}"
            );
        }
        Ended::Exited(EXIT_DECLINED) => {
            return "Windows didn't get permission; nothing changed.".into();
        }
        Ended::Exited(c) => *c,
    };
    if code == 5 {
        return "Plug the printer into the USB port you want to set, then try again.".into();
    }
    if port_mode() {
        match (to, now) {
            (Target::OpenDtf, Some(DriverKind::OpenDtf)) => {
                return "Done: this USB port uses OpenDTF's driver. The printer's other ports keep theirs."
                    .into();
            }
            (Target::Lancelot, Some(DriverKind::Lancelot)) => {
                return "Done: this USB port uses the Lancelot driver, so Colorbox can print on it. The printer's other ports keep theirs."
                    .into();
            }
            (Target::Lancelot, _) if code == 1 => {
                return "This port didn't switch to the Lancelot driver. If Colorbox's driver isn't installed on this PC, install it from Colorbox's USB_Driver folder; otherwise unplug the printer, plug it back in and try again."
                    .into();
            }
            _ => {}
        }
    }
    match (to, now) {
        // A bind that landed wins over the code.
        (Target::OpenDtf, Some(DriverKind::OpenDtf)) => {
            "Done: the printer uses OpenDTF's driver. Colorbox can't print until you switch back in Settings › M1630."
                .into()
        }
        (Target::Lancelot, Some(DriverKind::Lancelot)) => {
            "Switched: the printer uses the Lancelot driver, so Colorbox can print. OpenDTF can't reach it until you switch back."
                .into()
        }
        // install-driver.ps1's own answers (it checks the printer after the
        // install): 2 staged but not switched, 3 Colorbox still running,
        // 4 the printer isn't connected.
        (Target::OpenDtf, _) if code == 3 => COLORBOX_OPEN_NOTE.into(),
        (Target::OpenDtf, _) if code == 4 => INSTALLED_PLUG_IN.into(),
        (Target::OpenDtf, Some(DriverKind::NotPlugged)) if code == 0 => INSTALLED_PLUG_IN.into(),
        (Target::OpenDtf, Some(DriverKind::Lancelot)) if code == 2 => {
            "OpenDTF's driver is installed, but the printer didn't switch yet: it's still on the Lancelot driver. Close Colorbox, unplug the printer, plug it back in and click Install driver… again."
                .into()
        }
        (Target::OpenDtf, _) if code == 2 => {
            "OpenDTF's driver is installed, but the printer didn't switch yet. Make sure Colorbox is closed, unplug the printer, plug it back in and click Install driver… again."
                .into()
        }
        // The script said it worked, but Windows still shows another driver.
        (Target::OpenDtf, Some(k)) if code == 0 => format!(
            "Windows says OpenDTF's driver is installed, but the printer still shows: {}. Unplug the printer, plug it back in and it connects by itself; if not, click Install driver… again.",
            k.describe()
        ),
        (Target::OpenDtf, _) if code == 6 => format!(
            "{} {SUPPORT_HINT}",
            script_line(detail, "The driver install stopped with an error")
                .or_else(|| script_line(detail, "The elevated driver install ended"))
                .unwrap_or("The driver install stopped with an unexpected error.")
        ),
        (Target::OpenDtf, _) if code == 7 => {
            "OpenDTF's driver installer (wdi-simple.exe) is missing from the OpenDTF folder. Reinstall OpenDTF, then click Install driver… again."
                .into()
        }
        (Target::OpenDtf, _) if code == 8 => {
            "Windows blocked OpenDTF's driver installer. You can pick Windows' own driver instead: Device Manager › the printer (Unknown USB device) › Update driver › Browse my computer › Let me pick › Universal Serial Bus devices › WinUsb Device. To see what blocked it: Windows Security › Protection history."
                .into()
        }
        (Target::OpenDtf, _) if code < 0 || wdi_error(code).is_some() => format!(
            "The driver couldn't be installed: {} (wdi-simple code {code}). Close Colorbox, unplug the printer, plug it back in and click Install driver… again. {SUPPORT_HINT}",
            wdi_error(code).unwrap_or("an error")
        ),
        (Target::Lancelot, Some(DriverKind::NotPlugged)) if code == 0 => {
            "OpenDTF's driver was removed. Plug in the printer and Windows uses the Lancelot driver, if it's installed."
                .into()
        }
        (Target::Lancelot, Some(DriverKind::NoDriver)) => {
            "OpenDTF's driver was removed, but the Lancelot driver isn't installed on this PC. Reinstall it from Colorbox's USB_Driver folder."
                .into()
        }
        (_, _) if code == 0 => {
            "Done. If the printer doesn't show up, unplug it, plug it back in and try again.".into()
        }
        (Target::Lancelot, _) if code == 1 => {
            "The printer didn't switch back to the Lancelot driver. Unplug it, plug it back in and try again."
                .into()
        }
        (_, _) => format!("Couldn't switch the printer driver (code {code}). {SUPPORT_HINT}"),
    }
}

/// What a driver row offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowAction {
    None,
    /// "Install driver…".
    Install,
    /// "Close Colorbox and install driver…" (asks first), and "Install
    /// driver…" for after closing it by hand.
    CloseColorbox,
}

/// Settings › General › Printer tools' Windows driver row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub title: String,
    pub help: String,
    /// The last switch's outcome, under the help.
    pub note: Option<String>,
    pub action: RowAction,
    /// All is well (no warning).
    pub ok: bool,
}

/// What to say when Colorbox stopped the last switch: title and help.
pub fn colorbox_prompt(d: &DriverState) -> Option<(&'static str, &'static str)> {
    if matches!(d.kind, Some(DriverKind::OpenDtf)) || d.switching.is_some() {
        return None;
    }
    Some(match d.colorbox? {
        Colorbox::Open => (
            "Colorbox is open and holding the printer.",
            "Close Colorbox first: it's holding the printer. Then click Install driver… again. \
             Or let OpenDTF close it for you.",
        ),
        Colorbox::DidntClose => (
            COLORBOX_DIDNT_CLOSE_NOTE,
            "Close Colorbox, and C_M1630 Pro_Driver in Task Manager › Details, then click \
             Install driver… again.",
        ),
    })
}

/// The Printer tools row for this state (`None`: nothing to do).
pub fn tools_row(d: &DriverState) -> Option<Row> {
    let row = |title: &str, help: &str, action, ok| Row {
        title: title.into(),
        help: help.into(),
        note: None,
        action,
        ok,
    };
    if let Some(to) = d.switching {
        let help = match d.step {
            Step::Checking => "Checking that Colorbox is closed…",
            Step::Closing => "Closing Colorbox…",
            Step::Installing => "Windows asks for permission.",
        };
        return Some(row(
            match to {
                Target::OpenDtf => "Windows: installing the printer driver…",
                Target::Lancelot => "Windows: switching the printer driver…",
            },
            help,
            RowAction::None,
            false,
        ));
    }
    if let Some((title, help)) = colorbox_prompt(d) {
        return Some(row(title, help, RowAction::CloseColorbox, false));
    }
    let mut r = match d.kind.as_ref()? {
        DriverKind::OpenDtf => return None,
        DriverKind::NotPlugged if d.staged => {
            let mut r = row(
                "Windows: the printer driver is installed.",
                "Plug in the printer and turn it on, then it connects by itself.",
                RowAction::None,
                true,
            );
            r.note = d.note.clone().filter(|n| n != INSTALLED_PLUG_IN);
            return Some(r);
        }
        DriverKind::NotPlugged => row(
            "Windows: plug in and switch on the printer to check its driver.",
            "If you left the driver out when you installed OpenDTF, install it now (it's used \
             when you plug in the printer).",
            RowAction::Install,
            false,
        ),
        _ => row(
            "Windows: the printer driver isn't installed.",
            "OpenDTF prints through its own USB driver (WinUSB). Colorbox can't print until you \
             switch back in Settings › M1630.",
            RowAction::Install,
            false,
        ),
    };
    r.note = d.note.clone();
    Some(r)
}

/// Switch the printer's driver. The caller lets go of the printer first;
/// `done` runs after, on the worker thread, so it can look again. `false`
/// when a switch already runs. With `close_first` (only after the user
/// confirmed it), Colorbox is closed before Windows is asked for permission.
pub fn switch(
    to: Target,
    close_first: bool,
    mut ops: Box<dyn Ops>,
    done: impl FnOnce() + Send + 'static,
) -> bool {
    let start = with(|s| {
        if s.switching.is_some() {
            return false;
        }
        s.switching = Some(to);
        s.step = match (to, close_first) {
            (Target::Lancelot, _) => Step::Installing,
            (Target::OpenDtf, true) => Step::Closing,
            (Target::OpenDtf, false) => Step::Checking,
        };
        s.note = None;
        s.colorbox = None;
        true
    });
    if !start {
        return false;
    }
    SWITCHES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let spawned = std::thread::Builder::new()
        .name("opendtf-driver-switch".into())
        .spawn(move || {
            let fin = run_switch(to, close_first, ops.as_mut());
            with(|s| apply_finished(s, fin));
            done();
            wake();
        });
    if spawned.is_err() {
        with(|s| s.switching = None);
        return false;
    }
    true
}

/// The real switch: OpenDTF's driver helper, elevated.
pub struct RealOps;

impl RealOps {
    /// `None` off Windows and in demo scenes.
    pub fn boxed() -> Option<Box<dyn Ops>> {
        if is_demo() || !cfg!(windows) {
            return None;
        }
        Some(Box::new(Self))
    }
}

impl Ops for RealOps {
    fn colorbox(&mut self) -> Result<Option<String>, String> {
        colorbox_running()
    }

    fn close_colorbox(&mut self) -> Result<String, String> {
        close_colorbox_now()
    }

    fn run(&mut self, to: Target) -> Script {
        run_helper(to)
    }

    fn query(&mut self) -> Option<DriverKind> {
        query()
    }

    fn step(&mut self, step: Step) {
        with(|s| s.step = step);
        wake();
    }

    fn log(&mut self, line: &str) {
        crate::support::info(line);
    }
}

/// The driver for what Windows reports bound to the printer (USB
/// 04B4:00F1): its service name (`WinUSB`, `CYUSB3`, …), none, or not
/// plugged in.
pub fn driver_kind(d: &opendtf_win::device::UsbDriver) -> DriverKind {
    use opendtf_win::device::UsbDriver;
    match d {
        UsbDriver::Absent => DriverKind::NotPlugged,
        UsbDriver::NoService => DriverKind::NoDriver,
        UsbDriver::Service(svc) => {
            let svc = svc.trim();
            match svc.to_ascii_lowercase().as_str() {
                "" => DriverKind::NoDriver,
                "winusb" => DriverKind::OpenDtf,
                s if s.starts_with("cyusb") => DriverKind::Lancelot,
                _ => DriverKind::Other(svc.to_string()),
            }
        }
    }
}

/// Colorbox's processes (see [`colorbox_ids`]), by name, joined with ", "
/// (`None`: not running).
pub fn find_colorbox(
    procs: &[opendtf_win::process::Process],
    me: u32,
    path_of: impl Fn(u32) -> Option<PathBuf>,
    listeners: impl Fn(&[u16]) -> Vec<u32>,
) -> Option<String> {
    let mut names: Vec<&str> = Vec::new();
    for id in colorbox_ids(procs, me, path_of, listeners) {
        if let Some(p) = procs.iter().find(|p| p.pid == id)
            && !names.contains(&p.name())
        {
            names.push(p.name());
        }
    }
    (!names.is_empty()).then(|| names.join(", "))
}

/// Colorbox's process ids, by the rules install-driver.ps1's
/// `Get-ColorboxProcesses` uses: by name (`Colorbox*` or `C_M1630*`, its
/// driver helper); if none, by install folder (a `Colorbox…` folder in the
/// path) or as the vendor's listener on its driver's ports (21005 control,
/// 9100 jobs: only when the owner's path names Colorbox, the M1630 or
/// Lancelot, since a print server may listen on 9100 too). Never this
/// process.
pub fn colorbox_ids(
    procs: &[opendtf_win::process::Process],
    me: u32,
    path_of: impl Fn(u32) -> Option<PathBuf>,
    listeners: impl Fn(&[u16]) -> Vec<u32>,
) -> Vec<u32> {
    let named: Vec<u32> = procs
        .iter()
        .filter(|p| p.pid != me && colorbox_name(p.name()))
        .map(|p| p.pid)
        .collect();
    if named.is_empty() {
        let mut ids: Vec<u32> = procs
            .iter()
            .filter(|p| p.pid != me && path_of(p.pid).is_some_and(|x| in_colorbox_folder(&x)))
            .map(|p| p.pid)
            .collect();
        for pid in listeners(&[21005, 9100]) {
            if pid > 4 && pid != me && path_of(pid).is_some_and(|x| vendor_path(&x)) {
                ids.push(pid);
            }
        }
        ids.sort_unstable();
        ids.dedup();
        ids
    } else {
        named
    }
}

/// `Colorbox*` or `C_M1630*` (case doesn't matter, as PowerShell's -like).
fn colorbox_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with("colorbox") || n.starts_with("c_m1630")
}

/// A folder named `Colorbox…` somewhere in the path (not the file itself):
/// PowerShell's `\\Colorbox[^\\]*\\`.
fn in_colorbox_folder(path: &Path) -> bool {
    let s = path.to_string_lossy().to_ascii_lowercase();
    s.split('\\')
        .rev()
        .skip(1)
        .any(|part| part.starts_with("colorbox"))
}

/// The vendor's software: the path names Colorbox, the M1630 or Lancelot.
fn vendor_path(path: &Path) -> bool {
    let s = path.to_string_lossy().to_ascii_lowercase();
    ["colorbox", "m1630", "lancelot"]
        .iter()
        .any(|k| s.contains(k))
}

/// Colorbox's processes now (see [`find_colorbox`]), read through Windows.
pub(crate) fn colorbox_running() -> Result<Option<String>, String> {
    use opendtf_win::process;
    let procs = process::processes().map_err(|e| format!("process list: {e}"))?;
    Ok(find_colorbox(
        &procs,
        process::current_pid(),
        process::image_path,
        |ports| process::listeners(ports).unwrap_or_default(),
    ))
}

fn colorbox_now() -> Vec<u32> {
    use opendtf_win::process;
    let procs = process::processes().unwrap_or_default();
    colorbox_ids(
        &procs,
        process::current_pid(),
        process::image_path,
        |ports| process::listeners(ports).unwrap_or_default(),
    )
}

/// Close Colorbox (only after the user confirmed it): its windows first, as
/// clicking X does, up to 10 s for them, then what's left is stopped. A
/// part running with administrator rights can't be stopped from here: then
/// it says so.
fn close_colorbox_now() -> Result<String, String> {
    use opendtf_win::process;
    let wait = |ms| std::thread::sleep(std::time::Duration::from_millis(ms));
    let first = colorbox_running()?;
    let asked: Vec<u32> = colorbox_now()
        .into_iter()
        .filter(|&pid| process::close_windows(pid) > 0)
        .collect();
    for _ in 0..20 {
        let running = colorbox_now();
        if !asked.iter().any(|p| running.contains(p)) {
            break;
        }
        wait(500);
    }
    // A few rounds: with the named processes gone, the folder and port scan
    // can find more.
    let mut refused = Vec::new();
    for _ in 0..3 {
        let left = colorbox_now();
        if left.is_empty() {
            break;
        }
        for pid in left {
            if let Err(e) = process::terminate(pid) {
                refused.push(format!("{pid}: {e}"));
            }
        }
        wait(1000);
    }
    match colorbox_running()? {
        None => Ok(format!(
            "closed {}",
            first.unwrap_or_else(|| "nothing".into())
        )),
        Some(names) => Err(format!(
            "Colorbox didn't close ({names}). Close it yourself (and its driver in Task Manager), then try again.{}",
            if refused.is_empty() {
                String::new()
            } else {
                format!(" ({})", refused.join("; "))
            }
        )),
    }
}

/// The printer's driver, from SetupAPI (`None` off Windows or when the
/// query fails; the failure is logged).
fn query() -> Option<DriverKind> {
    if !cfg!(windows) {
        return None;
    }
    match opendtf_win::device::usb_driver(0x04B4, 0x00F1) {
        Ok(d) => Some(driver_kind(&d)),
        Err(e) => {
            crate::support::info(format!("driver query failed: {e}"));
            None
        }
    }
}

/// OpenDTF.exe again, elevated, as the driver helper; its result file says
/// how it went.
fn run_helper(to: Target) -> Script {
    use crate::driver_helper::{self, Job, Request};
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let file = std::env::temp_dir().join(format!(
        "opendtf-driver-{}-{}.txt",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => {
            return Script {
                code: None,
                output: e.to_string(),
            };
        }
    };
    let req = Request {
        job: match to {
            Target::OpenDtf => Job::Install,
            Target::Lancelot => Job::Restore,
        },
        this_port: port_mode(),
        result: Some(file.clone()),
        message: false,
    };
    let ran = opendtf_win::install::run_elevated(&exe, &driver_helper::args(&req));
    let written = std::fs::read(&file)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let _ = std::fs::remove_file(&file);
    let (marked, messages, log) = driver_helper::read_result(&written);
    for l in &log {
        crate::support::info(format!("driver: {l}"));
    }
    match ran {
        Err(e) if e.raw_os_error() == Some(EXIT_DECLINED) => Script {
            code: Some(EXIT_DECLINED),
            output: "Windows didn't get permission; nothing changed.".into(),
        },
        Err(e) => {
            crate::support::info(format!("driver: the helper didn't start: {e}"));
            Script {
                code: None,
                output: e.to_string(),
            }
        }
        Ok(process) => {
            crate::support::info(format!(
                "driver: helper ({}) exited {} (result file: exit {})",
                driver_helper::args(&req)[1..2].join(""),
                process.map_or_else(|| "without a code".to_string(), |c| (c as i32).to_string()),
                marked.map_or_else(|| "none".to_string(), |c| c.to_string()),
            ));
            Script {
                // The helper's own record first.
                code: Some(marked.or(process.map(|c| c as i32)).unwrap_or(6)),
                output: messages,
            }
        }
    }
}

/// The result file's text without its "EXIT <code>" lines, and the last
/// such code (install-driver.ps1 writes it as it exits).
pub fn split_exit_marker(text: &str) -> (Option<i32>, String) {
    let mut code = None;
    let mut rest = Vec::new();
    for l in text.lines() {
        match l
            .trim()
            .strip_prefix("EXIT ")
            .and_then(|c| c.trim().parse().ok())
        {
            Some(c) => code = Some(c),
            None => rest.push(l),
        }
    }
    (code, rest.join("\n"))
}

/// Tests: a switch that never leaves the process. `calls` records what ran,
/// in order ("check", "close", "run OpenDtf", "query", "log …").
#[cfg(test)]
#[derive(Clone, Default)]
pub struct Fake {
    pub colorbox_open: bool,
    pub closes: bool,
    pub code: Option<i32>,
    pub after: Option<DriverKind>,
    pub calls: std::sync::Arc<Mutex<Vec<String>>>,
}

#[cfg(test)]
impl Fake {
    pub fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    fn push(&self, c: impl Into<String>) {
        self.calls.lock().unwrap().push(c.into());
    }

    /// Windows was asked for permission (the script ran).
    pub fn asked_windows(&self) -> bool {
        self.calls().iter().any(|c| c.starts_with("run "))
    }
}

#[cfg(test)]
impl Ops for Fake {
    fn colorbox(&mut self) -> Result<Option<String>, String> {
        self.push("check");
        Ok(self
            .colorbox_open
            .then(|| "Colorbox, C_M1630 Pro_Driver".to_string()))
    }

    fn close_colorbox(&mut self) -> Result<String, String> {
        self.push("close");
        if self.closes {
            self.colorbox_open = false;
            Ok(String::new())
        } else {
            Err("Colorbox didn't close (C_M1630 Pro_Driver).".into())
        }
    }

    fn run(&mut self, to: Target) -> Script {
        self.push(format!("run {to:?}"));
        Script {
            code: self.code,
            output: "WARNING: one\n  the script's last words  \n".into(),
        }
    }

    fn query(&mut self) -> Option<DriverKind> {
        self.push("query");
        self.after.clone()
    }

    fn log(&mut self, line: &str) {
        self.push(format!("log {line}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_the_bound_driver() {
        use opendtf_win::device::UsbDriver;
        let svc = |n: &str| driver_kind(&UsbDriver::Service(n.into()));
        assert_eq!(driver_kind(&UsbDriver::Absent), DriverKind::NotPlugged);
        assert_eq!(driver_kind(&UsbDriver::NoService), DriverKind::NoDriver);
        assert_eq!(svc("WinUSB"), DriverKind::OpenDtf);
        assert_eq!(svc("CYUSB3"), DriverKind::Lancelot);
        assert_eq!(svc("CyUsb3"), DriverKind::Lancelot);
        assert_eq!(svc(" "), DriverKind::NoDriver);
        assert_eq!(svc("libusbK"), DriverKind::Other("libusbK".into()));
    }

    #[test]
    fn finds_colorbox_like_the_script() {
        use opendtf_win::process::Process;
        let p = |pid: u32, exe: &str| Process {
            pid,
            exe: exe.into(),
        };
        let none = |_: u32| None;
        let quiet = |_: &[u16]| Vec::new();
        // By name, never this process; names once each.
        let procs = [
            p(10, "Colorbox.exe"),
            p(11, "C_M1630 Pro_Driver.exe"),
            p(12, "colorbox.exe"),
            p(13, "explorer.exe"),
            p(99, "Colorbox Helper.exe"),
        ];
        assert_eq!(
            find_colorbox(&procs, 99, none, quiet).as_deref(),
            Some("Colorbox, C_M1630 Pro_Driver, colorbox")
        );
        let plain = [p(13, "explorer.exe"), p(14, "server.exe")];
        assert_eq!(find_colorbox(&plain, 1, none, quiet), None);
        // By install folder (not the file name).
        let folder = |pid: u32| {
            Some(PathBuf::from(match pid {
                14 => r"C:\Program Files\ColorboxRIP\bin\server.exe",
                _ => r"C:\Windows\explorer.exe",
            }))
        };
        assert_eq!(
            find_colorbox(&plain, 1, folder, quiet).as_deref(),
            Some("server")
        );
        let file_only = |_: u32| Some(PathBuf::from(r"C:\Tools\colorbox-notes.exe"));
        assert_eq!(find_colorbox(&plain, 1, file_only, quiet), None);
        // A listener on 9100 counts only when it is the vendor's.
        let print_server = |_: u32| Some(PathBuf::from(r"C:\PrintServer\server.exe"));
        let on_9100 = |_: &[u16]| vec![14];
        assert_eq!(find_colorbox(&plain, 1, print_server, on_9100), None);
        let vendor = |pid: u32| (pid == 14).then(|| PathBuf::from(r"C:\Lancelot\M1630\svc.exe"));
        assert_eq!(
            find_colorbox(&plain, 1, vendor, on_9100).as_deref(),
            Some("server")
        );
        // System processes (pid <= 4) never count.
        let system = |_: &[u16]| vec![4];
        let any = |_: u32| Some(PathBuf::from(r"C:\Lancelot\x.exe"));
        let sys = [p(4, "System")];
        assert_eq!(find_colorbox(&sys, 1, any, system), None);
    }

    fn ex(c: i32) -> Ended {
        Ended::Exited(c)
    }

    #[test]
    fn each_exit_code_has_its_own_message() {
        let o = |c, now: Option<DriverKind>| outcome(Target::OpenDtf, &ex(c), now.as_ref());
        let lancelot = || Some(DriverKind::Lancelot);
        let absent = || Some(DriverKind::NotPlugged);
        assert!(o(0, Some(DriverKind::OpenDtf)).starts_with("Done"));
        assert_eq!(o(3, lancelot()), COLORBOX_OPEN_NOTE);
        assert_eq!(o(4, absent()), INSTALLED_PLUG_IN);
        assert_eq!(o(0, absent()), o(4, absent()));
        assert!(o(2, lancelot()).contains("didn't switch yet"));
        assert!(o(2, lancelot()).contains("still on the Lancelot driver"));
        assert!(o(2, lancelot()).contains("Install driver…"));
        assert_eq!(
            o(EXIT_DECLINED, lancelot()),
            "Windows didn't get permission; nothing changed."
        );
        let other = o(9, lancelot());
        assert!(
            other.contains("couldn't switch") || other.contains("Couldn't switch"),
            "{other}"
        );
        assert!(
            other.contains("(code 9)") && other.contains("Export support bundle"),
            "{other}"
        );
        assert!(o(1, lancelot()).contains("(code 1)"));
        // Every way the field report could end says what to do.
        assert!(
            o(7, lancelot()).contains("wdi-simple.exe") && o(7, lancelot()).contains("Reinstall")
        );
        assert!(o(-9, Some(DriverKind::NoDriver)).contains("still installing another driver"));
        assert!(o(8, Some(DriverKind::NoDriver)).contains("WinUsb Device"));
        assert!(!o(8, Some(DriverKind::NoDriver)).contains("Smart App Control off"));
        assert!(o(-9, Some(DriverKind::NoDriver)).contains("wdi-simple code -9"));
        let script = outcome_with(
            Target::OpenDtf,
            &ex(6),
            Some(&DriverKind::NoDriver),
            "The driver install stopped with an error: Access is denied.",
        );
        assert!(
            script.contains("Access is denied") && script.contains("support bundle"),
            "{script}"
        );
        let silent = o(0, Some(DriverKind::NoDriver));
        assert!(
            silent.contains("still shows") && silent.contains("No driver installed"),
            "{silent}"
        );
        assert_eq!(
            split_exit_marker("Something went wrong\nEXIT -9\n"),
            (Some(-9), "Something went wrong".to_string())
        );
        assert_eq!(
            split_exit_marker("no marker"),
            (None, "no marker".to_string())
        );
        // A bind that landed anyway wins over the code.
        assert!(o(2, Some(DriverKind::OpenDtf)).starts_with("Done"));
        let none = outcome(Target::OpenDtf, &Ended::NotStarted, None);
        assert!(
            none.contains("driver helper") && none.contains("support bundle"),
            "{none}"
        );
        assert_eq!(
            outcome(Target::OpenDtf, &Ended::ColorboxOpen, None),
            COLORBOX_OPEN_NOTE
        );
        assert_eq!(
            outcome(Target::OpenDtf, &Ended::ColorboxDidntClose, None),
            COLORBOX_DIDNT_CLOSE_NOTE
        );
        // Back to Lancelot.
        let l = |c, now: Option<DriverKind>| outcome(Target::Lancelot, &ex(c), now.as_ref());
        assert!(l(0, lancelot()).contains("Colorbox can print"));
        assert!(l(1, Some(DriverKind::NoDriver)).contains("USB_Driver"));
        assert!(l(EXIT_DECLINED, Some(DriverKind::OpenDtf)).contains("didn't get permission"));
        assert!(l(1, Some(DriverKind::OpenDtf)).contains("didn't switch back"));
    }

    #[test]
    fn every_end_writes_one_log_line() {
        let cases: Vec<(Fake, bool, &str)> = vec![
            (
                Fake {
                    code: Some(4),
                    after: Some(DriverKind::NotPlugged),
                    ..Fake::default()
                },
                false,
                "driver: switch to OpenDTF finished: exit 4 (staged; printer not plugged in); \
                 now: Printer not plugged in or switched off · output: WARNING: one | the \
                 script's last words",
            ),
            (
                Fake {
                    code: Some(0),
                    after: Some(DriverKind::OpenDtf),
                    ..Fake::default()
                },
                false,
                "finished: exit 0 (done)",
            ),
            (
                Fake {
                    code: Some(3),
                    ..Fake::default()
                },
                false,
                "exit 3 (Colorbox running; nothing changed)",
            ),
            (
                Fake {
                    code: Some(EXIT_DECLINED),
                    ..Fake::default()
                },
                false,
                "exit 1223 (Windows permission declined; nothing changed)",
            ),
            (
                Fake {
                    code: Some(-5),
                    ..Fake::default()
                },
                false,
                "exit -5 (failed)",
            ),
            (
                Fake::default(),
                false,
                "finished: Windows didn't start the driver helper",
            ),
            (
                Fake {
                    colorbox_open: true,
                    ..Fake::default()
                },
                false,
                "not started: Colorbox is running (Windows wasn't asked) · output: Colorbox, \
                 C_M1630 Pro_Driver",
            ),
            (Fake::default(), true, "not started: Colorbox didn't close"),
        ];
        for (mut f, close, want) in cases {
            let fin = run_switch(Target::OpenDtf, close, &mut f);
            let logs: Vec<_> = f
                .calls()
                .into_iter()
                .filter_map(|c| c.strip_prefix("log ").map(str::to_string))
                .collect();
            assert_eq!(logs.len(), 1, "{logs:?}");
            assert_eq!(logs[0], fin.log);
            assert!(fin.log.contains(want), "{} / {want}", fin.log);
        }
        let mut back = Fake {
            code: Some(0),
            after: Some(DriverKind::Lancelot),
            ..Fake::default()
        };
        let fin = run_switch(Target::Lancelot, false, &mut back);
        assert!(
            fin.log
                .starts_with("driver: switch to Lancelot finished: exit 0 (done)")
        );
        assert!(
            !back.calls().contains(&"check".to_string()),
            "no Colorbox check going back"
        );
    }

    #[test]
    fn colorbox_stops_the_switch_before_windows_is_asked() {
        let mut f = Fake {
            colorbox_open: true,
            code: Some(0),
            ..Fake::default()
        };
        let fin = run_switch(Target::OpenDtf, false, &mut f);
        assert_eq!(fin.ended, Ended::ColorboxOpen);
        assert!(!f.asked_windows(), "{:?}", f.calls());
        assert!(
            !f.calls().contains(&"close".to_string()),
            "never closed unasked"
        );
        let mut s = DriverState::default();
        apply_finished(&mut s, fin);
        assert_eq!(s.colorbox, Some(Colorbox::Open));
        let row = tools_row(&s).unwrap();
        assert_eq!(row.title, "Colorbox is open and holding the printer.");
        assert_eq!(row.action, RowAction::CloseColorbox);
        assert_eq!(s.note.as_deref(), Some(COLORBOX_OPEN_NOTE));
        // Colorbox closed: the check passes and the script runs.
        let mut f = Fake {
            code: Some(0),
            after: Some(DriverKind::OpenDtf),
            ..Fake::default()
        };
        run_switch(Target::OpenDtf, false, &mut f);
        let calls = f.calls();
        assert_eq!(&calls[..3], ["check", "run OpenDtf", "query"]);
    }

    #[test]
    fn closing_colorbox_comes_before_windows_and_a_failure_never_asks() {
        let mut f = Fake {
            colorbox_open: true,
            closes: true,
            code: Some(4),
            after: Some(DriverKind::NotPlugged),
            ..Fake::default()
        };
        let fin = run_switch(Target::OpenDtf, true, &mut f);
        let calls: Vec<_> = f
            .calls()
            .into_iter()
            .filter(|c| !c.starts_with("log "))
            .collect();
        assert_eq!(calls, ["close", "run OpenDtf", "query"]);
        assert_eq!(fin.ended, ex(4));

        let mut f = Fake {
            colorbox_open: true,
            closes: false,
            code: Some(0),
            ..Fake::default()
        };
        let fin = run_switch(Target::OpenDtf, true, &mut f);
        assert_eq!(fin.ended, Ended::ColorboxDidntClose);
        assert_eq!(fin.note, COLORBOX_DIDNT_CLOSE_NOTE);
        assert!(!f.asked_windows(), "{:?}", f.calls());
        let mut s = DriverState::default();
        apply_finished(&mut s, fin);
        assert_eq!(tools_row(&s).unwrap().title, COLORBOX_DIDNT_CLOSE_NOTE);
    }

    #[test]
    fn staged_driver_stops_the_install_loop() {
        let absent = Some(DriverKind::NotPlugged);
        let mut s = DriverState {
            kind: absent.clone(),
            ..DriverState::default()
        };
        // Absent, not staged: offer the install.
        let r = tools_row(&s).unwrap();
        assert!(r.title.starts_with("Windows: plug in"), "{}", r.title);
        assert_eq!(r.action, RowAction::Install);
        // Exit 4: staged, and remembered for the preferences.
        let mut f = Fake {
            code: Some(4),
            after: absent.clone(),
            ..Fake::default()
        };
        apply_finished(&mut s, run_switch(Target::OpenDtf, false, &mut f));
        assert!(s.staged);
        assert_eq!(take_change(&mut s), Some(true));
        assert_eq!(take_change(&mut s), None, "once");
        let r = tools_row(&s).unwrap();
        assert_eq!(r.title, "Windows: the printer driver is installed.");
        assert_eq!(
            r.help,
            "Plug in the printer and turn it on, then it connects by itself."
        );
        assert_eq!(r.action, RowAction::None, "no Install button: no loop");
        assert!(r.ok);
        // Re-checks while unplugged keep it.
        apply_kind(&mut s, absent.clone());
        assert!(s.staged && take_change(&mut s).is_none());
        // Plugged in on the WinUSB driver: no row.
        apply_kind(&mut s, Some(DriverKind::OpenDtf));
        assert_eq!(tools_row(&s), None);
        assert!(s.staged);
        // Plugged in on CYUSB3: not OpenDTF's after all; the switch row again.
        apply_kind(&mut s, Some(DriverKind::Lancelot));
        assert!(!s.staged);
        assert_eq!(take_change(&mut s), Some(false));
        let r = tools_row(&s).unwrap();
        assert_eq!(r.title, "Windows: the printer driver isn't installed.");
        assert_eq!(r.action, RowAction::Install);
        // And unplugged again: the install is offered (not staged any more).
        apply_kind(&mut s, absent);
        assert_eq!(tools_row(&s).unwrap().action, RowAction::Install);
        // Other drivers clear it too.
        for k in [DriverKind::Other("libusbK".into()), DriverKind::NoDriver] {
            let mut s = DriverState {
                staged: true,
                ..DriverState::default()
            };
            apply_kind(&mut s, Some(k));
            assert!(!s.staged);
        }
        // Switching back to Lancelot removes OpenDTF's driver.
        let mut s = DriverState {
            staged: true,
            ..DriverState::default()
        };
        let mut f = Fake {
            code: Some(0),
            after: Some(DriverKind::NotPlugged),
            ..Fake::default()
        };
        apply_finished(&mut s, run_switch(Target::Lancelot, false, &mut f));
        assert!(!s.staged);
    }

    fn take_change(s: &mut DriverState) -> Option<bool> {
        std::mem::take(&mut s.staged_changed).then_some(s.staged)
    }

    #[test]
    fn a_failed_switch_shows_its_outcome_on_the_row() {
        let mut s = DriverState {
            kind: Some(DriverKind::NotPlugged),
            ..DriverState::default()
        };
        let mut f = Fake {
            code: Some(EXIT_DECLINED),
            after: Some(DriverKind::NotPlugged),
            ..Fake::default()
        };
        apply_finished(&mut s, run_switch(Target::OpenDtf, false, &mut f));
        assert!(!s.staged);
        let r = tools_row(&s).unwrap();
        assert_eq!(r.action, RowAction::Install);
        assert_eq!(
            r.note.as_deref(),
            Some("Windows didn't get permission; nothing changed.")
        );
        // While a switch runs, the row says where it is.
        s.switching = Some(Target::OpenDtf);
        s.step = Step::Closing;
        assert_eq!(tools_row(&s).unwrap().help, "Closing Colorbox…");
        assert_eq!(colorbox_prompt(&s), None);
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
    fn the_recheck_never_starts_a_switch() {
        let _g = test_lock();
        let before = SWITCHES.load(std::sync::atomic::Ordering::Relaxed);
        for colorbox in [None, Some(Colorbox::Open)] {
            with(|s| {
                s.asked = true;
                s.kind = Some(DriverKind::NotPlugged);
                s.colorbox = colorbox;
                s.switching = None;
                // Long ago: due for a re-check.
                s.last_query = std::time::Instant::now().checked_sub(RECHECK_EVERY * 2);
            });
            for _ in 0..5 {
                let d = snapshot();
                assert_eq!(d.switching, None);
            }
        }
        assert_eq!(
            SWITCHES.load(std::sync::atomic::Ordering::Relaxed),
            before,
            "only the read-only query"
        );
        assert!(take_finished().is_none());
        // Let a query thread started here finish before the next test.
        for _ in 0..200 {
            if !peek().querying {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn log_tail_is_one_trimmed_line() {
        assert_eq!(trim_tail("  a  b \r\n\n c\n"), "a b | c");
        let long = "x".repeat(1000);
        let t = trim_tail(&long);
        assert!(t.starts_with('…') && t.chars().count() == 401);
    }

    /// install-driver.ps1: Colorbox is found by name before the slow scans,
    /// closed gracefully before it's stopped, and with -Quiet (OpenDTF) the
    /// check comes before Windows is asked for permission.
    #[test]
    fn the_install_script_checks_colorbox_first() {
        let ps = include_str!("../../../packaging/windows/install-driver.ps1");
        let at = |needle: &str| {
            ps.find(needle)
                .unwrap_or_else(|| panic!("install-driver.ps1 has no {needle:?}"))
        };
        // The names the app's check and close use.
        assert!(ps.contains("-like 'Colorbox*'") && ps.contains("-like 'C_M1630*'"));
        // Close-Colorbox: windows first, the rest after.
        let close = &ps[at("function Close-Colorbox")..];
        let close = &close[..close.find("\n}\n").unwrap()];
        let graceful = close.find("CloseMainWindow()").expect("graceful close");
        let force = close.find("Stop-Process").expect("then stop");
        assert!(graceful < force);
        assert!(close.contains("AddSeconds(10)"));
        // The interactive offer uses the same close (one implementation).
        let offer = &ps[at("Close Colorbox now?")..];
        assert!(offer.contains("Close-Colorbox"));
        // OpenDTF's modes and the -Quiet check run before the elevation.
        let elevate = at("-Verb RunAs");
        assert!(at("if ($CheckColorbox)") < elevate);
        assert!(at("if ($CloseColorbox)") < elevate);
        assert!(at("if ($Quiet -and @(Get-ColorboxProcesses).Count -gt 0)") < elevate);
        // A declined UAC prompt has its own code.
        assert!(ps.contains("Exit-With 1223") && EXIT_DECLINED == 1223);
        // Every end records its code for the elevated run's parent.
        assert!(
            ps.contains("\"EXIT $code\"")
                && ps.contains("Exit-With 6")
                && ps.contains("Exit-With 7")
        );
        // The driver work itself comes after.
        assert!(elevate < at("$p = Start-Wdi $wdiArgs"));
        // wdi-simple runs only through Start-Wdi (a block says so, exit 8).
        assert_eq!(
            ps.matches("Start-Process $exe").count(),
            1,
            "only in Start-Wdi"
        );
        assert!(ps.contains("Exit-With 8"));
        for code in ["Exit-With 0", "Exit-With 2", "Exit-With 3", "Exit-With 4"] {
            assert!(ps.contains(code), "{code}");
        }
        let back = include_str!("../../../packaging/windows/restore-vendor-driver.ps1");
        assert!(back.contains("exit 1223") && back.contains("$ResultFile"));
    }

    /// Uninstalling offers to switch the printer back to the Lancelot driver
    /// (default yes, also when silent), runs restore-vendor-driver.ps1 before
    /// any file is removed, never deletes the Lancelot (CYUSB3) package, and
    /// updates (setup over an install, or install.ps1 again) never run it.
    #[test]
    fn the_uninstallers_offer_to_switch_back() {
        const PROMPT: &str =
            "Switch the printer back to the Lancelot driver so Colorbox can use it?";
        let restore = include_str!("../../../packaging/windows/restore-vendor-driver.ps1");
        let iss = include_str!("../../../packaging/windows/opendtf.iss");
        let install = include_str!("../../../packaging/windows/install.ps1");
        let find = |text: &str, needle: &str, what: &str| {
            text.find(needle)
                .unwrap_or_else(|| panic!("{what} has no {needle:?}"))
        };

        // restore-vendor-driver.ps1: -Check needs no rights and comes before
        // the elevation; only OpenDTF's own packages are ever deleted.
        let elevate = find(restore, "-Verb RunAs", "restore");
        assert!(find(restore, "if ($Check)", "restore") < elevate);
        assert!(restore.contains("exit 10"));
        assert_eq!(restore.matches("/delete-driver").count(), 1);
        let delete = find(restore, "/delete-driver", "restore");
        let line_start = restore[..delete].rfind("foreach").unwrap();
        assert!(restore[line_start..delete].contains("foreach ($oem in $packages)"));
        assert!(restore.contains("$packages = @(Get-OpenDtfPackages"));
        let pick = &restore[find(restore, "function Get-OpenDtfPackages", "restore")..];
        let pick = &pick[..pick.find("\n}\n").unwrap()];
        assert!(pick.contains("opendtf_printer\\.inf"));
        assert!(!pick.to_lowercase().contains("cyusb"));
        // Unplugged: the printer's stale WinUSB entry is cleared for a fresh
        // install on the Lancelot driver; every run is logged.
        assert!(restore.contains("pnputil /remove-device"));
        assert!(restore.contains("restore-vendor-driver.log"));
        for text in [iss, install] {
            assert!(
                !text.contains("delete-driver"),
                "only the restore script deletes drivers"
            );
            assert!(!text.to_lowercase().contains("cyusb3.inf"));
        }

        // The setup's uninstaller.
        let code = &iss[find(iss, "procedure CurUninstallStepChanged", "iss")..];
        assert!(code.contains(PROMPT));
        assert!(
            code.contains("MB_YESNO or MB_DEFBUTTON1"),
            "Yes is the default"
        );
        assert!(code.contains("if UninstallSilent then\n      Answer := IDYES"));
        let uninstall_step = find(code, "CurUninstallStep = usUninstall", "iss");
        let check = find(code, "RunDriverHelper('check'", "iss");
        let run = find(code, "RunDriverHelper('restore", "iss");
        assert!(uninstall_step < check && check < run);
        assert!(code.contains("usPostUninstall") && code.contains("still uses OpenDTF''s driver"));
        // Installing (an update too) never switches back.
        let install_code = &iss[find(iss, "procedure CurStepChanged", "iss")..];
        let install_code = &install_code[..install_code.find("\nend;").unwrap()];
        assert!(!install_code.contains("restore-vendor-driver"));
        let run_section = &iss[find(iss, "\n[Run]\n", "iss")..find(iss, "\n[Code]\n", "iss")];
        assert!(!run_section.contains("restore-vendor-driver"));
        assert!(!run_section.contains("--driver-helper restore"));

        // install.ps1's uninstall.ps1: the same question, default yes (also
        // -Quiet and without a console), the switch before the removal.
        let body = &install[find(install, "@'\nparam([switch]$Quiet)", "install.ps1")..];
        let body = &body[..body.find("\n'@ | Set-Content").unwrap()];
        assert!(body.contains(PROMPT) && body.contains("[Y/n]"));
        assert!(body.contains("$yes = $true"));
        let check = find(body, "'--driver-helper', 'check'", "uninstall.ps1");
        let run = find(body, "'--driver-helper', 'restore'", "uninstall.ps1");
        assert!(body[run..].starts_with("'--driver-helper', 'restore', '--result'"));
        assert!(
            body[run..body[run..].find('\n').map_or(body.len(), |e| run + e)]
                .contains("-Verb RunAs")
        );
        let removal = find(body, "Remove-Item -Recurse -Force", "uninstall.ps1");
        assert!(check < run && run < removal);
        // Outside the uninstaller, install.ps1 (which updates run) only links
        // the restore script in the Start menu, and never runs uninstall.ps1.
        let outside = install.replace(body, "");
        assert!(!outside.contains("'--driver-helper', 'restore'"));
        assert!(!outside.contains("& $uninstall") && !outside.contains("-File $uninstall"));
        let update = include_str!("update_install.rs");
        assert!(!update.contains("restore-vendor-driver"));
    }

    #[test]
    fn no_switch_off_windows() {
        if !cfg!(windows) && !is_demo() {
            assert!(RealOps::boxed().is_none());
            assert!(!available());
            assert!(!can_switch());
        }
    }
}
