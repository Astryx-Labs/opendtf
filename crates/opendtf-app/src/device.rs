//! The printer service thread: notices the printer, starts it up when it
//! needs it, and keeps the front panel alive while the app is idle.
//!
//! * **Probe** (every 3 s): read-only USB descriptors, no interface claimed.
//! * **Ready wait** (on launch and whenever the printer (re)appears): hold
//!   the device open and read `0x4008`, `0x4004`, `0x400F` and `0x410F`
//!   (read-only, the registers the vendor driver polls while the printer
//!   clears; CAPTURE015) about every 0.6 s until [`ReadyGate`] says the
//!   printer has finished its own power-on routine, then start it. Never
//!   while it clears (`0x4004` = 0x0A) or reads anything unrecognized; after
//!   120 s it stops waiting, shows the values and leaves "Start printer" to
//!   the user. Safety / end-stop states are shown and never acted on.
//! * **Start-up**: replays the user's saved script (`opendtf_usb::startup`,
//!   which refuses print data and windows past 12.5 s). Never while a print
//!   job runs, and print jobs wait while it runs ([`starting`]). Each one
//!   logs where its time went (`startup.log`, Settings › M1630). The
//!   fast start-up (a setting, on by default since 1.0) replaces the
//!   built-in one and is turned off again if it fails.
//! * **Keep-alive and panel keys**: while ready and idle (and the panel
//!   keep-alive preference is on), the service **holds the device open**
//!   and runs [`crate::panel::PanelKeys`] every [`crate::panel::TICK`]:
//!   the Film Cutting Switch every tick, the keys (with the vendor's
//!   acknowledge) every 80 ms, the ready screen (with its "Menu" / "Home"
//!   labels) every 1.5 s, the session heartbeat every 3 s. A key or switch
//!   press becomes a [`crate::panel::PanelAction`] handed to the UI, which
//!   runs it through its usual checked action under the busy flag. The
//!   device is let go the moment the busy flag is set (the print worker
//!   retries its open for 2 s, `print::open_printer`); it is skipped
//!   quietly when another program (the CLI) has it. Quit the app (or turn
//!   the keep-alive off) to use the CLI.
//!
//! * **White ink**: the white-ink timing from Settings (stir and
//!   circulation) goes out with the built-in start-up; a change made while
//!   the printer is started goes out at once when it is idle (no job,
//!   maintenance, move or start-up: the service claims the busy flag for
//!   the few writes, `print::claim_busy`), else right after it finishes.
//!
//! Nothing here runs under `--snap`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use opendtf_protocol::startup::{
    DEFAULT_DEVICE, DEFAULT_FROM_S, DEFAULT_TO_S, INIT_REGS, InitRegs, Ready, ReadyGate,
    ReadyReport,
};
use opendtf_usb::UsbError;
use opendtf_usb::maint::WhiteTiming;
use opendtf_usb::printer::{Printer, PrinterError};
use opendtf_usb::startup::{Event, RunOptions, Script, default_script_path, validate};

use crate::panel::{self, PanelAction, PanelKeys};
use crate::print;

/// How often the probe looks for the printer.
pub const PROBE_EVERY: Duration = Duration::from_secs(3);
const TICK: Duration = Duration::from_millis(250);
/// While busy, look again this often (to take the panel back quickly).
const BUSY_TICK: Duration = Duration::from_millis(50);
/// A panel action not taken up by the UI within this is forgotten.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(2);

/// What the app knows about the printer.
#[derive(Debug, Clone, PartialEq)]
pub enum Link {
    /// Not on USB.
    Absent,
    /// On USB, status not read yet.
    Checking,
    /// Started up; the panel is kept alive.
    Ready,
    /// Needs start-up, but no start-up script is saved yet.
    NeedScript,
    /// A safety or end-stop status: shown, never acted on.
    Unverified(InitRegs),
    /// The printer did not report that it finished its own start-up within
    /// [`ReadyGate::FALLBACK`]: the app stopped waiting ("Start printer").
    NotReady(InitRegs),
    /// Another program (e.g. the `opendtf` CLI) has the device open.
    InUse,
    /// The printer is busy with its own routine (power-on homing or
    /// cleaning): wait, never interrupt it.
    Busy,
    /// On USB, but which printer it is hasn't been chosen yet: nothing is
    /// started or moved until it is ("Which printer is this?").
    NeedModel,
    /// Start-up running.
    Starting {
        percent: u32,
    },
    Failed(String),
}

