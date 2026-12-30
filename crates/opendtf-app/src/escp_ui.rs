//! Printers on OpenDTF's own driver (the `epson-escp` backend): Epson
//! inkjets with a printer profile, first the ET-2800 Series. OpenDTF makes
//! the whole job itself (color, dots, passes) and sends it over Wi-Fi (the
//! printer's raw port 9100) or USB (its printer interface); no Epson
//! software is used or changed.
//!
//! Found by Bonjour (a one-shot mDNS query, [`opendtf_usb::escp::discover`])
//! or by the profile's USB id, or by a typed IP address whose model is
//! checked over the network first (IPP, read-only). The same printer on
//! Wi-Fi and USB is one printer with two connections. Every job passes
//! the checker before anything is sent; tests and scenes only say what
//! they would send. The M1630 and the computer's printers are untouched.

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use opendtf_protocol::escp::{EscpProfile, JobInfo, St2, Summary};
use opendtf_protocol::netfind::{Found, same_model};
use rune::{Latest, Pixels};
use serde::{Deserialize, Serialize};

use crate::State;

/// The most of these printers a user can add.
pub const MAX_ESCP: usize = 4;
/// `sheet_printer` values for these printers start with this.
pub const SHEET_PREFIX: &str = "escp:";
/// How long a Bonjour look takes.
const DISCOVER_FOR: Duration = Duration::from_millis(1800);
/// How often states are read while Settings › Printers, Details… or the
/// Print dialog is on screen (gently: and when one opens, and after a job).
const STATUS_EVERY: Duration = Duration::from_secs(30);
/// Rough drop volumes (small, medium, large), picoliters, for the ink
/// estimate only (not measured on this printer yet).
const DROP_PL: [f64; 3] = [3.3, 8.0, 15.0];
/// Rough seconds per pass, for the time estimate.
const SECONDS_PER_PASS: f64 = 1.0;

/// The profiles with OpenDTF's own driver (built in).
pub fn profiles() -> Vec<EscpProfile> {
    opendtf_protocol::escp::check_profile(opendtf_protocol::escp::ET2800)
        .into_iter()
        .collect()
}

pub fn profile(id: &str) -> Option<EscpProfile> {
    profiles().into_iter().find(|p| p.id == id)
}

/// The profile a network model name belongs to, if any.
pub fn profile_for_model(model: &str) -> Option<EscpProfile> {
    profiles()
        .into_iter()
        .find(|p| same_model(model, &p.network_name))
}

/// A printer added on OpenDTF's driver.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct EscpPrinter {
    pub id: String,
    /// Its profile (`epson-et2800`).
    pub profile: String,
    pub name: String,
    pub wifi: Option<WifiConn>,
    /// Reached over USB too.
    pub usb: bool,
    /// The connection printing uses (with both).
    pub use_usb: bool,
    /// Mirror the page (sublimation and other transfer paper).
    pub mirror: bool,
    /// The paper (one of the profile's ids; empty = its default).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub paper: String,
    /// The ink in the printer, as the setup asked: `sublimation` (the
    /// built-in color set's ink), `epson` (Epson's own ink), or empty (not
    /// asked).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub ink: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WifiConn {
    pub ip: String,
    /// The name it announces on the network (empty when typed).
    pub found_as: String,
    /// Typed by hand: its model is checked before every print.
    pub typed: bool,
}

impl EscpPrinter {
    /// Its profile, on its paper.
    pub fn profile(&self) -> Option<EscpProfile> {
        let p = profile(&self.profile)?;
        Some(p.with_paper(&self.paper).unwrap_or(p))
    }

    /// Its paper's name ("Letter (8.5 × 11 in)").
    pub fn paper_name(&self) -> String {
        self.profile()
            .map_or_else(|| "Letter".into(), |p| p.paper().name.clone())
    }

    /// Its paper's short name ("Letter", "A4").
    pub fn paper_short(&self) -> String {
        self.paper_name()
            .split(" (")
            .next()
            .unwrap_or("")
            .to_string()
    }

    /// Wi-Fi or USB, as printing goes.
    pub fn via_usb(&self) -> bool {
        self.usb && (self.use_usb || self.wifi.is_none())
    }

    /// "Wi-Fi · 192.168.1.72" or "USB".
    pub fn connection_label(&self) -> String {
        match (&self.wifi, self.via_usb()) {
            (Some(w), false) => format!("Wi-Fi · {}", w.ip),
            _ => "USB".into(),
        }
    }

    /// The row's line: "Wi-Fi · 192.168.1.72 · Letter · 360 dpi".
    pub fn summary(&self) -> String {
        format!(
            "{} · {} · 360 dpi{}",
            self.connection_label(),
            self.paper_short(),
            if self.mirror { " · mirrored" } else { "" }
        )
    }

    fn raw_addr(&self) -> Option<SocketAddr> {
        let ip: Ipv4Addr = self.wifi.as_ref()?.ip.parse().ok()?;
        Some(SocketAddr::from((ip, opendtf_usb::escp::RAW_PORT)))
    }
}

/// The printer's color set, as its profile names it (the ink it's for).
pub fn color_name(p: &EscpPrinter) -> String {
    p.profile()
        .and_then(|q| q.file.color.map(|c| c.name))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "Built in for this printer".into())
}

/// What a printer is doing, as last read.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum EscpState {
    #[default]
    Unknown,
    /// Answers on its raw port, but gave no status (no IPP).
    Online,
    /// Plugged in by USB; its status couldn't be read.
    Connected,
    Ready,
    Printing,
    InkLow,
    InkEmpty,
    OutOfPaper,
    Jammed,
    CoverOpen,
    /// Stopped for another reason the printer gave.
    Stopped,
    /// Wi-Fi: nothing answers at its address.
    Offline,
    /// USB: not plugged in.
    NotFound,
}

impl EscpState {
    pub fn label(&self) -> &'static str {
        match self {
            EscpState::Unknown => "Looking…",
            EscpState::Online => "Online",
            EscpState::Connected => "Connected",
            EscpState::Ready => "Ready",
            EscpState::Printing => "Printing",
            EscpState::InkLow => "Ink low",
            EscpState::InkEmpty => "Ink empty",
            EscpState::OutOfPaper => "Out of paper",
            EscpState::Jammed => "Paper jam",
            EscpState::CoverOpen => "Cover open",
            EscpState::Stopped => "Stopped",
            EscpState::Offline => "Offline",
            EscpState::NotFound => "Not connected",
        }
    }

    /// Can't print at all: nothing to send to.
    pub fn unreachable(&self) -> bool {
        matches!(self, EscpState::Offline | EscpState::NotFound)
    }

    /// Worth a warning before printing (the print still goes).
    pub fn warning(&self) -> Option<&'static str> {
        match self {
            EscpState::InkEmpty => Some(
                "The printer says an ink is empty. Refill it first, or colors will be missing.",
            ),
            EscpState::OutOfPaper => Some("The printer says it's out of paper. Load paper first."),
            EscpState::Jammed => Some("The printer reports a paper jam. Clear it first."),
            EscpState::CoverOpen => Some("The printer's cover is open. Close it first."),
            EscpState::Stopped => Some("The printer has stopped. Check its screen first."),
            _ => None,
        }
    }
}

/// One ink's level, as the printer reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct Ink {
    /// C, M, Y or K.
    pub color: char,
    pub pct: u8,
    /// At or under the printer's own low mark.
    pub low: bool,
}

/// A printer's state and its ink levels (C M Y K order; empty when not
/// reported).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EscpStatus {
    pub state: EscpState,
    pub inks: Vec<Ink>,
}

/// Inks in C M Y K order.
fn cmyk_order(mut v: Vec<Ink>) -> Vec<Ink> {
    v.sort_by_key(|i| "CMYK".find(i.color).unwrap_or(9));
    v.dedup_by_key(|i| i.color);
    v
}

/// The state and inks from an IPP status (Wi-Fi).
pub fn from_ipp(st: &opendtf_protocol::netfind::IppStatus) -> EscpStatus {
    let inks = cmyk_order(
        st.markers
            .iter()
            .filter(|m| m.is_ink() && m.level >= 0)
            .filter_map(|m| {
                Some(Ink {
                    color: m.ink()?,
                    pct: m.level.clamp(0, 100) as u8,
                    low: m.low_level.is_some_and(|l| m.level <= l),
                })
            })
            .collect(),
    );
    let state = if st.has("media-jam") {
        EscpState::Jammed
    } else if st.has("media-empty") || st.has("media-needed") {
        EscpState::OutOfPaper
    } else if st.has("cover-open") || st.has("door-open") || st.has("interlock-open") {
        EscpState::CoverOpen
    } else if st.has("marker-supply-empty") || st.has("toner-empty") {
        EscpState::InkEmpty
    } else if st.has("offline") || st.has("shutdown") {
        EscpState::Offline
    } else if st.state == Some(4) {
        EscpState::Printing
    } else if st.state == Some(5) {
        EscpState::Stopped
    } else if st.has("marker-supply-low") || st.has("toner-low") {
        EscpState::InkLow
    } else {
        EscpState::Ready
    };
    EscpStatus { state, inks }
}

/// What the Add a printer sheet has picked.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pick {
    Found(usize),
    Usb(usize),
    Typed,
}

/// The Add a printer sheet.
#[derive(Default)]
pub struct AddSheet {
    pub pick: Option<Pick>,
    /// On the network (Bonjour), when looked.
    pub found: Option<Result<Vec<Found>, String>>,
    /// Profiles whose USB id is plugged in, when looked.
    pub usb: Option<Vec<String>>,
    pub ip: rune::TextEdit,
    /// The model picked for a typed address (a profile id).
    pub model: Option<String>,
    /// The typed address's check: the model it reported, or why not.
    pub check: Option<Result<String, String>>,
    pub checking: bool,
}

/// A planned job for the print dialog.
#[derive(Clone)]
pub struct EscpPlanned {
    pub key: String,
    pub result: Result<PlannedJob, String>,
}

#[derive(Clone)]
pub struct PlannedJob {
    pub bytes: std::sync::Arc<Vec<u8>>,
    pub summary: Summary,
    pub thumb: Option<Pixels>,
}

