//! Printers on this computer, through its own driver (system printers: for
//! proofs, color prints, sublimation or other transfer paper): the ones
//! added in Settings › Printer › Printers,
//! the Printer row of the print dialog, and printing a sheet on one.
//!
//! The pages come from the RIP's engine ([`opendtf_rip::sysprint`]): the
//! sheet's artwork as File › Export makes it, at 100%, mirrored, no white.
//! Planning (with the page previews) and printing run off the UI thread.
//! The M1630's print flow is untouched: a sheet set to the M1630 prints
//! exactly as before.

use std::path::PathBuf;
use std::sync::Arc;

use opendtf_protocol::paper::Paper;
use opendtf_protocol::printers;
use opendtf_rip::color::{IccProfile, Intent};
use opendtf_rip::sysprint::os::{self, PrinterState, SystemPrinter};
use opendtf_rip::sysprint::{self as engine, LayoutError, PageSetup};
use rune::{Latest, Pixels};
use serde::{Deserialize, Serialize};

use crate::State;
use crate::export::SheetArtwork;

/// The most printers a user can add (each card's controls need keys).
pub const MAX_PRINTERS: usize = 6;

/// The built-in profile an added printer starts from.
pub const DEFAULT_PROFILE: &str = "system-printer";

/// Margin choices, inches.
pub const MARGINS_IN: [f32; 4] = [0.0, 0.12, 0.25, 0.5];

/// The page previews' resolution, dpi.
const THUMB_DPI: u32 = 18;

/// A printer added in Settings, with its page settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SysPrinter {
    /// The computer's id for it (CUPS queue or Windows printer): what jobs
    /// are sent to.
    pub name: String,
    /// The name people know it by (CUPS `Description:`), picked up from the
    /// computer's list; empty until then (the name shows).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// The system profile it started from.
    pub profile: String,
    /// The paper a sheet prints on unless the dialog picks another (a
    /// [`Paper`] key).
    pub paper: String,
    pub margin_in: f32,
    pub dpi: u32,
    pub mirror: bool,
    /// An RGB output profile for the printer and its ink.
    pub icc: Option<PathBuf>,
    /// Split a sheet bigger than the paper across pages.
    pub tile: bool,
}

impl Default for SysPrinter {
    fn default() -> Self {
        Self::new("")
    }
}

impl SysPrinter {
    /// A printer with the built-in System printer profile's settings.
    pub fn new(name: &str) -> Self {
        let p = printers::system_built_in()
            .iter()
            .find(|p| p.id == DEFAULT_PROFILE)
            .expect("the System printer profile is built in");
        Self {
            name: name.to_string(),
            description: String::new(),
            profile: p.id.clone(),
            paper: p.paper.key(),
            margin_in: p.margin_in,
            dpi: p.dpi,
            mirror: p.mirror,
            icc: None,
            tile: false,
        }
    }

    /// The name shown: the description, or the queue name.
    pub fn display_name(&self) -> &str {
        if self.description.is_empty() {
            &self.name
        } else {
            &self.description
        }
    }

    /// The paper it's set to (Letter if the setting doesn't read).
    pub fn paper(&self) -> Paper {
        Paper::parse(&self.paper).unwrap_or(Paper::Letter)
    }

    /// Its status from the profile.
    pub fn status(&self) -> printers::Status {
        printers::system_built_in()
            .iter()
            .find(|p| p.id == self.profile)
            .map_or(printers::Status::Alpha, |p| p.status)
    }

    /// The engine's page setup on `paper`, with the output profile loaded.
    pub fn setup(&self, paper: Paper) -> Result<PageSetup, String> {
        let output = match &self.icc {
            Some(p) => Some((
                Arc::new(IccProfile::load(p).map_err(|e| {
                    format!("The color profile {} can't be used: {e}", p.display())
                })?),
                Intent::Perceptual,
            )),
            None => None,
        };
        Ok(PageSetup {
            paper,
            margin_in: self.margin_in,
            dpi: if printers::SYSTEM_DPI.contains(&self.dpi) {
                self.dpi
            } else {
                300
            },
            mirror: self.mirror,
            tile: self.tile,
            output,
        })
    }
}

/// The print dialog with a system printer chosen.
pub struct SysDialog {
    /// The added printer's name.
    pub printer: String,
    pub paper: Paper,
    /// What the plan was asked for.
    asked: Option<String>,
    pub planned: Option<Planned>,
}

/// A planned job: the pages and their previews, or why it can't print.
#[derive(Clone)]
pub struct Planned {
    key: String,
    pub result: Result<Pages, String>,
}

#[derive(Clone)]
pub struct Pages {
    pub count: usize,
    /// Columns when split (the thumbnails are in print order, row by row).
    pub cols: usize,
    pub mirror: bool,
    pub thumbs: Vec<Pixels>,
}