impl Link {
    pub fn present(&self) -> bool {
        !matches!(self, Link::Absent)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// Run the saved start-up script.
    Start,
    /// Extract the script from this capture, save it, then run it.
    StartFrom(PathBuf),
    /// Look at the printer again now (after a driver switch).
    Recheck,
}

/// Shared between the UI and the service thread.
#[derive(Debug)]
pub struct Shared {
    pub link: Link,
    /// Product name from the probe (`None` = not on USB).
    pub name: Option<String>,
    /// Current print start margin, for the ready screen.
    pub margin_mm: f32,
    pub request: Option<Request>,
    /// A one-off status line for the UI.
    pub note: Option<String>,
    /// Something changed since the UI last looked.
    pub changed: bool,
    /// Keep the panel on the ready screen while idle (Preferences); the
    /// panel keys and the cut switch are read only while it is on.
    pub keep_alive: bool,
    /// Preferences → "Manual cutter (Film Cutting Switch)" (off by default).
    pub manual_cutter: bool,
    /// The jog and feed steps (mm) the panel arrows use.
    pub jog_mm: f64,
    pub feed_mm: f64,
    /// A panel key or the cut switch asks the UI to run this.
    pub panel_request: Option<PanelAction>,
    /// The UI asks the panel to show this briefly (e.g. why it refused).
    pub panel_note: Option<String>,
    /// Let go of the printer and leave it alone (a driver switch runs).
    pub hands_off: bool,
    /// Settings → "Fast head start-up" (on by default since 1.0).
    pub fast_startup: bool,
    /// Settings › Maintenance › "Stir and circulate after start-up": the
    /// start-up writes both white-ink timers with a 1-minute interval, so
    /// each runs about a minute after the printer is ready, then the user's
    /// timing goes back ([`white_kick_hold`]).
    pub white_kick: bool,
    /// The fast start-up failed: the UI turns the setting off (and saves).
    pub fast_failed: bool,
    /// Where the last start-up's time went (one line, also in startup.log).
    pub last_startup: Option<String>,
    /// The white-ink timing from Settings (sent with the built-in start-up,
    /// and to a started printer when it changes).
    pub white_ink: WhiteTiming,
    /// What the printer was last given, and when (ms since 1970); `None`
    /// until a start-up or a send in this session, and after it went away.
    pub white_sent: Option<(WhiteTiming, i64)>,
    /// The service thread is running (set by [`start`], cleared by the
    /// thread when it has let go of the printer and ended).
    pub alive: bool,
    /// Settings › General › Printer tools turned off: the service lets go of the
    /// printer and ends, between two of its steps (never during a
    /// start-up or a send; the app only asks while the printer is idle).
    pub stop: bool,
    /// The printer model from Settings; `None` = not chosen: the start-up
    /// waits ([`Link::NeedModel`]).
    pub model: Option<opendtf_protocol::model::PrinterModel>,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            link: Link::Checking,
            name: None,
            margin_mm: 105.0,
            request: None,
            note: None,
            changed: false,
            keep_alive: true,
            manual_cutter: false,
            jog_mm: opendtf_usb::jog::JOG_STEPS_MM[1],
            feed_mm: opendtf_usb::jog::FEED_STEPS_MM[1],
            panel_request: None,
            panel_note: None,
            hands_off: false,
            fast_startup: false,
            white_kick: false,
            fast_failed: false,
            last_startup: None,
            white_ink: WhiteTiming::default(),
            white_sent: None,
            alive: false,
            stop: false,
            model: Some(opendtf_protocol::model::PrinterModel::Pro),
        }
    }
}

pub type Handle = Arc<Mutex<Shared>>;

/// How long the white-ink setting must stay unchanged before it is sent, so
/// a value being typed (60 → 6 → 6x) never reaches the printer half-typed.
pub const WHITE_SETTLE: Duration = Duration::from_millis(1500);

/// The start-up is running (process-wide).
static STARTING: AtomicBool = AtomicBool::new(false);

pub fn starting() -> bool {
    STARTING.load(Ordering::SeqCst)
}

/// Claim the start-up slot unless a print job is running. Pairs with
/// `print::start`, which sets its flag first and then waits for this one:
/// with SeqCst on both sides at least one of the two sees the other.
fn begin_startup() -> Option<StartGuard> {
    if STARTING
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return None;
    }
    if print::busy() {
        STARTING.store(false, Ordering::SeqCst);
        return None;
    }
    Some(StartGuard)
}

struct StartGuard;
impl Drop for StartGuard {
    fn drop(&mut self) {
        STARTING.store(false, Ordering::SeqCst);
    }
}

/// Is an M1630-series board (04b4:00f1: the M1630 Pro and the original
/// M1630 look the same over USB) on the bus? Read-only. The name shown is
/// the chosen model's ([`crate::State::printer_name`]).
pub fn probe_printer() -> Option<String> {
    opendtf_usb::probe(opendtf_usb::CYPRESS_VID)
        .ok()
        .and_then(|devs| {
            devs.iter()
                .find(|d| d.product_id == 0x00f1)
                .map(|_| SERIES_NAME.to_string())
        })
}

/// What an M1630-series board is called before its model is chosen.
pub const SERIES_NAME: &str = "M1630-series printer";

/// Why the printer can't be opened although it is on USB. On Windows that is
/// usually the driver: OpenDTF needs WinUSB, which the installer sets up.
pub const NO_ACCESS: &str = if cfg!(windows) {
    "OpenDTF can't open the printer: it probably uses the Lancelot driver (for Colorbox) or none. Switch it in Settings › Printers › M1630 › Use with OpenDTF; or another program is using it."
} else {
    "The printer is in use by another program (the opendtf CLI?)."
};