impl PlannedJob {
    /// Ink in ml per channel (K C M Y), rough.
    pub fn ink_ml(&self) -> [f64; 4] {
        std::array::from_fn(|ch| {
            let l = self.summary.levels[ch];
            (0..3).map(|i| l[i] as f64 * DROP_PL[i]).sum::<f64>() * 1e-9
        })
    }
    pub fn seconds(&self) -> f64 {
        self.summary.passes as f64 * SECONDS_PER_PASS
    }
}

/// The print dialog with one of these printers.
pub struct EscpDialog {
    pub id: String,
    asked: Option<String>,
    pub planned: Option<EscpPlanned>,
}

/// What a send carries.
struct SendInput {
    name: String,
    profile: EscpProfile,
    bytes: std::sync::Arc<Vec<u8>>,
    to: Target,
    dry_run: bool,
    ctl: std::sync::Arc<opendtf_usb::escp::SendControl>,
}

#[derive(Clone)]
enum Target {
    Wifi {
        addr: SocketAddr,
        /// Typed by hand: the model must answer and match.
        typed: bool,
    },
    Usb,
}

/// How a send ended: its message, and whether it was stopped.
pub type SendResult = Result<(String, bool), String>;

/// The message for a stopped send.
const STOPPED: &str = "Stopped. The page was ended at the next pass and ejects.";

impl SendInput {
    fn run(self) -> SendResult {
        use opendtf_usb::escp::Sent;
        let kb = self.bytes.len().div_ceil(1024);
        let stopped = |r: Sent, ok: String| match r {
            Sent::Done(_) => (ok, false),
            Sent::Stopped { .. } => (format!("{} {STOPPED}", self.name), true),
        };
        if self.dry_run {
            // Tests and scenes: say what would be sent (or that it stopped).
            if self.ctl.stop.load(std::sync::atomic::Ordering::SeqCst) {
                return Ok((format!("{} {STOPPED}", self.name), true));
            }
            return Ok((
                match &self.to {
                    Target::Wifi { addr, .. } => {
                        format!("Would send {kb} KB to {} at {addr}.", self.name)
                    }
                    Target::Usb => format!("Would send {kb} KB to {} over USB.", self.name),
                },
                false,
            ));
        }
        match &self.to {
            Target::Wifi { addr, typed } => {
                // The model, checked before every print.
                let ipp = SocketAddr::from((addr.ip(), 631));
                match ipp_status(ipp, Duration::from_secs(3)).and_then(|st| {
                    st.model
                        .ok_or_else(|| "The printer didn't say its model.".to_string())
                }) {
                    Ok(m) if !same_model(&m, &self.profile.network_name) => {
                        return Err(format!(
                            "The printer at {} says it's a {m}, not an {}. Nothing was sent.",
                            addr.ip(),
                            self.profile.network_name
                        ));
                    }
                    Ok(_) => {}
                    Err(e) if *typed => {
                        return Err(format!(
                            "{e} Its model can't be checked, so nothing was sent."
                        ));
                    }
                    Err(_) => {}
                }
                let r = opendtf_usb::escp::send_tcp_ctl(
                    *addr,
                    &self.bytes,
                    &self.profile,
                    Duration::from_secs(20),
                    &self.ctl,
                )
                .map_err(|e| e.to_string())?;
                Ok(stopped(r, format!("Sent to {} on Wi-Fi.", self.name)))
            }
            Target::Usb => {
                if crate::windows() {
                    return Err(USB_WINDOWS_LATER.into());
                }
                let (vid, pid) = self.profile.usb;
                if !opendtf_usb::escp::usb_present(vid, pid) {
                    return Err(format!("{} isn't connected by USB.", self.name));
                }
                let mut b =
                    opendtf_usb::escp::open_usb(&self.profile).map_err(|e| e.to_string())?;
                let r =
                    opendtf_usb::escp::send_usb_ctl(&mut b, &self.bytes, &self.profile, &self.ctl)
                        .map_err(|e| e.to_string())?;
                Ok(stopped(r, format!("Sent to {} over USB.", self.name)))
            }
        }
    }
}

/// A send under way (its printer, progress and stop).
pub struct EscpSending {
    pub id: String,
    pub ctl: std::sync::Arc<opendtf_usb::escp::SendControl>,
    pub total: usize,
    /// A queued job's send (its end goes to the queue).
    pub queued: bool,
}

/// A network printer's model, state and ink (read-only): IPP over plain
/// HTTP, and when the printer only talks TLS (Epson answers plain HTTP with
/// 426 Upgrade Required) IPP over TLS with OpenDTF's own client. Printers
/// use their own self-signed certificates, so that client doesn't check the
/// certificate; nothing but the read-only status request is sent. A failure is logged once per printer and reason (INFO).
pub fn ipp_status(
    addr: SocketAddr,
    timeout: Duration,
) -> Result<opendtf_protocol::netfind::IppStatus, String> {
    let plain = opendtf_usb::escp::status_at(addr, timeout);
    let r = match plain {
        Ok(st) => Ok(st),
        Err(e) => match ipp_status_tls(addr, timeout) {
            Ok(st) => Ok(st),
            Err(t) => Err(format!("{e} Over TLS: {t}")),
        },
    };
    note_ipp(addr, r.as_ref().err());
    r
}

/// IPP over TLS (`ipps://<ip>:631/ipp/print`), with OpenDTF's own TLS
/// client for printer status ([`crate::https::printer_status_tls`]).
fn ipp_status_tls(
    addr: SocketAddr,
    timeout: Duration,
) -> Result<opendtf_protocol::netfind::IppStatus, String> {
    let host = addr.ip();
    let body = opendtf_protocol::netfind::ipp_request_body(
        &format!("ipps://{host}:{}/ipp/print", addr.port()),
        &opendtf_protocol::netfind::STATUS_ATTRS,
    );
    let out = crate::https::printer_status_tls(addr, &body, timeout)?;
    opendtf_protocol::netfind::ipp_status_body(&out)
        .ok_or_else(|| format!("a {} byte reply that didn't parse", out.len()))
}

/// Log an IPP failure once per printer and reason (and when it recovers).
fn note_ipp(addr: SocketAddr, err: Option<&String>) {
    use std::sync::Mutex;
    static LAST: Mutex<Vec<(SocketAddr, Option<String>)>> = Mutex::new(Vec::new());
    let Ok(mut last) = LAST.lock() else {
        return;
    };
    let now = err.cloned();
    let was = last.iter().position(|(a, _)| *a == addr);
    let changed = match was {
        Some(i) => last[i].1 != now,
        None => now.is_some(),
    };
    if !changed {
        return;
    }
    match &now {
        Some(e) => crate::support::info(format!("IPP status from {addr} failed: {e}")),
        None => crate::support::info(format!("IPP status from {addr} works again")),
    }
    match was {
        Some(i) => last[i].1 = now,
        None => last.push((addr, now)),
    }
}

/// Windows: USB printing needs OpenDTF's USB driver on that port.
pub const USB_WINDOWS_LATER: &str = "On Windows, printing over USB with OpenDTF's driver needs \
     the USB driver switch, which comes in a later version. Print over Wi-Fi for now.";

/// The printers' states and the jobs.
#[derive(Default)]
pub struct EscpUi {
    pub add: Option<AddSheet>,
    pub status: HashMap<String, EscpStatus>,
    pub dialog: Option<EscpDialog>,
    /// Details… open on this printer.
    pub details: Option<String>,
    pub select: Option<&'static str>,
    /// Details… › General: the profile's details shown.
    pub profile_details: bool,
    pub sending: bool,
    /// Scenes and tests: what the network and USB "find".
    pub fake_found: Option<Vec<Found>>,
    pub fake_usb: Option<Vec<String>>,
    pub fake_status: Option<HashMap<String, EscpStatus>>,
    /// Tests: what the last dry-run send said.
    pub last_dry_run: Option<Result<String, String>>,
    /// The send under way.
    pub active: Option<EscpSending>,
    /// A queued job's page being made for this printer.
    queue_for: Option<String>,
    queue_plan: Latest<EscpPlanned>,
    /// Tests: sends wait here until [`State::escp_finish_held`].
    #[cfg(test)]
    pub hold_sends: bool,
    #[cfg(test)]
    held: Option<SendInput>,
    discover_job: Latest<Result<Vec<Found>, String>>,
    usb_job: Latest<Vec<String>>,
    check_job: Latest<Result<String, String>>,
    plan_job: Latest<EscpPlanned>,
    send_job: Latest<SendResult>,
    status_job: Latest<Vec<(String, EscpStatus)>>,
    status_asked: bool,
    /// The printers were on screen at the last poll (a new look reads
    /// their states at once).
    was_on_screen: bool,
    /// Tests: read states for real (a local stand-in printer).
    #[cfg(test)]
    pub live_status: bool,
    /// The sheet's media before it became this printer's paper (restored
    /// when the sheet goes back to another printer).
    prev_media: Option<crate::media::Media>,
}

impl EscpUi {
    /// A new or opened sheet: its media is its own.
    pub fn forget_paper_media(&mut self) {
        self.prev_media = None;
    }

    pub fn set_waker(&mut self, w: rune::Waker) {
        self.discover_job.set_waker(w.clone());
        self.usb_job.set_waker(w.clone());
        self.check_job.set_waker(w.clone());
        self.plan_job.set_waker(w.clone());
        self.send_job.set_waker(w.clone());
        self.queue_plan.set_waker(w.clone());
        self.status_job.set_waker(w);
    }
}

/// Work runs on this thread in tests and headless scenes.
fn sync() -> bool {
    cfg!(test) || crate::headless()
}

/// The profiles whose USB id is plugged in.
fn usb_profiles() -> Vec<String> {
    profiles()
        .into_iter()
        .filter(|p| opendtf_usb::escp::usb_present(p.usb.0, p.usb.1))
        .map(|p| p.id)
        .collect()
}