/// System printers: what the computer says about them, and the jobs.
#[derive(Default)]
pub struct SysUi {
    pub dialog: Option<SysDialog>,
    /// The computer's printers, as last listed (with their states).
    pub listed: Option<Result<Vec<SystemPrinter>, String>>,
    /// Scenes and tests: a made-up list instead of asking the computer.
    pub fake: Option<Vec<SystemPrinter>>,
    /// Settings: the computer's printers are shown to pick one to add.
    pub add_open: bool,
    /// A select open in the dialog or on a Settings card.
    pub select: Option<&'static str>,
    /// A job is being sent.
    pub sending: bool,
    list_job: Latest<Result<Vec<SystemPrinter>, String>>,
    plan_job: Latest<Planned>,
    send_job: Latest<Result<Sent, String>>,
    watcher: Option<Watcher>,
    /// Tests: what the last dry-run send said.
    pub last_dry_run: Option<Result<String, String>>,
}

/// A sent job: the message, and the CUPS request id to watch.
#[derive(Clone)]
pub struct Sent {
    message: String,
    queue: String,
    request: Option<String>,
}

/// How often printers' states are read while they're on screen.
pub const STATUS_EVERY: std::time::Duration = std::time::Duration::from_secs(5);

/// What the status thread is told.
enum Cmd {
    /// Printers are on screen (the print dialog, Settings › Connection):
    /// read their states every [`STATUS_EVERY`], or stop.
    Want(bool),
    /// Read the states again when this CUPS job leaves its queue.
    Watch { queue: String, request: String },
}

/// The status thread: it reads the printers' states only while they're on
/// screen or a sent job is still queued, and sleeps otherwise.
struct Watcher {
    tx: std::sync::mpsc::Sender<Cmd>,
    rx: std::sync::mpsc::Receiver<Result<Vec<SystemPrinter>, String>>,
    wanted: bool,
}