/// Why the printer could not be opened.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Check {
    Absent,
    InUse,
}

fn open() -> Result<Printer, Check> {
    match Printer::open() {
        Ok(p) => Ok(p),
        Err(PrinterError::Usb(UsbError::NotFound(..))) => Err(Check::Absent),
        Err(_) => Err(Check::InUse),
    }
}

/// Read [`INIT_REGS`] (read-only).
fn read_init(p: &mut Printer) -> Result<InitRegs, PrinterError> {
    let v = p.read(&INIT_REGS)?;
    Ok(InitRegs::from_values([v[0], v[1], v[2], v[3]]))
}

/// The start-up to run, and whether it is the built-in one: extracted from
/// `capture` (and saved), else a saved script (a recorded override), else
/// the built-in start-up OpenDTF generates itself.
pub fn load_or_extract(capture: Option<&Path>) -> Result<(Script, bool), String> {
    let path = default_script_path().ok_or("no home directory to keep the start-up script in")?;
    match capture {
        Some(cap) => {
            let script = opendtf_capture::startup::script_from_file(
                cap,
                DEFAULT_DEVICE,
                DEFAULT_FROM_S,
                DEFAULT_TO_S,
            )
            .map_err(|e| format!("Couldn't read the capture {}: {e}", cap.display()))?;
            validate(&script).map_err(|e| e.to_string())?;
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)
                    .map_err(|e| format!("Couldn't create {}: {e}", dir.display()))?;
            }
            std::fs::write(&path, script.to_bytes())
                .map_err(|e| format!("Couldn't save {}: {e}", path.display()))?;
            Ok((script, false))
        }
        None => match std::fs::read(&path) {
            Ok(b) => Script::from_bytes(&b)
                .map(|s| (s, false))
                .map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Ok((opendtf_usb::startup::builtin(), true))
            }
            Err(e) => Err(format!("{}: {e}", path.display())),
        },
    }
}

pub fn script_saved() -> bool {
    default_script_path().is_some_and(|p| p.exists())
}

/// Waveform bytes per transfer for the fast start-up: 1 unless
/// `OPENDTF_FAST_STARTUP_BYTES` says otherwise (clamped to 1..=16).
pub fn fast_bytes() -> usize {
    std::env::var("OPENDTF_FAST_STARTUP_BYTES")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .unwrap_or(1)
        .clamp(1, opendtf_protocol::startup_m1630::FAST_MAX_BYTES)
}

/// What the user sees when the fast start-up fails.
pub const FAST_FAILED: &str = "Fast start-up failed; using the standard start-up next time.";

/// The start-up log (`startup.log` next to the start-up script): one line
/// per start-up with where its time went.
pub fn startup_log_path() -> Option<PathBuf> {
    default_script_path().and_then(|p| p.parent().map(|d| d.join("startup.log")))
}