/// Read each printer's state (Wi-Fi: answers on its raw port; USB: plugged
/// in, and its status when it can be read).
/// IPP's port (tests: a local stand-in printer's).
fn ipp_port() -> u16 {
    #[cfg(test)]
    {
        let p = TEST_IPP_PORT.load(std::sync::atomic::Ordering::Relaxed);
        if p != 0 {
            return p;
        }
    }
    631
}

#[cfg(test)]
pub static TEST_IPP_PORT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);

fn read_states(list: Vec<(String, Option<SocketAddr>, bool, String)>) -> Vec<(String, EscpStatus)> {
    list.into_iter()
        .map(|(id, addr, usb, prof)| {
            let st = if usb {
                match profile(&prof) {
                    Some(p) if opendtf_usb::escp::usb_present(p.usb.0, p.usb.1) => {
                        match opendtf_usb::escp::usb_status(&p) {
                            Ok(Some(s)) => from_st2(&s),
                            _ => EscpStatus {
                                state: EscpState::Connected,
                                inks: Vec::new(),
                            },
                        }
                    }
                    _ => EscpStatus {
                        state: EscpState::NotFound,
                        inks: Vec::new(),
                    },
                }
            } else {
                // IPP first (state and ink); without it, does the raw port
                // answer? (No SNMP: IPP is what these printers answer.)
                match addr {
                    Some(a) => match ipp_status(
                        SocketAddr::from((a.ip(), ipp_port())),
                        Duration::from_millis(2500),
                    ) {
                        Ok(st) => from_ipp(&st),
                        Err(_) => EscpStatus {
                            state: if opendtf_usb::escp::online(a, Duration::from_millis(800)) {
                                EscpState::Online
                            } else {
                                EscpState::Offline
                            },
                            inks: Vec::new(),
                        },
                    },
                    None => EscpStatus {
                        state: EscpState::Offline,
                        inks: Vec::new(),
                    },
                }
            };
            (id, st)
        })
        .collect()
}

fn from_st2(s: &St2) -> EscpStatus {
    EscpStatus {
        state: if s.printing() {
            EscpState::Printing
        } else {
            EscpState::Ready
        },
        // ST2 ink entries: 1 black, 3 cyan, 4 magenta, 5 yellow.
        inks: cmyk_order(
            s.inks
                .iter()
                .filter_map(|&(id, pct)| {
                    Some(Ink {
                        color: match id {
                            1 => 'K',
                            3 => 'C',
                            4 => 'M',
                            5 => 'Y',
                            _ => return None,
                        },
                        pct: pct.min(100),
                        low: false,
                    })
                })
                .collect(),
        ),
    }
}

/// The paper of the sheet's printer on OpenDTF's driver, mm.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PaperArea {
    pub w: f32,
    pub h: f32,
    /// Left, top, right, bottom: no ink there.
    pub margins: [f32; 4],
}

impl State {
    /// A queued job for printer `id` on OpenDTF's driver: plan its page
    /// (off the UI thread), then send it.
    pub(crate) fn escp_queue_send(
        &mut self,
        id: &str,
        art: crate::export::SheetArtwork,
    ) -> Result<(), String> {
        let p = self
            .escp_printer(id)
            .cloned()
            .ok_or_else(|| "That printer isn't added any more.".to_string())?;
        let input = (format!("queue|{id}"), Some(art), p.profile(), p.mirror);
        self.escp.queue_for = Some(id.to_string());
        self.escp.sending = true;
        self.message = Some(format!("Making the queued page for {}…", p.name));
        if sync() {
            let planned = plan(input);
            self.escp_queue_planned(planned);
        } else {
            self.escp.queue_plan.request(input, plan);
        }
        Ok(())
    }

    fn escp_queue_planned(&mut self, planned: EscpPlanned) {
        self.escp.sending = false;
        let Some(id) = self.escp.queue_for.take() else {
            return;
        };
        let Some(p) = self.escp_printer(&id).cloned() else {
            self.queue_desktop_ended(Err("That printer isn't added any more.".into()));
            return;
        };
        match (planned.result, p.profile()) {
            (Ok(job), Some(prof)) => {
                self.escp_send_as(&p, prof, job.bytes, "the queued sheet", true)
            }
            (Err(e), _) => self.queue_desktop_ended(Err(e)),
            (_, None) => {
                self.queue_desktop_ended(Err("This printer's profile isn't available.".into()))
            }
        }
    }

    /// The sheet's paper when it prints on OpenDTF's driver.
    pub fn escp_paper(&self) -> Option<PaperArea> {
        let prof = self.sheet_escp_printer()?.profile()?;
        let [w, h] = opendtf_rip::escp::paper_in(&prof);
        Some(PaperArea {
            w: w * 25.4,
            h: h * 25.4,
            margins: opendtf_rip::escp::margins_in(&prof).map(|m| m * 25.4),
        })
    }

    /// The sheet's non-printing edges on a paper printer: an Epson's paper
    /// and margins, or a computer printer's margins around the sheet. None
    /// on the M1630 (its film guard is beside the sheet instead).
    pub fn sheet_margins(&self) -> Option<PaperArea> {
        if let Some(p) = self.escp_paper() {
            return Some(p);
        }
        let p = self.sheet_sys_printer()?;
        let m = p.margin_in * 25.4;
        Some(PaperArea {
            w: self.roll_mm,
            h: self.length_mm(),
            margins: [m; 4],
        })
    }

    /// Where designs go, mm (x0, y0, x1, y1): one printable rect for every
    /// printer. On a paper printer the sheet less its margins; on the M1630
    /// the printable width across (its film guard is outside it) and the
    /// sheet's length down. New art, align and nest use it.
    pub fn printable_area(&self) -> [f32; 4] {
        match self.sheet_margins() {
            Some(p) => [
                p.margins[0],
                p.margins[1],
                p.w - p.margins[2],
                p.h - p.margins[3],
            ],
            None => [0.0, 0.0, self.roll_mm, self.length_mm()],
        }
    }

    /// Designs (indices) that reach into the paper's margins or past its
    /// edges: that part doesn't print.
    pub fn escp_clipped(&self) -> Vec<usize> {
        if self.escp_paper().is_none() {
            return Vec::new();
        }
        let [x0, y0, x1, y1] = self.printable_area();
        let e = 0.05;
        (0..self.items.len())
            .filter(|&i| {
                let it = &self.items[i];
                it.x_mm < x0 - e
                    || it.y_mm < y0 - e
                    || it.x_mm + it.w_mm > x1 + e
                    || it.y_mm + it.h_mm() > y1 + e
            })
            .collect()
    }

    /// The sheet's media follows its printer: on OpenDTF's driver it's the
    /// printer's paper (portrait), the designs keep their places; back on
    /// another printer, the media it had before.
    pub fn sync_paper_media(&mut self) {
        use crate::media::{CUSTOM_SHEET, Media, MediaKind, SHEETS};
        match self.escp_paper() {
            Some(p) => {
                let preset = SHEETS
                    .iter()
                    .position(|s| (s.1 - p.w).abs() < 0.2 && (s.2 - p.h).abs() < 0.2)
                    .unwrap_or(CUSTOM_SHEET);
                let want = Media {
                    kind: MediaKind::Sheet,
                    sheet_preset: preset,
                    sheet_custom: [p.w, p.h],
                    landscape: false,
                    ..self.media
                };
                if self.media != want {
                    if self.escp.prev_media.is_none() {
                        self.escp.prev_media = Some(self.media);
                    }
                    self.media = want;
                    self.refresh_roll();
                    self.sync_media_fields();
                }
            }
            None => {
                if let Some(m) = self.escp.prev_media.take() {
                    self.media = m;
                    self.refresh_roll();
                    self.sync_media_fields();
                }
            }
        }
    }

    pub fn escp_printers(&self) -> &[EscpPrinter] {
        &self.prefs.prefs.escp_printers
    }

    pub fn escp_printer(&self, id: &str) -> Option<&EscpPrinter> {
        self.escp_printers().iter().find(|p| p.id == id)
    }

    /// The printer on OpenDTF's driver this sheet prints on, if any.
    pub fn sheet_escp_printer(&self) -> Option<&EscpPrinter> {
        let id = self.sheet_printer.as_deref()?.strip_prefix(SHEET_PREFIX)?;
        self.escp_printer(id)
    }

    pub fn escp_status(&self, id: &str) -> EscpStatus {
        if let Some(f) = &self.escp.fake_status {
            return f.get(id).cloned().unwrap_or_default();
        }
        self.escp.status.get(id).cloned().unwrap_or_default()
    }

    // ── Add a printer… ────────────────────────────────────────────────

    /// The Add a printer sheet: look on the network and on USB, and list
    /// the computer's printers.
    pub fn open_add_printer(&mut self) {
        self.escp.add = Some(AddSheet::default());
        self.escp.select = None;
        self.sys.add_open = true;
        self.refresh_sys_printers();
        self.escp_look();
    }

    pub fn close_add_printer(&mut self) {
        self.escp.add = None;
        self.escp.select = None;
        self.sys.add_open = false;
        self.escp.discover_job.cancel();
        self.escp.check_job.cancel();
    }

    /// Look for printers again (Bonjour and USB).
    pub fn escp_look(&mut self) {
        let fake = (self.escp.fake_found.clone(), self.escp.fake_usb.clone());
        let Some(a) = self.escp.add.as_mut() else {
            return;
        };
        a.found = None;
        a.usb = None;
        if sync() || fake.0.is_some() {
            a.found = Some(Ok(fake.0.unwrap_or_default()));
            a.usb = Some(fake.1.unwrap_or_default());
            return;
        }
        self.escp.discover_job.request((), |_| {
            opendtf_usb::escp::discover(DISCOVER_FOR).map_err(|e| e.to_string())
        });
        self.escp.usb_job.request((), |_| usb_profiles());
    }

    pub fn escp_pick(&mut self, p: Pick) {
        self.escp.select = None;
        if let Some(a) = self.escp.add.as_mut() {
            a.pick = Some(p);
        }
    }

    /// The typed address's model choice.
    pub fn escp_typed_model(&mut self, id: &str) {
        self.escp.select = None;
        if let Some(a) = self.escp.add.as_mut() {
            a.model = Some(id.to_string());
            a.check = None;
            a.pick = Some(Pick::Typed);
        }
    }