impl Watcher {
    fn start(waker: Option<rune::Waker>) -> Option<Watcher> {
        use std::sync::mpsc::{RecvTimeoutError, channel};
        let (tx, crx) = channel::<Cmd>();
        let (otx, rx) = channel();
        std::thread::Builder::new()
            .name("opendtf-printer-status".into())
            .spawn(move || {
                let mut want = false;
                // Jobs to watch, and when to give up on each.
                let mut watch: Vec<(String, String, std::time::Instant)> = Vec::new();
                loop {
                    let got = if want || !watch.is_empty() {
                        crx.recv_timeout(STATUS_EVERY)
                    } else {
                        crx.recv().map_err(|_| RecvTimeoutError::Disconnected)
                    };
                    let mut read = false;
                    match got {
                        Ok(Cmd::Want(w)) => {
                            read = w && !want;
                            want = w;
                        }
                        Ok(Cmd::Watch { queue, request }) => {
                            let until =
                                std::time::Instant::now() + std::time::Duration::from_secs(3600);
                            watch.push((queue, request, until));
                        }
                        Err(RecvTimeoutError::Timeout) => {
                            read = want;
                            let before = watch.len();
                            let now = std::time::Instant::now();
                            watch.retain(|(q, id, until)| now < *until && os::job_waiting(q, id));
                            read |= watch.len() < before;
                        }
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                    if read {
                        if otx.send(os::printers()).is_err() {
                            return;
                        }
                        if let Some(w) = &waker {
                            w();
                        }
                    }
                }
            })
            .ok()?;
        Some(Watcher {
            tx,
            rx,
            wanted: false,
        })
    }
}

impl SysUi {
    pub fn set_waker(&mut self, w: rune::Waker) {
        self.list_job.set_waker(w.clone());
        self.plan_job.set_waker(w.clone());
        self.send_job.set_waker(w);
    }
}

/// Work runs on this thread in tests and headless scenes.
fn sync() -> bool {
    cfg!(test) || crate::headless()
}

/// A margin as the card shows it.
pub fn margin_name(m: f32) -> String {
    if m == 0.0 {
        "None (borderless)".into()
    } else {
        format!("{m} in ({:.0} mm)", m * 25.4)
    }
}

/// What a planned job's blocker says when the sheet is bigger than the
/// paper.
pub fn too_big_text(
    sheet: (f32, f32),
    paper: Paper,
    printable_in: (f32, f32),
    tile: bool,
    inch: bool,
) -> String {
    let size = |w_mm: f32, h_mm: f32| {
        if inch {
            format!("{:.2} × {:.2} in", w_mm / 25.4, h_mm / 25.4)
        } else {
            format!("{w_mm:.0} × {h_mm:.0} mm")
        }
    };
    let (pw, ph) = printable_in;
    let mut t = format!(
        "The sheet is {}; {} prints {} inside its margins. Choose a bigger paper",
        size(sheet.0, sheet.1),
        paper.label(),
        size(pw * 25.4, ph * 25.4)
    );
    if tile {
        t.push('.');
    } else {
        t.push_str(", or turn on Split pages for this printer in Settings › Printer › Printers.");
    }
    t
}

struct PlanInput {
    key: String,
    art: Option<SheetArtwork>,
    setup: Result<PageSetup, String>,
    inch: bool,
}

impl PlanInput {
    fn run(self) -> Planned {
        let key = self.key.clone();
        let result = (|| {
            let setup = self.setup?;
            let spec = self
                .art
                .and_then(SheetArtwork::finish)
                .ok_or_else(|| "The sheet is empty.".to_string())?;
            let canvas = spec.canvas(setup.dpi as f32);
            let plan = match engine::plan(canvas.width, canvas.height, &setup) {
                Ok(p) => p,
                Err(LayoutError::TooBig { .. }) => {
                    return Err(too_big_text(
                        (spec.w_mm, spec.h_mm),
                        setup.paper,
                        setup.printable_in(),
                        setup.tile,
                        self.inch,
                    ));
                }
                Err(e) => return Err(format!("{}.", capitalized(&e.to_string()))),
            };
            let lo = spec.canvas(THUMB_DPI as f32);
            let thumbs = engine::thumbnails(&plan, &lo, &setup)
                .into_iter()
                .map(|t| {
                    let rgba = image::DynamicImage::ImageRgb8(t).to_rgba8();
                    Pixels::from_rgba(rgba.width(), rgba.height(), rgba.into_raw())
                })
                .collect();
            Ok(Pages {
                count: plan.pages.len(),
                cols: plan.cols as usize,
                mirror: setup.mirror,
                thumbs,
            })
        })();
        Planned { key, result }
    }
}

fn capitalized(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// What a send prints.
enum Content {
    /// The sheet's artwork.
    Sheet(Option<SheetArtwork>),
    /// The size test: a 100 mm square with 1 cm marks.
    SizeTest,
}

/// The size test's square, mm.
pub const SIZE_TEST_MM: f32 = 100.0;

struct SendInput {
    /// The printer's name as shown.
    shown: String,
    content: Content,
    setup: Result<PageSetup, String>,
    job: os::Job,
    /// Tests and scenes: only say what would be sent.
    how: os::Send,
}

impl SendInput {
    fn run(self) -> Result<Sent, String> {
        let setup = self.setup?;
        let canvas = match self.content {
            Content::Sheet(art) => art
                .and_then(SheetArtwork::finish)
                .ok_or_else(|| "The sheet is empty.".to_string())?
                .canvas(setup.dpi as f32),
            Content::SizeTest => engine::ruler_square(SIZE_TEST_MM, setup.dpi),
        };
        let dir = std::env::temp_dir().join("opendtf-print");
        let stem = crate::export::sanitize(&self.job.title);
        let files = engine::write_job(&canvas, &setup, &dir, &stem)?;
        let sent = os::send(&self.job, &setup, &canvas, &files, &self.how)?;
        if self.how == os::Send::DryRun {
            let _ = std::fs::remove_file(&files.pdf);
            return Ok(Sent {
                message: format!("Would send to {}: {}", self.shown, sent.command),
                queue: self.job.printer.clone(),
                request: None,
            });
        }
        let _ = std::fs::remove_file(&files.pdf);
        let id = sent.output.trim();
        let request = os::request_id(id);
        let shown = request.as_deref().unwrap_or(id);
        Ok(Sent {
            message: if shown.is_empty() {
                format!("Sent to {}.", self.shown)
            } else {
                format!("Sent to {} ({shown}).", self.shown)
            },
            queue: self.job.printer.clone(),
            request,
        })
    }
}

impl State {
    /// The printers added in Settings.
    pub fn sys_printers(&self) -> &[SysPrinter] {
        &self.prefs.prefs.sys_printers
    }

    /// The sheet asks for white ink (the underbase is on): a system printer
    /// prints none, and the Print dialog says so.
    pub fn sheet_wants_white(&self) -> bool {
        !self.print.white_off
    }

    /// Printer tools off, a system printer added: Print sheet prints on
    /// the system printers only.
    pub fn desktop_print_only(&self) -> bool {
        !self.printer_tools() && !self.sys_printers().is_empty()
    }

    /// The added printer this sheet prints on, if it's not the M1630.
    pub fn sheet_sys_printer(&self) -> Option<&SysPrinter> {
        let name = self.sheet_printer.as_ref()?;
        self.sys_printers().iter().find(|p| &p.name == name)
    }

    /// What the computer says about an added printer.
    pub fn sys_state(&self, name: &str) -> PrinterState {
        let list = match (&self.sys.fake, &self.sys.listed) {
            (Some(f), _) => f.as_slice(),
            (None, Some(Ok(l))) => l.as_slice(),
            _ => &[],
        };
        list.iter()
            .find(|p| p.name == name)
            .map_or(PrinterState::Unknown, |p| p.state)
    }

    /// The computer's printers (for Add a printer…), if listed.
    pub fn sys_listed(&self) -> Option<Result<&[SystemPrinter], &str>> {
        if let Some(f) = &self.sys.fake {
            return Some(Ok(f.as_slice()));
        }
        self.sys
            .listed
            .as_ref()
            .map(|r| r.as_ref().map(|v| v.as_slice()).map_err(|e| e.as_str()))
    }

    /// Ask the computer for its printers and their states again.
    pub fn refresh_sys_printers(&mut self) {
        if let Some(f) = self.sys.fake.clone() {
            self.install_sys_listed(Ok(f));
            return;
        }
        if sync() {
            // Tests and scenes never ask the computer.
            self.sys.listed.get_or_insert(Ok(Vec::new()));
            return;
        }
        self.sys.list_job.request((), |_| os::printers());
    }

    /// Print sheet / File › Print… with this sheet set to a system printer.
    pub fn open_sys_print(&mut self) {
        let Some(p) = self.sheet_sys_printer().cloned() else {
            return;
        };
        self.banner = None;
        self.sys.select = None;
        self.sys.dialog = Some(SysDialog {
            printer: p.name.clone(),
            paper: p.paper(),
            asked: None,
            planned: None,
        });
        self.refresh_sys_printers();
        self.refresh_sys_plan();
    }

    pub fn close_sys_print(&mut self) {
        self.sys.dialog = None;
        self.sys.select = None;
        self.sys.plan_job.cancel();
    }

    /// The Printer row: 0 is the M1630, then each added printer.
    pub fn choose_sheet_printer(&mut self, i: usize) {
        self.sys.select = None;
        let want = i
            .checked_sub(1)
            .and_then(|j| self.sys_printers().get(j))
            .map(|p| p.name.clone());
        if want == self.sheet_printer && (want.is_none() == self.sys.dialog.is_none()) {
            return;
        }
        self.sheet_printer = want;
        if self.sheet_printer.is_some() {
            // Leave the M1630's preparation, if it was running.
            self.cancel_print();
            self.open_sys_print();
        } else {
            self.close_sys_print();
            self.request_print();
        }
    }

    /// The dialog's Paper choice.
    pub fn set_sys_paper(&mut self, paper: Paper) {
        self.sys.select = None;
        if let Some(d) = self.sys.dialog.as_mut() {
            d.paper = paper;
        }
        self.refresh_sys_plan();
    }

    fn sys_plan_key(&self) -> Option<String> {
        let d = self.sys.dialog.as_ref()?;
        let p = self.sys_printers().iter().find(|p| p.name == d.printer)?;
        Some(format!(
            "{}|{}|{}|{}|{}|{}|{:?}",
            p.name,
            d.paper.key(),
            p.margin_in,
            p.dpi,
            p.mirror,
            p.tile,
            p.icc,
        ))
    }

    /// Plan the pages again if the printer, the paper or the sheet changed.
    pub fn refresh_sys_plan(&mut self) {
        let Some(key) = self.sys_plan_key() else {
            return;
        };
        let Some(d) = self.sys.dialog.as_ref() else {
            return;
        };
        if d.asked.as_deref() == Some(key.as_str()) {
            return;
        }
        let paper = d.paper;
        let setup = self
            .sheet_sys_printer()
            .ok_or_else(|| "That printer was removed.".to_string())
            .and_then(|p| p.setup(paper));
        let input = PlanInput {
            key: key.clone(),
            art: self.system_print_artwork(),
            setup,
            inch: self.prefs.prefs.inch,
        };
        if let Some(d) = self.sys.dialog.as_mut() {
            d.asked = Some(key);
        }
        if sync() {
            let planned = input.run();
            if let Some(d) = self.sys.dialog.as_mut() {
                d.planned = Some(planned);
            }
        } else {
            self.sys.plan_job.request(input, PlanInput::run);
        }
    }

    /// The plan, if it's for what the dialog shows now.
    pub fn sys_planned(&self) -> Option<&Planned> {
        let d = self.sys.dialog.as_ref()?;
        d.planned
            .as_ref()
            .filter(|p| d.asked.as_deref() == Some(p.key.as_str()))
    }

    /// Print: render and send off the UI thread.
    pub fn confirm_sys_print(&mut self) {
        let Some(d) = self.sys.dialog.as_ref() else {
            return;
        };
        if !self.sys_planned().is_some_and(|p| p.result.is_ok()) || self.sys.sending {
            return;
        }
        let paper = d.paper;
        let Some(p) = self.sheet_sys_printer().cloned() else {
            return;
        };
        let input = SendInput {
            shown: p.display_name().to_string(),
            content: Content::Sheet(self.system_print_artwork()),
            setup: p.setup(paper),
            job: os::Job {
                printer: p.name.clone(),
                title: self.system_print_title(),
                copies: 1,
            },
            how: os::Send::Print,
        };
        self.close_sys_print();
        self.message = Some(format!("Sending the sheet to {}…", p.display_name()));
        self.start_send(input);
    }

    /// Print a size test on added printer `i`: the 100 mm square, on its
    /// paper with its margins and mirror, through the same path as Print.
    pub fn sys_size_test(&mut self, i: usize) {
        if self.sys.sending {
            return;
        }
        let Some(p) = self.sys_printers().get(i).cloned() else {
            return;
        };
        let input = SendInput {
            shown: p.display_name().to_string(),
            content: Content::SizeTest,
            setup: p.setup(p.paper()),
            job: os::Job {
                printer: p.name.clone(),
                title: "OpenDTF size test".into(),
                copies: 1,
            },
            how: os::Send::Print,
        };
        self.message = Some(format!("Sending the size test to {}…", p.display_name()));
        self.start_send(input);
    }

    /// Send off the UI thread. Tests and scenes never print: they make the
    /// files and only say what would be sent (a dry run).
    fn start_send(&mut self, mut input: SendInput) {
        self.sys.sending = true;
        if sync() {
            input.how = os::Send::DryRun;
            let r = input.run();
            self.sys.last_dry_run = Some(r.clone().map(|s| s.message));
            self.sys_sent(r);
        } else {
            self.sys.send_job.request(input, SendInput::run);
        }
    }

    fn system_print_title(&self) -> String {
        match self.project_name() {
            n if n == "Untitled" => "OpenDTF sheet".into(),
            n => n,
        }
    }

    /// The result of a send: a message on success, the banner on failure.
    /// The printers' states are read again now, and when the job leaves
    /// the queue.
    fn sys_sent(&mut self, r: Result<Sent, String>) {
        self.sys.sending = false;
        match r {
            Ok(sent) => {
                self.message = Some(sent.message);
                self.refresh_sys_printers();
                if let Some(request) = sent.request
                    && let Some(w) = self.sys_watcher()
                {
                    let _ = w.tx.send(Cmd::Watch {
                        queue: sent.queue,
                        request,
                    });
                }
            }
            Err(e) => {
                self.message = None;
                self.banner_title = "Printing didn't start".into();
                self.banner = Some(e);
            }
        }
    }

    /// Pick up finished lists, plans and sends. True when something changed.
    pub fn poll_sys(&mut self) -> bool {
        let mut changed = false;
        if let Some(l) = self.sys.list_job.take() {
            self.install_sys_listed(l);
            changed = true;
        }
        let from_watcher: Vec<_> = self
            .sys
            .watcher
            .as_ref()
            .map(|w| w.rx.try_iter().collect())
            .unwrap_or_default();
        for l in from_watcher {
            self.install_sys_listed(l);
            changed = true;
        }
        // Read the states every few seconds while printers are on screen.
        let want = self.sys_on_screen();
        if want != self.sys.watcher.as_ref().is_some_and(|w| w.wanted)
            && let Some(w) = self.sys_watcher()
        {
            w.wanted = want;
            let _ = w.tx.send(Cmd::Want(want));
        }
        if let Some(p) = self.sys.plan_job.take()
            && let Some(d) = self.sys.dialog.as_mut()
        {
            d.planned = Some(p);
            changed = true;
        }
        if let Some(r) = self.sys.send_job.take() {
            self.sys_sent(r);
            changed = true;
        }
        if self.sys.dialog.is_some() && self.sys_plan_key() != self.sys_dialog_asked() {
            self.refresh_sys_plan();
            changed = true;
        }
        changed
    }

    /// Printers' states are on screen: the print dialog with a system
    /// printer, or Settings › Printers with one added.
    pub fn sys_on_screen(&self) -> bool {
        self.sys.dialog.is_some()
            || (self.prefs.open
                && self.prefs.page == crate::prefs::Page::Printers
                && (!self.sys_printers().is_empty() || self.sys.add_open))
    }

    /// The status thread, started the first time it's needed (never in
    /// tests or scenes).
    fn sys_watcher(&mut self) -> Option<&mut Watcher> {
        if sync() || self.sys.fake.is_some() {
            return None;
        }
        if self.sys.watcher.is_none() {
            self.sys.watcher = Watcher::start(self.waker.clone());
        }
        self.sys.watcher.as_mut()
    }

    /// A fresh list of the computer's printers: their states, and the
    /// names people know them by for printers added before (saved once).
    pub fn install_sys_listed(&mut self, l: Result<Vec<SystemPrinter>, String>) {
        if let Ok(list) = &l {
            let updates: Vec<(usize, String)> = self
                .sys_printers()
                .iter()
                .enumerate()
                .filter_map(|(i, p)| {
                    let d = &list.iter().find(|q| q.name == p.name)?.description;
                    (d != &p.description && d != &p.name).then(|| (i, d.clone()))
                })
                .collect();
            if !updates.is_empty() {
                self.set_prefs_quiet(|pr| {
                    for (i, d) in updates {
                        if let Some(p) = pr.sys_printers.get_mut(i) {
                            p.description = d;
                        }
                    }
                });
            }
        }
        self.sys.listed = Some(l);
    }

    fn sys_dialog_asked(&self) -> Option<String> {
        self.sys.dialog.as_ref().and_then(|d| d.asked.clone())
    }

    // ── Settings ──────────────────────────────────────────────────────

    /// Add a printer… : show the computer's printers.
    pub fn open_add_sys_printer(&mut self) {
        self.sys.add_open = !self.sys.add_open;
        if self.sys.add_open {
            self.refresh_sys_printers();
        }
    }

    pub fn add_sys_printer(&mut self, name: &str) {
        self.sys.add_open = false;
        if self.sys_printers().iter().any(|p| p.name == name)
            || self.sys_printers().len() >= MAX_PRINTERS
        {
            return;
        }
        let mut p = SysPrinter::new(name);
        // The printer's own default paper, when it's A4 (CUPS; Letter
        // otherwise).
        if !sync()
            && self.sys.fake.is_none()
            && let Some(pp) = os::default_paper(name)
        {
            p.paper = pp.key();
        }
        if let Some(Ok(list)) = self.sys_listed()
            && let Some(q) = list.iter().find(|q| q.name == name)
            && q.description != q.name
        {
            p.description = q.description.clone();
        }
        let shown = p.display_name().to_string();
        self.set_prefs(|pr| pr.sys_printers.push(p));
        self.message = Some(format!(
            "Added {shown}. Choose it in the Printer row when you print a sheet."
        ));
    }

    pub fn remove_sys_printer(&mut self, i: usize) {
        let Some(name) = self.sys_printers().get(i).map(|p| p.name.clone()) else {
            return;
        };
        self.set_prefs(|pr| {
            pr.sys_printers.remove(i);
        });
        if self.sheet_printer.as_deref() == Some(name.as_str()) {
            self.sheet_printer = None;
        }
    }

    pub fn edit_sys_printer(&mut self, i: usize, f: impl FnOnce(&mut SysPrinter)) {
        self.sys.select = None;
        self.set_prefs(|pr| {
            if let Some(p) = pr.sys_printers.get_mut(i) {
                f(p);
            }
        });
    }

    /// The card's color profile: pick an ICC file.
    pub fn choose_sys_icc(&mut self, i: usize, tx: &mut rune::Tx) {
        let options = rune::FileDialogOptions {
            title: "Choose the printer's color profile".into(),
            filters: vec![("ICC color profile".into(), vec!["icc".into(), "icm".into()])],
            ..Default::default()
        };
        tx.open_file(options, move |s: &mut State, result, _| match result {
            Ok(Some(path)) => {
                match IccProfile::load(&path) {
                    Ok(p) if p.is_rgb() => s.edit_sys_printer(i, |q| q.icc = Some(path)),
                    Ok(_) => s.message = Some(
                        "That profile isn't an RGB printer profile; printer drivers here take RGB."
                            .into(),
                    ),
                    Err(e) => s.message = Some(format!("Couldn't read that profile: {e}")),
                }
            }
            Ok(None) => {}
            Err(e) => s.message = Some(format!("File dialog failed: {e}")),
        });
    }
}

/// A made-up list of the computer's printers for scenes and tests.
pub fn fake_printers() -> Vec<SystemPrinter> {
    vec![
        SystemPrinter {
            name: "EPSON_ET_2800_Series".into(),
            description: "EPSON ET-2800 Series".into(),
            default: true,
            state: PrinterState::Ready,
        },
        SystemPrinter {
            name: "Canon_G3070_series".into(),
            description: "Canon G3070 series".into(),
            default: false,
            state: PrinterState::NoPaper,
        },
        SystemPrinter {
            name: "Office_laser".into(),
            description: "Office laser".into(),
            default: false,
            state: PrinterState::Off,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    fn block(name: &str, w_mm: f32, h_mm: f32) -> crate::Item {
        let px = |mm: f32| (mm / 25.4 * 100.0).round() as u32;
        crate::Item::new(
            name,
            RgbaImage::from_pixel(px(w_mm), px(h_mm), Rgba([30, 120, 220, 255])),
            w_mm,
        )
    }

    fn with_epson() -> State {
        let mut s = State::default();
        s.sys.fake = Some(fake_printers());
        s.prefs.prefs.sys_printers = vec![SysPrinter::new("EPSON_ET_2800_Series")];
        s.install_sys_listed(Ok(fake_printers()));
        s
    }

    #[test]
    fn the_printer_row_is_hidden_with_no_system_printers() {
        let s = State::default();
        assert!(s.sys_printers().is_empty());
        assert!(!crate::view::printer_row_shown(&s));
        let s = with_epson();
        assert!(crate::view::printer_row_shown(&s));
    }

    #[test]
    fn a_sheet_too_big_for_the_paper_names_the_sizes() {
        let mut s = with_epson();
        s.prefs.prefs.inch = true;
        s.items.push(block("big", 254.0, 254.0));
        crate::scenes::render_all_now(&mut s);
        s.sheet_printer = Some("EPSON_ET_2800_Series".into());
        s.open_sys_print();
        let p = s.sys_planned().expect("planned");
        let e = p.result.as_ref().err().expect("too big");
        assert!(e.contains("The sheet is 10.00 × 10.00 in"), "{e}");
        assert!(
            e.contains("Letter (8.5 × 11 in) prints 8.26 × 10.76 in"),
            "{e}"
        );
        assert!(
            e.contains("turn on Split pages for this printer in Settings › Printer › Printers"),
            "{e}"
        );
        // A bigger paper fits it, one page, not mirrored by default.
        s.set_sys_paper(Paper::Tabloid);
        let p = s.sys_planned().unwrap().result.as_ref().unwrap();
        assert_eq!(p.count, 1);
        assert!(!p.mirror);
        assert_eq!(p.thumbs.len(), 1);
    }

    #[test]
    fn switching_the_printer_row_swaps_the_dialog() {
        let mut s = with_epson();
        s.items.push(block("a", 50.0, 50.0));
        crate::scenes::render_all_now(&mut s);
        s.sheet_printer = Some("EPSON_ET_2800_Series".into());
        s.request_print();
        assert!(s.sys.dialog.is_some());
        assert!(!s.print_flow.dialog_open());
        assert_eq!(s.sys_state("EPSON_ET_2800_Series"), PrinterState::Ready);
        s.choose_sheet_printer(0);
        assert!(s.sys.dialog.is_none());
        assert_eq!(s.sheet_printer, None);
    }

    #[test]
    fn a_sheet_remembers_its_printer_through_save_and_load() {
        let dir = std::env::temp_dir().join(format!("opendtf-sysproj-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = with_epson();
        s.items.push(block("a", 50.0, 50.0));
        crate::scenes::render_all_now(&mut s);
        let before = s.fingerprint();
        s.sheet_printer = Some("EPSON_ET_2800_Series".into());
        assert_ne!(
            s.fingerprint(),
            before,
            "choosing a printer is a change to save"
        );
        let path = s.save_project_to(&dir.join("mugs")).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("\"printer\": \"EPSON_ET_2800_Series\""),
            "{text}"
        );
        let mut t = with_epson();
        t.open_project(&path);
        assert_eq!(t.sheet_printer.as_deref(), Some("EPSON_ET_2800_Series"));
        assert!(t.sheet_sys_printer().is_some());
        // A new sheet goes back to the M1630.
        t.new_project();
        assert_eq!(t.sheet_printer, None);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_name_people_know_shows_and_old_prefs_pick_it_up() {
        let mut s = State::default();
        s.sys.fake = Some(fake_printers());
        s.add_sys_printer("EPSON_ET_2800_Series");
        assert_eq!(s.sys_printers()[0].display_name(), "EPSON ET-2800 Series");
        assert_eq!(
            s.sys_printers()[0].name,
            "EPSON_ET_2800_Series",
            "the id to send to"
        );
        // Saved before descriptions: just the queue name, until a refresh.
        let mut t = State::default();
        t.prefs.prefs.sys_printers = vec![SysPrinter::new("EPSON_ET_2800_Series")];
        assert_eq!(t.sys_printers()[0].display_name(), "EPSON_ET_2800_Series");
        t.install_sys_listed(Ok(fake_printers()));
        assert_eq!(t.sys_printers()[0].display_name(), "EPSON ET-2800 Series");
    }

    #[test]
    fn a_printers_state_updates_from_printing_to_idle() {
        let mut s = State::default();
        s.prefs.prefs.sys_printers = vec![SysPrinter::new("EPSON_ET_2800_Series")];
        let printing = os::parse_lpstat(
            "printer EPSON_ET_2800_Series now printing EPSON_ET_2800_Series-29.  enabled since x\n\
             \tDescription: EPSON ET-2800 Series\n",
        );
        s.install_sys_listed(Ok(printing));
        assert_eq!(s.sys_state("EPSON_ET_2800_Series"), PrinterState::Printing);
        let idle = os::parse_lpstat(
            "printer EPSON_ET_2800_Series is idle.  enabled since x\n\
             \tDescription: EPSON ET-2800 Series\n",
        );
        s.install_sys_listed(Ok(idle));
        assert_eq!(s.sys_state("EPSON_ET_2800_Series"), PrinterState::Ready);
    }

    #[test]
    fn states_are_read_only_while_printers_are_on_screen() {
        let mut s = with_epson();
        assert!(!s.sys_on_screen());
        s.open_prefs();
        s.prefs.page = crate::prefs::Page::Connection;
        assert!(!s.sys_on_screen(), "the M1630's page");
        s.prefs.page = crate::prefs::Page::Printers;
        assert!(s.sys_on_screen());
        s.prefs.page = crate::prefs::Page::General;
        assert!(!s.sys_on_screen());
        s.prefs.open = false;
        s.items.push(block("a", 50.0, 50.0));
        crate::scenes::render_all_now(&mut s);
        s.sheet_printer = Some("EPSON_ET_2800_Series".into());
        s.request_print();
        assert!(s.sys_on_screen());
        s.close_sys_print();
        assert!(!s.sys_on_screen());
        // Tests never start the status thread.
        s.poll_sys();
        assert!(s.sys.watcher.is_none());
    }

    #[test]
    fn the_size_test_sends_a_100_mm_square_with_the_printers_settings() {
        let mut s = with_epson();
        s.sys_size_test(0);
        let said = s.sys.last_dry_run.clone().expect("sent").expect("ok");
        assert!(
            said.starts_with("Would send to EPSON ET-2800 Series:"),
            "{said}"
        );
        if !cfg!(windows) {
            assert!(said.contains("-t 'OpenDTF size test'"), "{said}");
            assert!(said.contains("media=Letter"), "{said}");
        }
        assert!(!s.sys.sending);
        // The same message path as Print.
        assert_eq!(s.message.as_deref(), Some(said.as_str()));
    }

    #[test]
    fn printer_tools_off_prints_on_system_printers_only() {
        let mut s = State::default();
        s.prefs.prefs.printer_tools = false;
        s.items.push(block("a", 50.0, 50.0));
        crate::scenes::render_all_now(&mut s);
        // No system printer: nothing changes.
        assert!(!s.desktop_print_only());
        assert!(!crate::keys::allowed(&s, crate::keys::Action::Print));
        s.request_print();
        assert!(s.sys.dialog.is_none() && !s.print_flow.dialog_open());
        assert!(
            !crate::menus::items(&s, false)
                .iter()
                .any(|i| i.item_id() == "file-print")
        );
        // A system printer added: Print sheet opens the dialog on it.
        s.sys.fake = Some(fake_printers());
        s.prefs.prefs.sys_printers = vec![SysPrinter::new("EPSON_ET_2800_Series")];
        assert!(s.desktop_print_only());
        assert!(crate::keys::allowed(&s, crate::keys::Action::Print));
        assert!(
            crate::menus::items(&s, false)
                .iter()
                .any(|i| i.item_id() == "file-print")
        );
        s.request_print();
        assert_eq!(
            s.sys.dialog.as_ref().map(|d| d.printer.as_str()),
            Some("EPSON_ET_2800_Series")
        );
        assert!(!s.print_flow.dialog_open(), "the M1630 stays hidden");
        let names = crate::view::printer_choices(&s);
        assert_eq!(names.len(), 1, "{names:?}");
        assert!(names[0].starts_with("EPSON ET-2800 Series"));
        // Printing sends it (a dry run in tests).
        s.confirm_sys_print();
        assert!(s.sys.last_dry_run.as_ref().unwrap().is_ok());
    }

    #[test]
    fn split_pages_lay_out_as_they_join() {
        use crate::view::sys_page_layout;
        // Two pages side by side: mirrored, page 2 sits left of page 1.
        assert_eq!(sys_page_layout(2, 2, true), vec![1, 0]);
        assert_eq!(sys_page_layout(2, 2, false), vec![0, 1]);
        assert_eq!(sys_page_layout(4, 2, true), vec![1, 0, 3, 2]);
        assert_eq!(sys_page_layout(3, 2, true), vec![1, 0, 2]);
        let mut s = with_epson();
        s.prefs.prefs.sys_printers[0].tile = true;
        // 11.8 × 3.9 in: too long for Letter even turned.
        s.items.push(block("wide", 300.0, 100.0));
        crate::scenes::render_all_now(&mut s);
        s.sheet_printer = Some("EPSON_ET_2800_Series".into());
        s.open_sys_print();
        let p = s.sys_planned().unwrap().result.as_ref().unwrap();
        assert_eq!((p.count, p.cols), (2, 2));
    }

    #[test]
    fn an_added_printer_round_trips_through_prefs() {
        let dir = std::env::temp_dir().join(format!("opendtf-sysprefs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut p = crate::prefs::Prefs::default();
        let mut e = SysPrinter::new("EPSON_ET_2800_Series");
        e.paper = "13x19".into();
        e.icc = Some("/tmp/subli.icc".into());
        e.tile = true;
        e.dpi = 600;
        p.sys_printers.push(e.clone());
        p.save(&dir).unwrap();
        let back = crate::prefs::Prefs::load(&dir);
        assert_eq!(back.sys_printers, vec![e]);
        assert_eq!(back.sys_printers[0].paper(), Paper::Super13x19);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn adding_uses_the_system_printer_profile_and_removing_resets_sheets() {
        let mut s = State::default();
        s.sys.fake = Some(fake_printers());
        s.add_sys_printer("EPSON_ET_2800_Series");
        s.add_sys_printer("EPSON_ET_2800_Series");
        assert_eq!(s.sys_printers().len(), 1);
        let p = &s.sys_printers()[0];
        assert!(!p.mirror && p.dpi == 300 && p.paper() == Paper::Letter);
        assert_eq!(p.status(), printers::Status::Alpha);
        s.sheet_printer = Some("EPSON_ET_2800_Series".into());
        s.remove_sys_printer(0);
        assert!(s.sys_printers().is_empty());
        assert_eq!(s.sheet_printer, None);
    }
}