/// Append `line` to the start-up log (kept under 256 KB: the older half is
/// dropped). Best effort.
fn log_startup(line: &str) {
    eprintln!("{line}");
    let Some(path) = startup_log_path() else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let mut text = std::fs::read_to_string(&path).unwrap_or_default();
    if text.len() > 256 * 1024 {
        let cut = text.len() / 2;
        let cut = text[cut..].find('\n').map_or(text.len(), |i| cut + i + 1);
        text.drain(..cut);
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    text.push_str(&format!("{stamp} {line}\n"));
    let _ = std::fs::write(&path, text);
}

/// How a start-up came about, for its log line.
#[derive(Debug, Clone)]
enum Trigger {
    /// The user asked (Start printer).
    User,
    /// The service started it: the printer was seen `seen` ago and then
    /// reported that it had finished its own start-up ([`ReadyGate`]).
    Auto { seen: Duration, ready: ReadyReport },
}

/// The one-line breakdown of a start-up.
fn breakdown(
    mode: &str,
    total: Duration,
    open: Duration,
    report: &opendtf_usb::startup::Report,
    trigger: &Trigger,
) -> String {
    let s = |d: Duration| format!("{:.2} s", d.as_secs_f64());
    let before = match trigger {
        Trigger::User => "started by the user".to_string(),
        Trigger::Auto { seen, ready } => format!(
            "automatic: printer seen {} before; released by the ready signal (4008 bit 4, 4004 00/01, \
             400F idle, 410F bit 0, unchanged {} s): {ready}",
            s(*seen),
            ReadyGate::IDLE_GUARD.as_secs(),
        ),
    };
    format!(
        "Start-up ({mode}) {} · open {} · {} · runner {} · {} transfers · {before}",
        s(total),
        s(open),
        report.timing.summary(),
        s(report.elapsed),
        report.sent,
    )
}

/// Should the service send the white-ink timing now? Only to a started
/// printer (`Ready`) that doesn't have it yet, never while a start-up, job,
/// maintenance or move runs (`busy`), and not again within
/// [`WHITE_RETRY`] of a failed try.
pub fn white_send_due(
    link: &Link,
    busy: bool,
    want: WhiteTiming,
    sent: Option<WhiteTiming>,
    failed_ago: Option<Duration>,
) -> bool {
    *link == Link::Ready
        && !busy
        && sent != Some(want)
        && failed_ago.is_none_or(|d| d >= WHITE_RETRY)
}

/// The white-ink kick at the end of the start-up. Writing a timer starts
/// its run at once, and writing it again stops a run in progress (both seen
/// on the M1630 Pro, 2026-12-24), so: write a timing whose interval is
/// longer than the runs, then the user's timing once the longer run is done.
/// Each runs once, for the user's run time.
pub fn kick_timing(t: WhiteTiming) -> WhiteTiming {
    let longest = t.stir_for_s.max(t.loop_for_s);
    // No second run may start before the user's timing goes back.
    let every = if longest > 110 { 3 } else { 2 };
    WhiteTiming {
        stir_every_min: every,
        loop_every_min: every,
        ..t
    }
}

/// When the user's timing goes back after the kick: the longer run, plus a
/// little.
pub fn white_kick_hold(user: &WhiteTiming) -> Duration {
    Duration::from_secs(u64::from(user.stir_for_s.max(user.loop_for_s)) + 2)
}

/// A start-up this soon after the last kick doesn't kick again (a
/// reconnect, or OpenDTF reopened).
pub const WHITE_KICK_AGAIN: Duration = Duration::from_secs(30 * 60);

/// After a failed white-ink send, try again this much later.
pub const WHITE_RETRY: Duration = Duration::from_secs(30);

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// "stir 60 s every 30 min, circulation 60 s every 1438 min".
pub fn white_summary(t: &WhiteTiming) -> String {
    format!(
        "stir {} s every {} min, circulation {} s every {} min",
        t.stir_for_s, t.stir_every_min, t.loop_for_s, t.loop_every_min
    )
}

/// Start the service thread.
pub fn spawn(shared: Handle, wake: rune::Waker) {
    let _ = std::thread::Builder::new()
        .name("opendtf-printer".into())
        .spawn(move || Service::new(shared, wake).run());
}

/// What [`start`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Started {
    /// A new service thread is needed (the caller spawns it).
    Spawn,
    /// The thread was still running (asked to stop, not ended yet): it
    /// carries on, no second one.
    Resumed,
    /// Already running.
    Running,
}

/// Mark the service as running, under the lock, so there is never more
/// than one: a thread still ending is kept instead of starting another.
pub fn start(shared: &Handle) -> Started {
    let Ok(mut s) = shared.lock() else {
        return Started::Running;
    };
    match (s.alive, s.stop) {
        (true, true) => {
            s.stop = false;
            Started::Resumed
        }
        (true, false) => Started::Running,
        (false, _) => {
            s.alive = true;
            s.stop = false;
            s.link = Link::Checking;
            s.changed = true;
            Started::Spawn
        }
    }
}

/// Ask the service to let go of the printer and end (Settings › Printer
/// tools off). The UI only asks while nothing runs on the printer.
pub fn stop(shared: &Handle) {
    if let Ok(mut s) = shared.lock() {
        s.request = None;
        s.panel_request = None;
        if s.alive {
            s.stop = true;
        }
        s.link = Link::Absent;
        s.name = None;
        s.white_sent = None;
    }
}

struct Service {
    shared: Handle,
    wake: rune::Waker,
    last_probe: Option<Instant>,
    /// When the probe last saw the printer appear.
    seen_at: Option<Instant>,
    /// The ready wait: when it began, and the gate.
    gate: Option<(Instant, ReadyGate)>,
    /// The device, held open during the ready wait.
    gate_dev: Option<Printer>,
    last_check: Option<Instant>,
    check_needed: bool,
    panel_session: bool,
    /// The device, held while idle and Ready (panel keys).
    held: Option<Printer>,
    keys: PanelKeys,
    /// When this service last asked the UI for an action (a busy period
    /// that starts soon after is that action).
    asked: Option<Instant>,
    /// The current busy period runs an action the panel asked for.
    ours: bool,
    /// When a white-ink send last failed.
    white_failed: Option<Instant>,
    /// The Settings timing last seen and when it changed: a send waits
    /// until it has been unchanged for [`WHITE_SETTLE`] (no half-typed
    /// values reach the printer).
    white_seen: Option<(WhiteTiming, Instant)>,
    /// After a start-up with the white-ink kick: the user's timing waits
    /// until then ([`white_kick_hold`]).
    white_hold: Option<Instant>,
    /// When the last white-ink kick was written (once per
    /// [`WHITE_KICK_AGAIN`]).
    white_kicked: Option<Instant>,
}