    /// Check: ask the typed address for its model (read-only).
    pub fn escp_check_typed(&mut self) {
        let Some(a) = self.escp.add.as_mut() else {
            return;
        };
        a.pick = Some(Pick::Typed);
        let ip = a.ip.text.trim().to_string();
        let Ok(addr) = ip.parse::<Ipv4Addr>() else {
            a.check = Some(Err(format!(
                "“{ip}” isn't an IP address like 192.168.1.72."
            )));
            return;
        };
        a.checking = true;
        a.check = None;
        if sync() || self.escp.fake_found.is_some() {
            // Tests and scenes: the fake network's model at that address.
            let m = self
                .escp
                .fake_found
                .iter()
                .flatten()
                .find(|f| f.addr == addr)
                .map(|f| f.model.clone())
                .ok_or_else(|| format!("The printer at {addr} didn't answer."));
            self.escp_checked(m);
            return;
        }
        self.escp.check_job.request(addr, |a| {
            ipp_status(SocketAddr::from((a, 631)), Duration::from_secs(3)).and_then(|st| {
                st.model
                    .ok_or_else(|| format!("The printer at {a} didn't say its model."))
            })
        });
    }

    fn escp_checked(&mut self, r: Result<String, String>) {
        if let Some(a) = self.escp.add.as_mut() {
            a.checking = false;
            a.check = Some(r);
        }
    }

    /// The typed address checked and matching the model picked.
    pub fn escp_typed_ok(&self) -> bool {
        let Some(a) = &self.escp.add else {
            return false;
        };
        match (&a.check, a.model.as_deref().and_then(profile)) {
            (Some(Ok(m)), Some(p)) => same_model(m, &p.network_name),
            _ => false,
        }
    }

    /// The picked entry's profile and connection, if OpenDTF can add it.
    pub fn escp_pick_target(&self) -> Option<(EscpProfile, Option<WifiConn>, bool)> {
        let a = self.escp.add.as_ref()?;
        match a.pick? {
            Pick::Found(i) => {
                let f = a.found.as_ref()?.as_ref().ok()?.get(i)?;
                let p = profile_for_model(&f.model)?;
                Some((
                    p,
                    Some(WifiConn {
                        ip: f.addr.to_string(),
                        found_as: f.name.clone(),
                        typed: false,
                    }),
                    false,
                ))
            }
            Pick::Usb(i) => {
                let id = a.usb.as_ref()?.get(i)?;
                Some((profile(id)?, None, true))
            }
            Pick::Typed => {
                if !self.escp_typed_ok() {
                    return None;
                }
                let p = a.model.as_deref().and_then(profile)?;
                Some((
                    p,
                    Some(WifiConn {
                        ip: a.ip.text.trim().to_string(),
                        found_as: String::new(),
                        typed: true,
                    }),
                    false,
                ))
            }
        }
    }

    /// The picked network printer is one OpenDTF can't drive yet.
    pub fn escp_pick_unsupported(&self) -> bool {
        let Some(a) = &self.escp.add else {
            return false;
        };
        match a.pick {
            Some(Pick::Found(i)) => a
                .found
                .as_ref()
                .and_then(|r| r.as_ref().ok())
                .and_then(|v| v.get(i))
                .is_some_and(|f| profile_for_model(&f.model).is_none()),
            _ => false,
        }
    }

    /// Add printer: the picked one; the same model already added gets the
    /// new connection instead (one printer, two connections).
    /// Add a printer on OpenDTF's driver, or give an added one of the same
    /// model this connection too (one printer, two connections).
    pub(crate) fn add_escp(&mut self, prof: EscpProfile, wifi: Option<WifiConn>, usb: bool) {
        let existing = self
            .escp_printers()
            .iter()
            .position(|p| p.profile == prof.id);
        let name = prof.name.clone();
        match existing {
            Some(i) => {
                self.set_prefs(|pr| {
                    let p = &mut pr.escp_printers[i];
                    if let Some(w) = wifi {
                        p.wifi = Some(w);
                        p.use_usb = false;
                    }
                    if usb {
                        p.usb = true;
                    }
                });
                self.message = Some(format!(
                    "{name} can now print over {} too. Pick the connection in Details….",
                    if usb { "USB" } else { "Wi-Fi" }
                ));
            }
            None => {
                if self.escp_printers().len() >= MAX_ESCP {
                    return;
                }
                let id = format!(
                    "{}-{}",
                    prof.id,
                    self.escp_printers().len()
                        + 1
                        + self
                            .escp_printers()
                            .iter()
                            .filter(|p| p.profile == prof.id)
                            .count()
                );
                let p = EscpPrinter {
                    id,
                    profile: prof.id.clone(),
                    name: name.clone(),
                    usb,
                    use_usb: usb,
                    wifi,
                    mirror: false,
                    paper: String::new(),
                    ink: String::new(),
                };
                self.set_prefs(|pr| pr.escp_printers.push(p));
                self.message = Some(format!(
                    "Added {name}. Check your first prints with Print a test page (Details…)."
                ));
            }
        }
    }

    pub fn add_escp_printer(&mut self) {
        let Some((prof, wifi, usb)) = self.escp_pick_target() else {
            return;
        };
        self.add_escp(prof, wifi, usb);
        self.close_add_printer();
        // Its state and ink right away (the picker and Settings show it).
        self.escp_refresh_status();
    }

    /// Add on this computer…: the system's printer settings.
    pub fn open_os_printer_settings(&mut self, tx: &mut rune::Tx) {
        let url = if cfg!(target_os = "macos") {
            "x-apple.systempreferences:com.apple.Print-Scanner-Settings.extension"
        } else if cfg!(windows) {
            "ms-settings:printers"
        } else {
            "http://localhost:631/admin"
        };
        if tx.open_url(url).is_err() {
            self.message = Some("Open the system's printer settings to add it there.".into());
        }
    }

    // ── Details… ──────────────────────────────────────────────────────

    pub fn open_escp_details(&mut self, id: &str) {
        self.escp.select = None;
        self.escp.details = Some(id.to_string());
        self.escp_refresh_status();
    }

    pub fn close_escp_details(&mut self) {
        self.escp.select = None;
        self.escp.details = None;
    }

    pub fn edit_escp_printer(&mut self, id: &str, f: impl FnOnce(&mut EscpPrinter)) {
        self.escp.select = None;
        let id = id.to_string();
        self.set_prefs(|pr| {
            if let Some(p) = pr.escp_printers.iter_mut().find(|p| p.id == id) {
                f(p);
            }
        });
    }

    /// Its paper (a profile paper id). The sheet, when it's on this
    /// printer, becomes that paper; designs stay where they are and
    /// Preflight names any that are off it.
    pub fn set_escp_paper(&mut self, id: &str, paper: &str) {
        self.edit_escp_printer(id, |q| q.paper = paper.to_string());
        if self.sheet_escp_printer().is_some_and(|p| p.id == id) {
            self.sync_paper_media();
        }
    }

    pub fn remove_escp_printer(&mut self, id: &str) {
        let id = id.to_string();
        self.set_prefs(|pr| pr.escp_printers.retain(|p| p.id != id));
        self.escp.status.remove(&id);
        if self.sheet_printer.as_deref() == Some(format!("{SHEET_PREFIX}{id}").as_str()) {
            self.sheet_printer = None;
            self.refresh_roll();
            self.sync_paper_media();
        }
        self.close_escp_details();
    }

    /// Print a test page on this printer (rulers, crosshairs, patches).
    pub fn escp_test_page(&mut self, id: &str) {
        if self.escp.sending {
            return;
        }
        let Some(p) = self.escp_printer(id).cloned() else {
            return;
        };
        let Some(prof) = p.profile() else {
            return;
        };
        match opendtf_rip::escp::test_page_job(&prof, &job_info()) {
            Ok(b) => self.escp_send(&p, prof, std::sync::Arc::new(b), "the test page"),
            Err(e) => self.escp_failed(e),
        }
    }

    // ── status ────────────────────────────────────────────────────────

    /// These printers are on screen (Settings › Printers, Details…, the
    /// print dialog).
    fn escp_on_screen(&self) -> bool {
        !self.escp_printers().is_empty()
            && (self.escp.dialog.is_some()
                || self.escp.details.is_some()
                // The toolbar's printer picker menu lists them too.
                || self.jog_open
                || (self.prefs.open && self.prefs.page == crate::prefs::Page::Printers))
    }

    /// Work that reads printer states really runs (not in tests and
    /// scenes, unless a test asks).
    fn status_reads(&self) -> bool {
        #[cfg(test)]
        if self.escp.live_status {
            return true;
        }
        !sync()
    }

    /// Read the states now (then every few seconds while on screen).
    pub fn escp_refresh_status(&mut self) {
        if !self.status_reads() || self.escp.fake_status.is_some() {
            return;
        }
        // While a job is being sent, a USB printer's interface is busy:
        // its state stays as last read (network printers answer anyway).
        let sending = self.escp.sending;
        let list: Vec<_> = self
            .escp_printers()
            .iter()
            .filter(|p| !(sending && p.via_usb()))
            .map(|p| (p.id.clone(), p.raw_addr(), p.via_usb(), p.profile.clone()))
            .collect();
        if list.is_empty() {
            return;
        }
        self.escp.status_asked = true;
        self.escp.status_job.request(list, read_states);
    }

    // ── print ─────────────────────────────────────────────────────────

    /// Print sheet with this sheet set to a printer on OpenDTF's driver.
    pub fn open_escp_print(&mut self) {
        let Some(p) = self.sheet_escp_printer().cloned() else {
            return;
        };
        // A one-off print here keeps the sheet's own media.
        if self.one_off_from.is_none() {
            self.sync_paper_media();
        }
        self.banner = None;
        self.escp.select = None;
        self.escp.dialog = Some(EscpDialog {
            id: p.id.clone(),
            asked: None,
            planned: None,
        });
        self.escp_refresh_status();
        self.refresh_escp_plan();
    }

    pub fn close_escp_print(&mut self) {
        self.escp.dialog = None;
        self.escp.select = None;
        self.escp.plan_job.cancel();
    }