impl Service {
    fn new(shared: Handle, wake: rune::Waker) -> Self {
        Self {
            shared,
            wake,
            last_probe: None,
            seen_at: None,
            gate: None,
            gate_dev: None,
            last_check: None,
            check_needed: true,
            panel_session: false,
            held: None,
            keys: PanelKeys::new(),
            asked: None,
            ours: false,
            white_failed: None,
            white_seen: None,
            white_hold: None,
            white_kicked: None,
        }
    }

    fn update(&self, f: impl FnOnce(&mut Shared)) {
        if let Ok(mut s) = self.shared.lock() {
            f(&mut s);
            s.changed = true;
        }
        (self.wake)();
    }

    fn set_link(&self, link: Link) {
        let same = self.shared.lock().map(|s| s.link == link).unwrap_or(false);
        if !same {
            self.update(|s| s.link = link);
        }
    }

    fn link(&self) -> Link {
        self.shared
            .lock()
            .map(|s| s.link.clone())
            .unwrap_or(Link::Checking)
    }

    /// Let go of the panel's device (start-up, a check, keep-alive off).
    fn release_panel(&mut self) {
        if self.held.take().is_some() {
            self.keys.lost(self.ours);
        }
    }

    /// Let go of the device entirely (busy, hands off, a request).
    fn release(&mut self) {
        self.release_panel();
        self.gate_dev = None;
    }

    /// Printer tools turned off: let go of the device, then end (`true`).
    /// The flag is looked at again after letting go, under the lock, so a
    /// turn back on meanwhile keeps this thread instead of starting another.
    fn stopping(&mut self) -> bool {
        if !self.shared.lock().is_ok_and(|s| s.stop) {
            return false;
        }
        self.release();
        self.gate = None;
        self.panel_session = false;
        let Ok(mut s) = self.shared.lock() else {
            return true;
        };
        if s.stop {
            s.stop = false;
            s.alive = false;
            true
        } else {
            false
        }
    }

    fn run(mut self) {
        loop {
            // Printer tools turned off (only ever asked while idle).
            if self.stopping() {
                return;
            }
            // A print job, maintenance or a manual action owns the printer
            // (and its panel) until it ends.
            if print::busy() {
                if !self.ours && self.asked.is_some_and(|t| t.elapsed() < REQUEST_TIMEOUT) {
                    self.ours = true;
                }
                self.asked = None;
                self.release();
                self.panel_session = false;
                std::thread::sleep(BUSY_TICK);
                continue;
            }
            self.ours = false;
            if self.shared.lock().is_ok_and(|s| s.hands_off) {
                self.release();
                self.panel_session = false;
                std::thread::sleep(TICK);
                continue;
            }
            let request = self.shared.lock().ok().and_then(|mut s| s.request.take());
            if let Some(r) = request {
                self.release();
                self.gate = None;
                match r {
                    Request::Start => self.start_up(None, Trigger::User),
                    Request::StartFrom(p) => self.start_up(Some(p), Trigger::User),
                    Request::Recheck => {
                        self.panel_session = false;
                        self.check_needed = true;
                        self.last_check = None;
                        self.last_probe = None;
                    }
                }
                continue;
            }
            if self.last_probe.is_none_or(|t| t.elapsed() >= PROBE_EVERY) {
                self.last_probe = Some(Instant::now());
                self.probe();
            }
            let every = if self.gate.is_some() {
                ReadyGate::EVERY
            } else {
                PROBE_EVERY
            };
            let retry = self.last_check.is_none_or(|t| t.elapsed() >= every);
            if self.check_needed && retry && self.link() != Link::Absent {
                self.release_panel();
                self.last_check = Some(Instant::now());
                self.check();
            }
            self.send_white_ink();
            if self.link() == Link::Ready && self.panel_tick() {
                std::thread::sleep(panel::TICK);
            } else {
                self.release_panel();
                std::thread::sleep(TICK);
            }
        }
    }

    /// Send the white-ink timing from Settings if the started printer
    /// doesn't have it yet ([`white_send_due`]), holding the busy flag so no
    /// job, maintenance or move can start meanwhile. Logged in the support
    /// log.
    fn send_white_ink(&mut self) {
        // The start-up's kick runs first: the user's timing after it.
        if let Some(until) = self.white_hold {
            if Instant::now() < until {
                return;
            }
            self.white_hold = None;
        }
        let Some((want, sent)) = self
            .shared
            .lock()
            .ok()
            .map(|s| (s.white_ink, s.white_sent.map(|w| w.0)))
        else {
            return;
        };
        // Wait until the setting has stopped changing (typing a value).
        match self.white_seen {
            Some((seen, at)) if seen == want => {
                if at.elapsed() < WHITE_SETTLE {
                    return;
                }
            }
            _ => {
                self.white_seen = Some((want, Instant::now()));
                if sent.is_some() {
                    return;
                }
            }
        }
        let busy = print::busy() || starting();
        let failed = self.white_failed.map(|t| t.elapsed());
        if !white_send_due(&self.link(), busy, want, sent, failed) {
            return;
        }
        // No job, maintenance, move or start-up can begin while this is held.
        let Some(_busy) = print::claim_busy() else {
            return;
        };
        if starting() {
            return;
        }
        let mut lines = Vec::new();
        // The panel's device if the service holds it, else opened for this.
        let mut own = None;
        let result = (|| -> Result<(), String> {
            let p = match self.held.as_mut() {
                Some(p) => p,
                None => own.insert(Printer::open().map_err(|e| e.to_string())?),
            };
            p.set_white_ink(want);
            p.white_timing_set(want, &mut |l| lines.push(l.to_string()))
                .map_err(|e| e.to_string())
        })();
        drop(own);
        match result {
            Ok(()) => {
                self.white_failed = None;
                crate::support::info(format!(
                    "White ink sent to the printer: {}",
                    white_summary(&want)
                ));
                self.update(|s| s.white_sent = Some((want, now_ms())));
            }
            Err(e) => {
                self.white_failed = Some(Instant::now());
                self.release_panel();
                crate::support::warn(format!(
                    "White ink not sent ({}): {e}; {}",
                    white_summary(&want),
                    lines.join("; ")
                ));
            }
        }
    }

    /// One panel tick on the held device (opened if needed). `false` = not
    /// possible now (keep-alive off, start-up, the device in use).
    fn panel_tick(&mut self) -> bool {
        let Some(cfg) = self.shared.lock().ok().map(|s| {
            (
                s.keep_alive,
                panel::Config {
                    margin_mm: s.margin_mm,
                    jog_mm: s.jog_mm,
                    feed_mm: s.feed_mm,
                    manual_cutter: s.manual_cutter,
                    max_target: 0,
                },
            )
        }) else {
            return false;
        };
        let (keep_alive, mut cfg) = cfg;
        if !keep_alive || starting() {
            return false;
        }
        if self.held.is_none() {
            // Busy (the CLI has it) or gone: skip quietly.
            let Ok(mut p) = Printer::open() else {
                return false;
            };
            if self.panel_session {
                p.assume_panel_session();
            }
            self.held = Some(p);
        }
        if let Some(note) = self
            .shared
            .lock()
            .ok()
            .and_then(|mut s| s.panel_note.take())
            && let Some(p) = &self.held
        {
            self.keys.note(&note, p.now());
        }
        let Some(p) = self.held.as_mut() else {
            return false;
        };
        cfg.max_target = p.limits().max_target;
        match self.keys.tick(p, &cfg) {
            Ok(action) => {
                self.panel_session = true;
                if let Some(a) = action {
                    self.asked = Some(Instant::now());
                    self.update(|s| s.panel_request = Some(a));
                }
                true
            }
            Err(_) => {
                self.panel_session = false;
                self.release();
                false
            }
        }
    }

    fn probe(&mut self) {
        let now = probe_printer();
        let before = self.shared.lock().ok().and_then(|s| s.name.clone());
        if now == before {
            return;
        }
        if now.is_some() {
            // (Re)appeared: read its state.
            self.seen_at = Some(Instant::now());
            self.gate = None;
            self.gate_dev = None;
            self.check_needed = true;
            self.last_check = None;
            self.update(|s| {
                s.name = now;
                s.link = Link::Checking;
            });
        } else {
            self.release();
            self.panel_session = false;
            self.update(|s| {
                s.name = None;
                s.link = Link::Absent;
                // Power cycled or unplugged: it gets the timing again with
                // its next start-up.
                s.white_sent = None;
            });
        }
    }

    /// One reading of the ready wait (the device stays open in between).
    fn check(&mut self) {
        let dev = match self.gate_dev.take() {
            Some(p) => Ok(p),
            None => open(),
        };
        let mut p = match dev {
            Ok(p) => p,
            Err(Check::Absent) => {
                self.check_needed = false;
                self.gate = None;
                return self.set_link(Link::Absent);
            }
            // Retry on the next tick.
            Err(Check::InUse) => return self.set_link(Link::InUse),
        };
        let regs = match read_init(&mut p) {
            Ok(r) => r,
            // Closed; retry on the next tick.
            Err(_) => return self.set_link(Link::InUse),
        };
        // Blocking states (safety / end stop): show, never act.
        if opendtf_usb::printer::status_blocking(regs.r400f) {
            self.check_needed = false;
            self.gate = None;
            return self.set_link(Link::Unverified(regs));
        }
        // Which printer is it? Nothing starts until the user says (read
        // again each tick; the ready wait starts once a model is chosen).
        if self.shared.lock().is_ok_and(|s| s.model.is_none()) {
            drop(p);
            self.gate = None;
            self.check_needed = true;
            return self.set_link(Link::NeedModel);
        }
        let (since, gate) = self
            .gate
            .get_or_insert_with(|| (Instant::now(), ReadyGate::new()));
        match gate.check(since.elapsed(), regs) {
            // The printer runs its own power-on routine (board boot,
            // "clearing", a clean with its pump): wait, never interrupt it
            // (the app once did, 2026-12-18). Read again soon.
            Ready::Waiting(_) => {
                self.gate_dev = Some(p);
                self.check_needed = true;
                self.set_link(Link::Busy);
            }
            Ready::TimedOut(report) => {
                drop(p);
                self.gate = None;
                self.check_needed = false;
                let line = format!(
                    "Automatic start-up not run: the printer did not report that it finished its own start-up within {} s ({report}). Use Start printer.",
                    ReadyGate::FALLBACK.as_secs()
                );
                log_startup(&line);
                self.update(|s| s.last_startup = Some(line));
                self.set_link(Link::NotReady(regs));
            }
            // Like Colorbox: run the start-up every time the app opens and
            // whenever the printer reappears (re-plugged or power cycled);
            // re-running it on a started printer is harmless.
            Ready::Done(ready) => {
                drop(p);
                self.gate = None;
                let trigger = Trigger::Auto {
                    seen: self.seen_at.map(|t| t.elapsed()).unwrap_or_default(),
                    ready,
                };
                self.start_up(None, trigger);
            }
        }
    }