    fn escp_plan_key(&self) -> Option<String> {
        let p = self.sheet_escp_printer()?;
        Some(format!(
            "{}|{}|{}|{:?}",
            p.id,
            p.profile,
            p.mirror,
            self.export_key()
        ))
    }

    pub fn refresh_escp_plan(&mut self) {
        let Some(key) = self.escp_plan_key() else {
            return;
        };
        let Some(d) = self.escp.dialog.as_ref() else {
            return;
        };
        if d.asked.as_deref() == Some(key.as_str()) {
            return;
        }
        let Some(p) = self.sheet_escp_printer().cloned() else {
            return;
        };
        let art = self.system_print_artwork();
        let input = (key.clone(), art, p.profile(), p.mirror);
        if let Some(d) = self.escp.dialog.as_mut() {
            d.asked = Some(key);
        }
        if sync() {
            let planned = plan(input);
            if let Some(d) = self.escp.dialog.as_mut() {
                d.planned = Some(planned);
            }
        } else {
            self.escp.plan_job.request(input, plan);
        }
    }

    pub fn escp_planned(&self) -> Option<&EscpPlanned> {
        let d = self.escp.dialog.as_ref()?;
        d.planned
            .as_ref()
            .filter(|p| d.asked.as_deref() == Some(p.key.as_str()))
    }

    /// The printer can't be reached: printing waits (Wi-Fi offline, USB
    /// not plugged in).
    pub fn escp_print_blocked(&self) -> Option<String> {
        let d = self.escp.dialog.as_ref()?;
        let p = self.escp_printer(&d.id)?;
        let st = self.escp_status(&d.id).state;
        st.unreachable().then(|| {
            if p.via_usb() {
                format!(
                    "{} isn't connected by USB. Connect it and turn it on.",
                    p.name
                )
            } else {
                format!(
                    "{} is offline: nothing answers at {}. Check it's on and on the same \
                     network.",
                    p.name,
                    p.wifi.as_ref().map_or("its address", |w| w.ip.as_str())
                )
            }
        })
    }

    /// A warning for the Print dialog (empty ink, no paper, …): it prints
    /// anyway.
    pub fn escp_print_warning(&self) -> Option<&'static str> {
        let d = self.escp.dialog.as_ref()?;
        self.escp_status(&d.id).state.warning()
    }

    /// Print: send the planned (checked) job.
    pub fn confirm_escp_print(&mut self) {
        if self.escp_print_blocked().is_some() {
            return;
        }
        let Some(Ok(job)) = self.escp_planned().map(|p| p.result.clone()) else {
            return;
        };
        let Some(p) = self.sheet_escp_printer().cloned() else {
            return;
        };
        let Some(prof) = p.profile() else {
            return;
        };
        self.close_escp_print();
        self.escp_send(&p, prof, job.bytes, "the sheet");
    }

    fn escp_send(
        &mut self,
        p: &EscpPrinter,
        prof: EscpProfile,
        bytes: std::sync::Arc<Vec<u8>>,
        what: &str,
    ) {
        self.escp_send_as(p, prof, bytes, what, false);
    }

    /// Send a checked job to `p` (from the queue when `queued`).
    pub(crate) fn escp_send_as(
        &mut self,
        p: &EscpPrinter,
        prof: EscpProfile,
        bytes: std::sync::Arc<Vec<u8>>,
        what: &str,
        queued: bool,
    ) {
        let to = match (p.via_usb(), p.raw_addr()) {
            (true, _) => Target::Usb,
            (false, Some(addr)) => Target::Wifi {
                addr,
                typed: p.wifi.as_ref().is_some_and(|w| w.typed),
            },
            (false, None) => {
                let e = format!("{} has no address to print to.", p.name);
                if queued {
                    self.queue_desktop_ended(Err(e));
                } else {
                    self.escp_failed(e);
                }
                return;
            }
        };
        let ctl = std::sync::Arc::new(opendtf_usb::escp::SendControl::default());
        self.escp.active = Some(EscpSending {
            id: p.id.clone(),
            ctl: ctl.clone(),
            total: bytes.len(),
            queued,
        });
        let input = SendInput {
            name: p.name.clone(),
            profile: prof,
            bytes,
            to,
            dry_run: sync(),
            ctl,
        };
        self.escp.sending = true;
        self.message = Some(format!("Sending {what} to {}…", p.name));
        #[cfg(test)]
        if self.escp.hold_sends {
            self.escp.held = Some(input);
            return;
        }
        if sync() {
            let r = input.run();
            self.escp.last_dry_run = Some(r.clone().map(|m| m.0));
            self.escp_sent(r);
        } else {
            self.escp.send_job.request(input, SendInput::run);
        }
    }

    /// Tests: let a held send run now.
    #[cfg(test)]
    pub fn escp_finish_held(&mut self) {
        if let Some(input) = self.escp.held.take() {
            let r = input.run();
            self.escp.last_dry_run = Some(r.clone().map(|m| m.0));
            self.escp_sent(r);
        }
    }

    /// The send under way: its printer and the share sent (0..=1).
    pub fn escp_progress(&self) -> Option<(&str, f32)> {
        let a = self.escp.active.as_ref()?;
        let sent = a.ctl.sent.load(std::sync::atomic::Ordering::Relaxed);
        Some((a.id.as_str(), sent as f32 / a.total.max(1) as f32))
    }

    /// Stop: the send ends the page at the next pass (the printer ejects
    /// the half-printed page). Epsons have no Pause.
    pub fn escp_stop(&mut self) {
        if let Some(a) = &self.escp.active {
            a.ctl.stop.store(true, std::sync::atomic::Ordering::SeqCst);
            self.message = Some("Stopping: the page ends at the next pass and ejects…".into());
        }
    }

    pub fn escp_stopping(&self) -> bool {
        self.escp
            .active
            .as_ref()
            .is_some_and(|a| a.ctl.stop.load(std::sync::atomic::Ordering::Relaxed))
    }

    fn escp_sent(&mut self, r: SendResult) {
        self.escp.sending = false;
        let queued = self.escp.active.take().is_some_and(|a| a.queued);
        if queued {
            self.queue_desktop_ended(r);
        } else {
            match r {
                Ok((m, _)) => self.message = Some(m),
                Err(e) => self.escp_failed(e),
            }
        }
        self.escp_refresh_status();
    }

    fn escp_failed(&mut self, e: String) {
        self.escp.sending = false;
        self.message = None;
        self.banner_title = "Printing didn't start".into();
        self.banner = Some(e);
    }

    /// Pick up finished looks, checks, plans, sends and states.
    pub fn poll_escp(&mut self) -> bool {
        let mut changed = false;
        if let Some(r) = self.escp.discover_job.take() {
            if let Some(a) = self.escp.add.as_mut() {
                a.found = Some(r);
            }
            changed = true;
        }
        if let Some(u) = self.escp.usb_job.take() {
            if let Some(a) = self.escp.add.as_mut() {
                a.usb = Some(u);
            }
            changed = true;
        }
        if let Some(r) = self.escp.check_job.take() {
            self.escp_checked(r);
            changed = true;
        }
        if let Some(p) = self.escp.plan_job.take()
            && let Some(d) = self.escp.dialog.as_mut()
        {
            d.planned = Some(p);
            changed = true;
        }
        if let Some(p) = self.escp.queue_plan.take() {
            self.escp_queue_planned(p);
            changed = true;
        }
        if let Some(r) = self.escp.send_job.take() {
            self.escp_sent(r);
            changed = true;
        }
        if let Some(list) = self.escp.status_job.take() {
            self.escp.status_asked = false;
            for (id, st) in list {
                self.escp.status.insert(id, st);
            }
            changed = true;
            // Again in a while, while on screen.
            if self.escp_on_screen() && self.status_reads() {
                let sending = self.escp.sending;
                let list: Vec<_> = self
                    .escp_printers()
                    .iter()
                    .filter(|p| !(sending && p.via_usb()))
                    .map(|p| (p.id.clone(), p.raw_addr(), p.via_usb(), p.profile.clone()))
                    .collect();
                self.escp.status_asked = true;
                self.escp.status_job.request(list, |l| {
                    std::thread::sleep(STATUS_EVERY);
                    read_states(l)
                });
            }
        } else if self.escp_on_screen() && !self.escp.status_asked {
            self.escp_refresh_status();
        }
        // Just put on screen (the picker menu opened, Settings › Printers):
        // read now, not after a waiting re-read.
        let on = self.escp_on_screen();
        if on && !self.escp.was_on_screen {
            self.escp_refresh_status();
        }
        self.escp.was_on_screen = on;
        if self.escp.dialog.is_some()
            && self.escp_plan_key() != self.escp.dialog.as_ref().and_then(|d| d.asked.clone())
        {
            self.refresh_escp_plan();
            changed = true;
        }
        changed
    }
}

/// The job's per-run values: the local time, and a job id.
fn job_info() -> JobInfo {
    use chrono::{Datelike, Timelike};
    let t = chrono::Local::now();
    let mut id = *b"OPENDTF000";
    let n = (t.timestamp() % 1000) as u32;
    id[7] = b'0' + (n / 100) as u8;
    id[8] = b'0' + (n / 10 % 10) as u8;
    id[9] = b'0' + (n % 10) as u8;
    JobInfo {
        time: (
            t.year() as u16,
            t.month() as u8,
            t.day() as u8,
            t.hour() as u8,
            t.minute() as u8,
            t.second() as u8,
        ),
        id,
    }
}