    /// Run the start-up (extracting the script from `capture` first if given).
    fn start_up(&mut self, capture: Option<PathBuf>, trigger: Trigger) {
        let t0 = Instant::now();
        if capture.is_some() {
            self.update(|s| s.note = Some("Reading the start-up capture…".into()));
        }
        let (mut script, builtin) = match load_or_extract(capture.as_deref()) {
            Ok(s) => s,
            Err(e) => return self.set_link(Link::Failed(e)),
        };
        let white = self
            .shared
            .lock()
            .map(|s| s.white_ink)
            .unwrap_or_default()
            .or_default();
        // The white-ink kick: the built-in start-up writes both timers with
        // a 1-minute interval (the user's timing goes back afterwards).
        let kick = builtin
            && self.shared.lock().is_ok_and(|s| s.white_kick)
            && self
                .white_kicked
                .is_none_or(|t| t.elapsed() >= WHITE_KICK_AGAIN);
        let user_white = white;
        let white = if kick { kick_timing(white) } else { white };
        // The fast start-up replaces only the built-in one.
        let fast = builtin && self.shared.lock().is_ok_and(|s| s.fast_startup);
        let k = fast_bytes();
        // The printer's profile decides whether the circulation goes on.
        let model = self
            .shared
            .lock()
            .ok()
            .and_then(|s| s.model)
            .unwrap_or_default();
        if fast {
            script = opendtf_usb::startup::builtin_fast_for(model, k, white);
        } else if builtin {
            // The user's white-ink timing in its register block (the
            // Lancelot defaults give exactly the golden start-up).
            script = opendtf_usb::startup::builtin_for(model, white);
        }
        let opts = match (builtin, fast) {
            (true, true) => RunOptions::fast(),
            (true, false) => RunOptions::builtin(),
            _ => RunOptions::default(),
        };
        let mode = match (builtin, fast) {
            (true, true) => format!("fast, {k} byte{}/transfer", if k == 1 { "" } else { "s" }),
            (true, false) => "standard".to_string(),
            _ => "recorded script".to_string(),
        };
        let Some(_guard) = begin_startup() else {
            self.update(|s| {
                s.note = Some("Start-up waits until the print job has finished.".into())
            });
            self.check_needed = true;
            return;
        };
        self.set_link(Link::Starting { percent: 0 });
        let mut open_t = Duration::ZERO;
        let result = (|| -> Result<opendtf_usb::startup::Report, String> {
            let t = Instant::now();
            let mut p = open().map_err(|c| match c {
                Check::Absent => "The printer isn't on USB.".to_string(),
                _ => NO_ACCESS.to_string(),
            })?;
            open_t = t.elapsed();
            let mut shown = 0;
            opendtf_usb::startup::run(&mut p, &script, opts, &mut |e| {
                if let Event::Step { fraction, .. } = e {
                    let pct = (fraction * 100.0).floor().min(100.0) as u32;
                    if pct != shown {
                        shown = pct;
                        self.update(|s| s.link = Link::Starting { percent: pct });
                    }
                }
            })
            .map_err(|e| e.to_string())
        })();
        match result {
            Ok(report) => {
                let total = t0.elapsed();
                let line = breakdown(&mode, total, open_t, &report, &trigger);
                log_startup(&line);
                self.panel_session = false;
                self.keys.lost(false);
                self.check_needed = false;
                if builtin {
                    crate::support::info(format!(
                        "White ink sent with the start-up: {}",
                        white_summary(&white)
                    ));
                }
                if kick {
                    crate::support::info(format!(
                        "White ink: stir and circulation now; back to {} after {} s",
                        white_summary(&user_white),
                        white_kick_hold(&user_white).as_secs()
                    ));
                    self.white_hold = Some(Instant::now() + white_kick_hold(&user_white));
                    self.white_kicked = Some(Instant::now());
                }
                self.white_failed = None;
                self.update(|s| {
                    s.link = Link::Ready;
                    s.note = Some(format!("Printer started in {:.0} s.", total.as_secs_f64()));
                    s.last_startup = Some(line);
                    // A recorded script carries the vendor's timing: the
                    // service sends the user's right after.
                    s.white_sent = builtin.then(|| (white, now_ms()));
                });
            }
            Err(e) => {
                let line = format!(
                    "Start-up ({mode}) failed after {:.2} s: {e}",
                    t0.elapsed().as_secs_f64()
                );
                log_startup(&line);
                if fast {
                    // Never again until the user turns it back on.
                    self.update(|s| {
                        s.fast_startup = false;
                        s.fast_failed = true;
                        s.last_startup = Some(line);
                    });
                    self.set_link(Link::Failed(format!("{FAST_FAILED} ({e})")));
                } else {
                    self.update(|s| s.last_startup = Some(line));
                    self.set_link(Link::Failed(e));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_white_kick_runs_once_for_the_users_run_time() {
        let user = WhiteTiming {
            loop_every_min: 1438,
            loop_for_s: 60,
            stir_every_min: 30,
            stir_for_s: 45,
        };
        let k = kick_timing(user);
        // The runs keep the user's times; the interval outlasts them.
        assert_eq!((k.stir_for_s, k.loop_for_s), (45, 60));
        assert_eq!((k.stir_every_min, k.loop_every_min), (2, 2));
        let hold = white_kick_hold(&user);
        assert_eq!(hold, Duration::from_secs(62));
        assert!(hold < Duration::from_secs(u64::from(k.stir_every_min) * 60));
        // The longest run time: a 3-minute interval, still no second run.
        let long = WhiteTiming {
            stir_for_s: 120,
            ..user
        };
        let kl = kick_timing(long);
        assert_eq!(kl.stir_every_min, 3);
        assert!(white_kick_hold(&long) < Duration::from_secs(180));
        // Inside the ranges the printer was tested with.
        assert!(opendtf_protocol::startup_m1630::WHITE_INTERVAL_MIN_RANGE.contains(&3));
        // The user's timing is then due again (it differs from the kick).
        assert!(white_send_due(&Link::Ready, false, user, Some(k), None));
    }

    use super::*;

    /// Printer tools off: the service ends at its next step, having let go
    /// of the printer, and a start meanwhile keeps the same thread (never
    /// two). Nothing here opens USB.
    #[test]
    fn the_service_stops_when_asked_and_never_runs_twice() {
        let shared: Handle = Default::default();
        let mut svc = Service::new(shared.clone(), Arc::new(|| {}));
        // Not asked: it carries on.
        assert!(!svc.stopping());
        assert_eq!(start(&shared), Started::Spawn);
        assert!(shared.lock().unwrap().alive);
        assert_eq!(start(&shared), Started::Running, "one at a time");
        // Asked to stop, then on again before the thread looked: it stays.
        stop(&shared);
        assert_eq!(shared.lock().unwrap().link, Link::Absent);
        assert_eq!(start(&shared), Started::Resumed);
        assert!(!svc.stopping(), "resumed: keeps running");
        // Asked to stop: it lets go, ends and says so.
        shared.lock().unwrap().panel_request = Some(PanelAction::Cut);
        shared.lock().unwrap().request = Some(Request::Start);
        stop(&shared);
        {
            let d = shared.lock().unwrap();
            assert!(d.stop && d.alive);
            assert!(d.request.is_none(), "a start-up asked for is dropped");
            assert!(d.panel_request.is_none(), "so is a panel key");
        }
        assert!(svc.stopping());
        assert!(svc.held.is_none() && svc.gate_dev.is_none(), "let go");
        let d = shared.lock().unwrap();
        assert!(!d.alive && !d.stop);
        drop(d);
        // Started again later: a new thread.
        assert_eq!(start(&shared), Started::Spawn);
    }

    #[test]
    fn white_ink_goes_only_to_a_started_idle_printer_that_lacks_it() {
        let d = WhiteTiming::default();
        let t = WhiteTiming {
            stir_every_min: 20,
            ..d
        };
        // Started, idle, not sent yet (a change, or a recorded start-up).
        assert!(white_send_due(&Link::Ready, false, t, Some(d), None));
        assert!(white_send_due(&Link::Ready, false, t, None, None));
        // Never while a job, maintenance, move or start-up runs: later.
        assert!(!white_send_due(&Link::Ready, true, t, Some(d), None));
        // Not started (or starting, absent): with the next start-up.
        for l in [
            Link::Absent,
            Link::Checking,
            Link::Busy,
            Link::InUse,
            Link::Starting { percent: 40 },
            Link::Failed("x".into()),
        ] {
            assert!(!white_send_due(&l, false, t, None, None), "{l:?}");
        }
        // Already there: nothing to send.
        assert!(!white_send_due(&Link::Ready, false, t, Some(t), None));
        // A failed send waits before the next try.
        let soon = Some(Duration::from_secs(1));
        assert!(!white_send_due(&Link::Ready, false, t, Some(d), soon));
        assert!(white_send_due(
            &Link::Ready,
            false,
            t,
            Some(d),
            Some(WHITE_RETRY)
        ));
    }
}