/// Plan (off the UI thread): the sheet on one page, the whole job checked,
/// and a page preview.
fn plan(
    (key, art, prof, mirror): (
        String,
        Option<crate::export::SheetArtwork>,
        Option<EscpProfile>,
        bool,
    ),
) -> EscpPlanned {
    let result = (|| -> Result<PlannedJob, String> {
        let prof = prof.ok_or_else(|| "This printer's profile isn't available.".to_string())?;
        // The sheet is the paper: the designs where they sit.
        let [w_in, h_in] = opendtf_rip::escp::paper_in(&prof);
        let art = art
            .and_then(|a| a.finish_on_page(w_in * 25.4, h_in * 25.4))
            .ok_or_else(|| "The sheet is empty.".to_string())?;
        let canvas = art.canvas(360.0);
        let (bytes, summary) = opendtf_rip::escp::page_job(&canvas, &prof, mirror, &job_info())?;
        // The preview: the page as it prints (mirrored when it is).
        let lo = art.canvas(18.0);
        let mut img = lo.render();
        if mirror {
            image::imageops::flip_horizontal_in_place(&mut img);
        }
        let paper = image::RgbaImage::from_fn(img.width(), img.height(), |x, y| {
            let q = img.get_pixel(x, y).0;
            if q[3] == 0 {
                image::Rgba([255, 255, 255, 255])
            } else {
                image::Rgba([q[0], q[1], q[2], 255])
            }
        });
        let thumb = Some(Pixels::from_rgba(
            paper.width(),
            paper.height(),
            paper.into_raw(),
        ));
        Ok(PlannedJob {
            bytes: std::sync::Arc::new(bytes),
            summary,
            thumb,
        })
    })();
    EscpPlanned { key, result }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    fn found(name: &str, ip: [u8; 4]) -> Found {
        Found {
            name: name.into(),
            model: name.into(),
            addr: Ipv4Addr::from(ip),
            services: vec!["_pdl-datastream._tcp".into()],
            raw_port: Some(9100),
        }
    }

    /// A state with a made-up network (an ET-2803 and an HP) and an Epson
    /// on USB.
    fn net() -> State {
        let mut s = State::default();
        s.sys.fake = Some(crate::sysprint::fake_printers());
        s.escp.fake_found = Some(vec![
            found("EPSON ET-2800 Series", [192, 168, 1, 72]),
            found("HP OfficeJet Pro 9015e", [192, 168, 1, 41]),
        ]);
        s.escp.fake_usb = Some(vec!["epson-et2800".into()]);
        s
    }

    fn block(w_mm: f32, h_mm: f32) -> crate::Item {
        let px = |mm: f32| (mm / 25.4 * 100.0).round() as u32;
        crate::Item::new(
            "a",
            RgbaImage::from_pixel(px(w_mm), px(h_mm), Rgba([30, 120, 220, 255])),
            w_mm,
        )
    }

    /// Found on the network: supported or not; Add printer adds it on
    /// Wi-Fi; the same Epson by USB becomes its second connection, not a
    /// second printer.
    #[test]
    fn a_found_epson_is_added_and_usb_joins_it() {
        let mut s = net();
        s.open_add_printer();
        assert!(s.escp.add.as_ref().unwrap().found.as_ref().unwrap().is_ok());
        s.escp_pick(Pick::Found(1));
        assert!(s.escp_pick_unsupported(), "the HP isn't supported yet");
        assert!(s.escp_pick_target().is_none());
        s.escp_pick(Pick::Found(0));
        assert!(!s.escp_pick_unsupported());
        s.add_escp_printer();
        assert!(s.escp.add.is_none());
        let p = &s.escp_printers()[0];
        assert_eq!(p.profile, "epson-et2800");
        assert_eq!(p.wifi.as_ref().unwrap().ip, "192.168.1.72");
        assert!(!p.via_usb());
        assert_eq!(p.summary(), "Wi-Fi · 192.168.1.72 · Letter · 360 dpi");
        s.open_add_printer();
        s.escp_pick(Pick::Usb(0));
        s.add_escp_printer();
        assert_eq!(s.escp_printers().len(), 1, "one printer, two connections");
        let p = s.escp_printers()[0].clone();
        assert!(
            p.usb && p.wifi.is_some() && !p.via_usb(),
            "Wi-Fi stays picked"
        );
        s.edit_escp_printer(&p.id, |q| q.use_usb = true);
        assert_eq!(s.escp_printers()[0].connection_label(), "USB");
    }

    /// A typed IP address: the model is picked and checked over the
    /// network first; a different model is refused.
    #[test]
    fn a_typed_address_is_checked_before_it_is_added() {
        let mut s = net();
        s.open_add_printer();
        s.escp.add.as_mut().unwrap().ip = rune::TextEdit::new("192.168.1.41");
        s.escp_typed_model("epson-et2800");
        s.escp_check_typed();
        assert!(!s.escp_typed_ok(), "an HP answers there");
        assert!(s.escp_pick_target().is_none());
        s.escp.add.as_mut().unwrap().ip = rune::TextEdit::new("192.168.1.72");
        s.escp_check_typed();
        assert!(s.escp_typed_ok());
        s.add_escp_printer();
        assert!(s.escp_printers()[0].wifi.as_ref().unwrap().typed);
        // Not an address, or nobody there.
        s.open_add_printer();
        s.escp.add.as_mut().unwrap().ip = rune::TextEdit::new("printer");
        s.escp_typed_model("epson-et2800");
        s.escp_check_typed();
        assert!(matches!(s.escp.add.as_ref().unwrap().check, Some(Err(_))));
    }

    /// Print sheet on the Epson: OpenDTF's own job, checked, sent to its
    /// raw port (tests only say what they would send); a design past the
    /// paper still prints (clipped) and Preflight names it; the test page
    /// goes the same way.
    #[test]
    fn a_sheet_prints_through_opendtfs_driver() {
        let mut s = net();
        s.open_add_printer();
        s.escp_pick(Pick::Found(0));
        s.add_escp_printer();
        let id = s.escp_printers()[0].id.clone();
        s.items.push(block(50.0, 30.0));
        crate::scenes::render_all_now(&mut s);
        s.sheet_printer = Some(format!("{SHEET_PREFIX}{id}"));
        s.request_print();
        assert!(s.escp.dialog.is_some() && s.sys.dialog.is_none());
        assert!(!s.print_flow.dialog_open(), "not the M1630's dialog");
        let job = s.escp_planned().unwrap().result.clone().unwrap();
        assert_eq!(job.summary.pages, 1);
        assert!(job.summary.ink[3].is_some(), "the blue design has ink");
        s.confirm_escp_print();
        let sent = s.escp.last_dry_run.clone().unwrap().unwrap();
        assert!(sent.contains("192.168.1.72:9100"), "{sent}");
        // Past the paper: printed clipped, named by Preflight.
        s.items[0].x_mm = 30.0;
        s.items[0].w_mm = 400.0;
        s.request_print();
        assert!(s.escp_planned().unwrap().result.is_ok());
        assert_eq!(s.escp_clipped(), vec![0]);
        assert!(
            s.preflight()
                .iter()
                .any(|(ok, t)| !ok && t.contains("into the paper's margins")),
            "{:?}",
            s.preflight()
        );
        s.close_escp_print();
        // The test page.
        s.escp.last_dry_run = None;
        s.escp_test_page(&id);
        assert!(
            s.escp
                .last_dry_run
                .clone()
                .unwrap()
                .unwrap()
                .contains("Would send")
        );
        // Over USB.
        s.edit_escp_printer(&id, |q| {
            q.usb = true;
            q.use_usb = true;
        });
        s.escp_test_page(&id);
        assert!(
            s.escp
                .last_dry_run
                .clone()
                .unwrap()
                .unwrap()
                .contains("over USB")
        );
        // Back to the M1630.
        s.items[0].w_mm = 50.0;
        s.request_print();
        s.choose_sheet_printer(0);
        assert!(s.escp.dialog.is_none());
        assert_eq!(s.sheet_printer, None);
    }

    /// IPP status to the words people see: paper, ink, jams, printing.
    #[test]
    fn ipp_states_become_status_words_and_ink_bars() {
        use opendtf_protocol::netfind::ipp_status;
        use opendtf_protocol::netfind::tests_support::{et2800_inks, ipp_status_response};
        let st = |state: i32, reasons: &[&str]| {
            from_ipp(
                &ipp_status(&ipp_status_response(
                    "EPSON ET-2800 Series",
                    state,
                    reasons,
                    &et2800_inks(40, 10, 75, 90),
                ))
                .unwrap(),
            )
        };
        let idle = st(3, &[]);
        assert_eq!(idle.state, EscpState::Ready);
        let order: Vec<(char, u8)> = idle.inks.iter().map(|i| (i.color, i.pct)).collect();
        assert_eq!(order, vec![('C', 40), ('M', 10), ('Y', 75), ('K', 90)]);
        assert_eq!(st(4, &[]).state, EscpState::Printing);
        assert_eq!(
            st(3, &["marker-supply-low-warning"]).state,
            EscpState::InkLow
        );
        assert_eq!(
            st(5, &["marker-supply-empty-error"]).state,
            EscpState::InkEmpty
        );
        assert_eq!(st(5, &["media-empty-error"]).state, EscpState::OutOfPaper);
        assert_eq!(st(5, &["media-needed"]).state, EscpState::OutOfPaper);
        assert_eq!(st(5, &["media-jam-error"]).state, EscpState::Jammed);
        assert_eq!(st(5, &["cover-open"]).state, EscpState::CoverOpen);
        assert_eq!(st(5, &["other-error"]).state, EscpState::Stopped);
        // Printing with a low ink: Printing (the low ink shows on its bar).
        assert_eq!(
            st(4, &["marker-supply-low-warning"]).state,
            EscpState::Printing
        );
    }

    /// The Print dialog warns about no paper or an empty ink but prints;
    /// an offline printer can't be printed to.
    #[test]
    fn the_print_dialog_warns_and_blocks_only_offline() {
        let mut s = net();
        s.open_add_printer();
        s.escp_pick(Pick::Found(0));
        s.add_escp_printer();
        let id = s.escp_printers()[0].id.clone();
        s.items.push(block(50.0, 30.0));
        crate::scenes::render_all_now(&mut s);
        s.sheet_printer = Some(format!("{SHEET_PREFIX}{id}"));
        let set = |s: &mut State, st: EscpState| {
            s.escp.fake_status = Some(HashMap::from([(
                id.clone(),
                EscpStatus {
                    state: st,
                    inks: Vec::new(),
                },
            )]));
        };
        set(&mut s, EscpState::OutOfPaper);
        s.request_print();
        assert!(s.escp_print_warning().unwrap().contains("out of paper"));
        assert!(s.escp_print_blocked().is_none());
        s.confirm_escp_print();
        assert!(
            s.escp.last_dry_run.take().unwrap().is_ok(),
            "printed anyway"
        );
        set(&mut s, EscpState::InkEmpty);
        s.request_print();
        assert!(s.escp_print_warning().unwrap().contains("ink is empty"));
        s.close_escp_print();
        set(&mut s, EscpState::Offline);
        s.request_print();
        assert!(s.escp_print_blocked().unwrap().contains("offline"));
        s.confirm_escp_print();
        assert!(s.escp.last_dry_run.is_none(), "nothing sent");
        assert!(s.escp.dialog.is_some(), "the dialog stays open");
    }

    /// On an Epson the sheet is its paper (Letter): designs keep their
    /// places, the margins are its printable area for align and nest, and
    /// back on the M1630 the sheet's media comes back.
    #[test]
    fn the_sheet_is_the_paper_on_an_epson() {
        use crate::media::MediaKind;
        let mut s = net();
        s.open_add_printer();
        s.escp_pick(Pick::Found(0));
        s.add_escp_printer();
        let id = s.escp_printers()[0].id.clone();
        let before = s.media;
        s.items.push(block(50.0, 30.0));
        s.items[0].x_mm = 25.4;
        s.items[0].y_mm = 25.4;
        crate::scenes::render_all_now(&mut s);
        s.choose_sheet_printer(1);
        assert_eq!(s.sheet_escp_printer().unwrap().id, id);
        assert_eq!(s.media.kind, MediaKind::Sheet);
        assert_eq!(s.media.sheet_size(), [215.9, 279.4]);
        assert!((s.roll_mm - 215.9).abs() < 1e-3, "the canvas is the paper");
        assert_eq!(
            (s.items[0].x_mm, s.items[0].y_mm),
            (25.4, 25.4),
            "not moved"
        );
        let m = 65.0 / 360.0 * 25.4;
        let a = s.printable_area();
        assert!((a[0] - m).abs() < 1e-4 && (a[1] - m).abs() < 1e-4);
        assert!((a[2] - (215.9 - m)).abs() < 1e-3 && (a[3] - (279.4 - m)).abs() < 1e-3);
        assert!(s.escp_clipped().is_empty());
        // Align left and top: to the margins, not the paper's edge.
        s.select_all();
        s.align(crate::Align::Left);
        s.align(crate::Align::Top);
        assert!((s.items[0].x_mm - m).abs() < 1e-3, "{}", s.items[0].x_mm);
        assert!((s.items[0].y_mm - m).abs() < 1e-3, "{}", s.items[0].y_mm);
        s.align(crate::Align::Right);
        assert!((s.items[0].x_mm + 50.0 - (215.9 - m)).abs() < 1e-3);
        // Nesting stays between the margins.
        s.items.push(block(80.0, 40.0));
        s.items.push(block(80.0, 40.0));
        s.auto_nest();
        for it in &s.items {
            assert!(
                it.x_mm >= m - 1e-3 && it.y_mm >= m - 1e-3,
                "{} {}",
                it.x_mm,
                it.y_mm
            );
            assert!(it.x_mm + it.w_mm <= 215.9 - m + 1e-3);
        }
        // A design half off the left edge: named, still where it is.
        s.items[0].x_mm = -10.0;
        assert_eq!(s.escp_clipped(), vec![0]);
        // Back on the M1630: the roll it had.
        s.choose_sheet_printer(0);
        assert_eq!(s.media, before);
        assert_eq!(s.items[0].x_mm, -10.0);
    }

    /// A4 on the Epson: the sheet becomes A4, designs keep their places,
    /// Preflight names one that's now off the page, and the job is an A4
    /// page.
    #[test]
    fn switching_the_epson_to_a4_keeps_designs_and_warns() {
        let mut s = net();
        s.open_add_printer();
        s.escp_pick(Pick::Found(0));
        s.add_escp_printer();
        let id = s.escp_printers()[0].id.clone();
        s.items.push(block(30.0, 30.0));
        s.items[0].x_mm = 178.0;
        s.items[0].y_mm = 20.0;
        crate::scenes::render_all_now(&mut s);
        s.choose_sheet_printer(1);
        assert!(s.escp_clipped().is_empty(), "inside Letter's margins");
        s.close_escp_print();
        s.set_escp_paper(&id, "a4");
        assert_eq!(s.escp_printers()[0].paper_short(), "A4");
        assert_eq!(s.media.sheet_size(), [210.0, 297.0]);
        assert_eq!(
            (s.items[0].x_mm, s.items[0].y_mm),
            (178.0, 20.0),
            "not moved"
        );
        assert_eq!(s.escp_clipped(), vec![0], "past A4's right margin");
        assert!(
            s.preflight()
                .iter()
                .any(|(ok, t)| !ok && t.contains("margins"))
        );
        s.items[0].x_mm = 150.0;
        s.request_print();
        let job = s.escp_planned().unwrap().result.clone().unwrap();
        let a4 = s.escp_printers()[0].profile().unwrap();
        assert_eq!(a4.page().length, 4209);
        let (sum, _) = opendtf_protocol::escp::check(&job.bytes, &a4).unwrap();
        assert_eq!(sum.pages, 1);
        // Back to Letter: Letter again, still not moved.
        s.close_escp_print();
        s.set_escp_paper(&id, "letter");
        assert_eq!(s.media.sheet_size(), [215.9, 279.4]);
        assert_eq!(s.items[0].x_mm, 150.0);
    }

    /// A real printer's status (read-only Get-Printer-Attributes only):
    /// `OPENDTF_IPP_PRINTER=192.168.1.72 cargo test -- --ignored real_ipp`.
    #[test]
    #[ignore]
    fn real_ipp_status() {
        let Ok(ip) = std::env::var("OPENDTF_IPP_PRINTER") else {
            return;
        };
        let addr: SocketAddr = format!("{ip}:631").parse().unwrap();
        let st = ipp_status(addr, Duration::from_secs(4)).unwrap();
        eprintln!("{st:?}");
        let e = from_ipp(&st);
        eprintln!("{e:?}");
        assert!(st.model.is_some() && !e.inks.is_empty());
    }

    /// Board 43: one sheet shape. The Epson opens on Page & color, the
    /// header carries the state once, ink and connection on one line; the
    /// tab is remembered per printer kind; the height doesn't change with
    /// the tab; the M1630's Details… is the same sheet (no Remove printer);
    /// a computer printer has Page & color and Printer driver.
    #[test]
    fn details_is_one_sheet_with_tabs_per_kind() {
        // Several whole-app runs: a big stack for the debug build.
        std::thread::Builder::new()
            .stack_size(64 << 20)
            .spawn(details_sheet_checks)
            .unwrap()
            .join()
            .unwrap();
    }

    fn details_sheet_checks() {
        use crate::view_details::Kind;
        let mut s = net();
        s.open_add_printer();
        s.escp_pick(Pick::Found(0));
        s.add_escp_printer();
        let id = s.escp_printers()[0].id.clone();
        s.escp.fake_status = Some(HashMap::from([(
            id.clone(),
            EscpStatus {
                state: EscpState::OutOfPaper,
                inks: ['C', 'M', 'Y', 'K']
                    .into_iter()
                    .zip([86, 86, 86, 72])
                    .map(|(color, pct)| Ink {
                        color,
                        pct,
                        low: false,
                    })
                    .collect(),
            },
        )]));
        s.open_prefs();
        s.prefs.page = crate::prefs::Page::Printers;
        s.open_escp_details(&id);
        let rt = app(s);
        let t = texts(&rt);
        assert!(
            t.contains("C 86 % · M 86 % · Y 86 % · K 72 % · Wi-Fi · 192.168.1.72"),
            "{t}"
        );
        assert!(t.contains("Alpha: check the first prints with Print a test page."));
        assert!(t.contains("out of paper"), "the warning line");
        // Once in the sheet's header (and once on the Settings row behind it).
        assert_eq!(t.matches("Out of paper").count(), 2, "the state once");
        let rect = |rt: &rune::Runtime<State>, k: &str| {
            rt.elements()
                .into_iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(k))
                .map(|e| e.rect)
                .unwrap_or_else(|| panic!("no {k}"))
        };
        let h_page = rect(&rt, "details-body")[3];
        let mut s = rt.state;
        s.set_details_tab(Kind::Epson, 0);
        let rt = app(s);
        assert!(has(&rt, "details-general") && has(&rt, "escp-profile-details"));
        assert!(
            !texts(&rt).contains("Ink levels"),
            "ink is in the header only"
        );
        assert_eq!(
            rect(&rt, "details-body")[3],
            h_page,
            "same height on every tab"
        );
        let mut s = rt.state;
        s.set_details_tab(Kind::Epson, 2);
        let rt = app(s);
        assert!(has(&rt, "escp-test-page"));
        assert!(texts(&rt).contains("Nozzle check and head cleaning: later."));
        assert_eq!(rect(&rt, "details-body")[3], h_page);
        let mut s = rt.state;
        s.set_details_tab(Kind::Epson, 0);
        let rt = app(s);
        // Closed and opened again: the last tab, for this kind only.
        let mut s = rt.state;
        s.close_escp_details();
        s.open_escp_details(&id);
        assert_eq!(s.details_tab(Kind::Epson, 3), 0);
        assert_eq!(s.details_tab(Kind::Computer, 2), 0, "Page & color");
        assert_eq!(s.details_tab(Kind::M1630, 2), 0, "General");
        s.close_escp_details();
        // The M1630: the same sheet from Settings › Printers.
        let mut rt = app(s);
        let r = rect(&rt, "prefs-dtf-details");
        let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        for _ in 0..20 {
            rt.frame(1.0 / 60.0);
        }
        assert!(rt.state.m1630_details);
        assert!(has(&rt, "m1630-details") || has(&rt, "details-header"));
        assert!(has(&rt, "prefs-fast-startup") && has(&rt, "m1630-done"));
        assert!(
            !has(&rt, "escp-remove") && !has(&rt, "sys-edit-remove"),
            "no Remove printer"
        );
        assert_eq!(
            rt.state.prefs.page,
            crate::prefs::Page::Printers,
            "Settings stays put"
        );
        // A computer printer: Page & color, then Printer driver.
        let mut s = rt.state;
        s.m1630_details = false;
        s.prefs.prefs.sys_printers = vec![crate::sysprint::SysPrinter::new("Canon_G3070_series")];
        s.install_sys_listed(Ok(crate::sysprint::fake_printers()));
        s.prefs.sys_edit = Some(0);
        let rt = app(s);
        assert!(
            has(&rt, "details-page")
                && has(&rt, "sys-edit-size-test")
                && has(&rt, "sys-edit-remove")
        );
        assert!(texts(&rt).contains("On this computer"));
    }

    /// The picker menu shows every Epson's state, not only the chosen
    /// printer's: opening it reads them all (in the background), and
    /// "Looking…" ends within the timeout, Ready from a printer that
    /// answers, Offline from one that doesn't.
    #[test]
    fn opening_the_picker_reads_every_epson_and_looking_ends() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::atomic::Ordering;
        use std::time::{Duration, Instant};
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for c in l.incoming() {
                let Ok(mut c) = c else { break };
                let mut b = [0u8; 4096];
                let _ = c.read(&mut b);
                let r = opendtf_protocol::netfind::tests_support::ipp_status_response(
                    "EPSON ET-2800 Series",
                    3,
                    &[],
                    &opendtf_protocol::netfind::tests_support::et2800_inks(86, 86, 86, 72),
                );
                let _ = c.write_all(&r);
            }
        });
        TEST_IPP_PORT.store(port, Ordering::Relaxed);
        let mut s = State::default();
        s.prefs.prefs.escp_printers = vec![EscpPrinter {
            id: "e1".into(),
            profile: "epson-et2800".into(),
            name: "EPSON ET-2800 Series".into(),
            wifi: Some(WifiConn {
                ip: "127.0.0.1".into(),
                found_as: "EPSON ET-2800 Series".into(),
                typed: false,
            }),
            ..Default::default()
        }];
        s.escp.live_status = true;
        assert_eq!(s.escp_status("e1").state, EscpState::Unknown);
        // The M1630 stays chosen; the menu opens.
        s.jog_open = true;
        let wait = |s: &mut State| {
            let t = Instant::now();
            while s.escp_status("e1").state == EscpState::Unknown
                || s.escp.status_asked && t.elapsed() < Duration::from_millis(300)
            {
                s.poll_escp();
                assert!(t.elapsed() < Duration::from_secs(12), "still Looking…");
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        s.poll_escp();
        wait(&mut s);
        let st = s.escp_status("e1");
        assert_eq!(st.state, EscpState::Ready);
        assert_eq!(st.inks.len(), 4);
        // Nobody there: Offline within the timeout, never stuck.
        let dead = TcpListener::bind("127.0.0.1:0").unwrap();
        let dead_port = dead.local_addr().unwrap().port();
        drop(dead);
        TEST_IPP_PORT.store(dead_port, Ordering::Relaxed);
        s.escp.status.clear();
        s.jog_open = false;
        s.poll_escp();
        s.escp.status_asked = false;
        s.jog_open = true;
        s.poll_escp();
        wait(&mut s);
        assert_eq!(s.escp_status("e1").state, EscpState::Offline);
        TEST_IPP_PORT.store(0, Ordering::Relaxed);
    }

    /// New art goes to the printable area's corner on every printer: an
    /// Epson's paper margins, a computer printer's margins, and the M1630's
    /// 0, 0 (beside its film guard) as before; a batch and its nest stay
    /// inside; designs already there never move.
    #[test]
    fn new_art_lands_inside_the_printable_area() {
        let art = || {
            crate::Item::new(
                "a",
                RgbaImage::from_pixel(200, 100, Rgba([10, 20, 30, 255])),
                40.0,
            )
        };
        // The M1630: as before.
        let mut s = State::default();
        s.push_item(art());
        assert_eq!((s.items[0].x_mm, s.items[0].y_mm), (0.0, 0.0));
        // The Epson on Letter.
        let mut s = net();
        s.open_add_printer();
        s.escp_pick(Pick::Found(0));
        s.add_escp_printer();
        let mut old = art();
        old.x_mm = 0.0;
        old.y_mm = 0.0;
        s.items.push(old);
        s.choose_printer(Some(format!("{SHEET_PREFIX}{}", s.escp_printers()[0].id)));
        s.items.clear();
        let m = 65.0 / 360.0 * 25.4;
        s.push_item(art());
        assert!((s.items[0].x_mm - m).abs() < 1e-4 && (s.items[0].y_mm - m).abs() < 1e-4);
        s.push_item(art());
        assert!((s.items[1].x_mm - m).abs() < 1e-4 && s.items[1].y_mm > s.items[0].y_mm);
        // A batch, laid out as an import does: inside the margins.
        for _ in 0..6 {
            s.items.push(art());
        }
        s.lay_out_new(2);
        let a = s.printable_area();
        for it in &s.items {
            assert!(
                it.x_mm >= a[0] - 1e-3 && it.y_mm >= a[1] - 1e-3,
                "{} {}",
                it.x_mm,
                it.y_mm
            );
            assert!(it.x_mm + it.w_mm <= a[2] + 1e-3);
        }
        assert!(s.escp_clipped().is_empty());
        // A design already in the margin isn't moved by adding more.
        s.items[0].x_mm = 0.0;
        s.push_item(art());
        assert_eq!(s.items[0].x_mm, 0.0);
        // A computer printer with 0.12 in margins.
        let mut s = State::default();
        s.sys.fake = Some(crate::sysprint::fake_printers());
        s.prefs.prefs.sys_printers = vec![crate::sysprint::SysPrinter {
            margin_in: 0.12,
            ..crate::sysprint::SysPrinter::new("Canon_G3070_series")
        }];
        s.choose_printer(Some("Canon_G3070_series".into()));
        s.push_item(art());
        let mm = 0.12 * 25.4;
        assert!((s.items[0].x_mm - mm).abs() < 1e-4 && (s.items[0].y_mm - mm).abs() < 1e-4);
    }

    /// Removing the printer the sheet was set to leaves it on the M1630.
    #[test]
    fn removing_the_sheets_printer_goes_back_to_the_m1630() {
        let mut s = net();
        s.open_add_printer();
        s.escp_pick(Pick::Found(0));
        s.add_escp_printer();
        let id = s.escp_printers()[0].id.clone();
        s.sheet_printer = Some(format!("{SHEET_PREFIX}{id}"));
        assert!(s.sheet_escp_printer().is_some());
        s.remove_escp_printer(&id);
        assert!(s.escp_printers().is_empty());
        assert_eq!(s.sheet_printer, None);
    }

    fn app(s: State) -> rune::Runtime<State> {
        let mut rt = rune::Runtime::new(
            s,
            crate::view::view,
            (1440.0, 900.0),
            rune::Env::new(true, 1.0),
        );
        rt.invalidate();
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        rt
    }

    fn has(rt: &rune::Runtime<State>, key: &str) -> bool {
        rt.elements()
            .into_iter()
            .any(|e| !e.exiting && e.key.as_deref() == Some(key))
    }

    fn texts(rt: &rune::Runtime<State>) -> String {
        rt.elements()
            .into_iter()
            .filter_map(|e| e.text.clone())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The views: the OpenDTF driver group, the Add sheet's four sections,
    /// Details… with Later rows, and the Print dialog with "≈" estimates.
    #[test]
    fn the_views_show_board_41() {
        let mut s = net();
        s.open_prefs();
        s.prefs.page = crate::prefs::Page::Printers;
        s.open_add_printer();
        s.escp_pick(Pick::Found(0));
        let rt = app(s);
        for k in [
            "escp-add-net",
            "escp-add-usbs",
            "escp-add-typed",
            "escp-add-computer",
            "escp-add-picked",
            "escp-add-go",
        ] {
            assert!(has(&rt, k), "{k}");
        }
        let t = texts(&rt);
        assert!(t.contains("Supported by OpenDTF"), "{t}");
        assert!(t.contains("Not supported yet. Use it as a printer on this computer."));
        let mut s = rt.state;
        s.add_escp_printer();
        s.escp.fake_status = Some(HashMap::from([(
            s.escp_printers()[0].id.clone(),
            EscpStatus {
                state: EscpState::Online,
                inks: Vec::new(),
            },
        )]));
        let id = s.escp_printers()[0].id.clone();
        let rt = app(s);
        assert!(has(&rt, "prefs-escp-card") && has(&rt, "prefs-escp-row-0"));
        let t = texts(&rt);
        assert!(t.contains("Printed by OpenDTF directly. No other software needed."));
        assert!(t.contains("Online"), "Wi-Fi says Online, not Ready");
        let mut s = rt.state;
        s.open_escp_details(&id);
        let rt = app(s);
        // Opens on Page & color.
        assert!(has(&rt, "escp-mirror") && has(&rt, "details-page"));
        let t = texts(&rt);
        assert!(t.contains("on every side, set by the printer."), "{t}");
        assert!(t.contains("Sublimation ink (Hiipoo)"), "{t}");
        let mut s = rt.state;
        s.close_escp_details();
        s.prefs.open = false;
        s.items.push(block(50.0, 30.0));
        crate::scenes::render_all_now(&mut s);
        s.sheet_printer = Some(format!("{SHEET_PREFIX}{id}"));
        s.request_print();
        let rt = app(s);
        assert!(has(&rt, "print-escp-summary") && has(&rt, "print-go"));
        let t = texts(&rt);
        assert!(t.contains("Prints with OpenDTF's own driver for this printer."));
        assert!(t.contains("≈ ") && t.contains("360 × 360 dpi · 3 drops"));
        assert!(t.contains("Paper loaded in the printer?"));
        assert!(t.contains("Sublimation ink (Hiipoo)"));
        // The paper's margins are drawn on the sheet.
        assert!(has(&rt, "paper-margin-left") && has(&rt, "paper-edge-top"));
    }
}
