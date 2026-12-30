//! The job queue and the print history.
//!
//! A queued job is a frozen copy of the sheet taken when it was added: the
//! items as the print pipeline sees them (working images, positions, ink
//! settings), the sheet's print settings and media, a thumbnail and a name.
//! Later edits to the sheet never change it. Jobs print one after another
//! through the same pipeline as "Print sheet" (`print::prepare`,
//! `print::start`, the pass counter for the clean during long prints), with
//! the automatic cut or a 20 mm gap of blank film between them.
//!
//! Safety rules, all enforced here and tested:
//! - An error or a cancel stops the queue. Nothing else starts until the
//!   user chooses "Restart this job" or "Skip to next".
//! - Pause queue lets the running job finish and starts nothing after it.
//! - Pause before each job waits for the user before every job.
//! - With the film left on the roll set, the queue pauses before a job
//!   that would not fit.
//! - After a restart of the app the queue is never armed: the user starts
//!   it again.
//!
//! Every finished, stopped or failed job goes into the history (newest
//! last, at most [`HISTORY_MAX`]). Queue and history live in the settings
//! folder's `queue/` folder: `queue.json`, `history.jsonl` (one entry per
//! line, appended as jobs end, rewritten only when entries are removed or
//! the file has grown well past the cap; an old `history.json` is read and
//! replaced), a project file per sheet (`jobs/<id>.odtf`, the snapshot:
//! copies and reprints share their original's) and a small thumbnail
//! (`thumbs/<id>.png`). The files are written by a background thread, in
//! order (see [`Writer`]); a write that fails is reported through
//! [`Queue::take_save_error`].

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use image::RgbaImage;
use opendtf_protocol::weave::WeaveParams;
use rune::{Pixels, TextEdit};
use rune_kit::NumberFieldState;
use serde::{Deserialize, Serialize};

use crate::{Pending, Print, State, device, print, project};

pub type JobId = u64;

/// History entries kept; older ones are pruned with their files.
pub const HISTORY_MAX: usize = 500;
/// Blank film fed between jobs when they aren't cut apart, mm.
pub const GAP_MM: f64 = 20.0;
/// The folder (in the settings folder) holding the queue and history.
pub const DIR: &str = "queue";
const QUEUE_FILE: &str = "queue.json";
const HISTORY_FILE: &str = "history.jsonl";
/// The history before it was one entry per line (read once, then replaced).
const LEGACY_HISTORY_FILE: &str = "history.json";
/// The history file is rewritten (compacted) once it holds this many lines.
const HISTORY_COMPACT_AT: usize = 2 * HISTORY_MAX;
const FORMAT_VERSION: u32 = 1;
/// Thumbnail width, px (the sheet's width across the roll).
pub const THUMB_W: u32 = 72;
const THUMB_MAX_H: u32 = 360;
/// How long the "added to the queue" note stays up.
pub const TOAST_FOR: Duration = Duration::from_secs(6);

/// Milliseconds since 1970 (wall clock).
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

// ── a job ──────────────────────────────────────────────────────────────

/// What the print pipeline needs for one job, frozen when it was added.
#[derive(Clone)]
pub struct JobInput {
    /// The items as `print::prepare` takes them, with edits still to apply.
    pub sheet: Vec<(print::SheetItem, Option<Pending>)>,
    pub roll_mm: f32,
    pub mirror: bool,
    pub margin_mm: f32,
    /// The weave (feather, white volume, direction, speed, two-way
    /// alignment for that speed).
    pub weave: WeaveParams,
}

impl JobInput {
    /// Finish pending edits, compose and weave (runs on a worker), then
    /// set the cut or the gap after the job.
    pub fn prepare(self, cut: bool, gap_mm: f64) -> Result<print::Prepared, String> {
        // A crash in the RIP (re-raised from its threads) fails this job
        // with a message instead of leaving it preparing forever.
        crate::safety::catching(|| self.prepare_unguarded(cut, gap_mm))
            .unwrap_or_else(|m| Err(format!("The RIP crashed preparing this sheet: {m}")))
    }

    fn prepare_unguarded(self, cut: bool, gap_mm: f64) -> Result<print::Prepared, String> {
        let items: Vec<print::SheetItem> = self
            .sheet
            .into_iter()
            .map(|(mut it, pending)| {
                if let Some((src, e, h)) = pending {
                    it.image = crate::process(src, e, h).out;
                }
                it
            })
            .collect();
        print::prepare(
            &items,
            self.roll_mm,
            self.mirror,
            self.margin_mm,
            self.weave,
        )
        .map(|mut p| {
            p.set_auto_cut(cut);
            p.set_gap(gap_mm);
            p
        })
    }
}

/// Use and time of a job (an estimate until its plan is made).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Est {
    pub ink_ml: f64,
    pub film_mm: f64,
    pub secs: f64,
    pub cost: f64,
    pub passes: usize,
}

/// What is saved about a job: its name, sheet and settings, estimate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct JobInfo {
    pub id: JobId,
    pub name: String,
    /// When it was added (ms since 1970).
    pub added: i64,
    pub width_mm: f32,
    pub length_mm: f32,
    /// The designs' names (search).
    pub designs: Vec<String>,
    /// The sheet's print settings when it was added.
    pub print: Print,
    pub est: Est,
    /// The job whose snapshot and thumbnail files this one uses (copies and
    /// reprints of a sheet share one); `None` = its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files: Option<JobId>,
    /// The printer it prints on (the sheet's when it was added): `None` the
    /// M1630, `escp:<id>` a printer on OpenDTF's driver, else a printer on
    /// this computer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub printer: Option<String>,
}

impl Default for JobInfo {
    fn default() -> Self {
        Self {
            id: 0,
            name: String::new(),
            added: 0,
            width_mm: 0.0,
            length_mm: 0.0,
            designs: Vec::new(),
            print: Print::default(),
            est: Est::default(),
            files: None,
            printer: None,
        }
    }
}

impl JobInfo {
    /// The id its snapshot and thumbnail files are named after.
    pub fn files_id(&self) -> JobId {
        self.files.unwrap_or(self.id)
    }

    pub fn film_m(&self) -> f64 {
        self.est.film_mm / 1000.0
    }

    /// "Medium · unidirectional" style: speed, direction when it isn't the
    /// usual two-way.
    pub fn speed_text(&self) -> String {
        use opendtf_protocol::pass::PrintSpeed;
        use opendtf_protocol::weave::PrintDirection;
        let speed = match self.print.speed {
            PrintSpeed::High => "High",
            PrintSpeed::Medium => "Medium",
            PrintSpeed::Low => "Low",
        };
        match self.print.direction {
            PrintDirection::Bidirectional => format!("{speed} · bidirectional"),
            PrintDirection::Unidirectional => format!("{speed} · unidirectional"),
        }
    }
}

/// A job in the queue.
#[derive(Clone)]
pub struct QueueJob {
    pub info: JobInfo,
    /// The frozen print input. `None` for a job loaded from disk: it is
    /// made again from the job's snapshot file when the job starts.
    pub input: Option<Arc<JobInput>>,
    pub thumb: Option<Pixels>,
    /// Pause before each job: the user said "Start" for this one.
    pub released: bool,
    /// A job for another printer than the M1630: its artwork, frozen
    /// (`None` once loaded from disk: made again from the snapshot).
    pub art: Option<crate::export::SheetArtwork>,
}

// ── history ────────────────────────────────────────────────────────────

/// How a job ended.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Outcome {
    Printed,
    /// Stopped by the user (Stop, or the printer's panel).
    Canceled {
        done: usize,
        total: usize,
    },
    /// An error stopped it (the reason, as the driver said it).
    Failed {
        done: usize,
        total: usize,
        reason: String,
    },
}

impl Outcome {
    pub fn ok(&self) -> bool {
        matches!(self, Outcome::Printed)
    }
    /// Share of the job that printed (film and ink spent), 0..=1.
    pub fn fraction(&self) -> f64 {
        match self {
            Outcome::Printed => 1.0,
            Outcome::Canceled { done, total } | Outcome::Failed { done, total, .. } => {
                (*done as f64 / (*total).max(1) as f64).clamp(0.0, 1.0)
            }
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub info: JobInfo,
    /// When it ended (ms since 1970).
    pub ended: i64,
    /// How long it ran, s.
    pub secs: f64,
    pub outcome: Outcome,
    #[serde(skip)]
    pub thumb: Option<Pixels>,
    /// This session's print input (Reprint without reading the file).
    #[serde(skip)]
    pub input: Option<Arc<JobInput>>,
}

impl PartialEq for HistoryEntry {
    fn eq(&self, o: &Self) -> bool {
        self.info == o.info
            && self.ended == o.ended
            && self.secs == o.secs
            && self.outcome == o.outcome
    }
}

impl std::fmt::Debug for HistoryEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HistoryEntry")
            .field("id", &self.info.id)
            .field("name", &self.info.name)
            .field("outcome", &self.outcome)
            .finish()
    }
}

impl HistoryEntry {
    /// "Printed · 9 min · $1.45" / "Stopped at pass 61 of 98 (canceled)".
    pub fn status_text(&self, money: impl Fn(f64) -> String) -> String {
        match &self.outcome {
            Outcome::Printed => format!(
                "Printed · {} · {}",
                fmt_min(self.secs),
                money(self.info.est.cost)
            ),
            Outcome::Canceled { done, total } => {
                format!("Stopped at pass {done} of {total} (canceled)")
            }
            Outcome::Failed { done, total, .. } => {
                format!("Stopped at pass {done} of {total} (error)")
            }
        }
    }
}

impl PartialEq for QueueJob {
    fn eq(&self, o: &Self) -> bool {
        self.info == o.info && self.released == o.released
    }
}

// ── queue state ────────────────────────────────────────────────────────

/// Between two jobs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Between {
    /// The automatic cutter cuts the film after each job.
    #[default]
    Cut,
    /// [`GAP_MM`] of blank film after each job.
    Gap,
}

/// The queue stopped on an error or a cancel.
#[derive(Debug, Clone, PartialEq)]
pub struct Stop {
    pub job: JobId,
    pub name: String,
    pub done: usize,
    pub total: usize,
    /// Why, for people (the explained driver error, or "You stopped it").
    pub reason: String,
    pub canceled: bool,
    pub at: i64,
}

/// Why the queue waits before its next job.
#[derive(Debug, Clone, PartialEq)]
pub enum Hold {
    /// Pause before each job: waits for "Start".
    BeforeJob(JobId),
    /// The job needs more film than is left on the roll.
    FilmLow {
        job: JobId,
        need_m: f64,
        left_m: f64,
    },
}

/// What the queue does next.
#[derive(Debug, Clone, PartialEq)]
pub enum Next {
    Nothing,
    Wait(Hold),
    Start(JobId),
}

/// The job on the printer (or being prepared for it).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Active {
    pub id: JobId,
    /// Started on the print worker (false: composing and weaving).
    pub printing: bool,
    /// Started with "Print now" (the confirmation dialog), not by the queue.
    pub print_now: bool,
    pub started: i64,
}

/// In-app confirmations the queue asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confirm {
    ClearQueue,
    ClearHistory,
}

/// The panel's tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Queue,
    History,
}

/// Panel, menu, toast and dialog state (not saved).
pub struct Ui {
    /// The Queue | History panel is open (in place of the inspector).
    pub open: bool,
    pub tab: Tab,
    pub search: TextEdit,
    pub film_field: NumberFieldState,
    /// The Print sheet ▾ menu is open.
    pub add_menu: bool,
    /// "… added to the queue" (text, shown since).
    pub toast: Option<(String, Instant)>,
    pub confirm: Option<Confirm>,
    /// A job being renamed and its text.
    pub renaming: Option<(JobId, TextEdit)>,
    /// A card being dragged by its handle: id and travel so far.
    pub drag: Option<(JobId, f32)>,
    /// "Add copies…": the dialog is open and its field.
    pub copies_open: bool,
    pub copies_field: NumberFieldState,
    /// Print sheet ▾ → "Print on another printer ›" is open.
    pub other_open: bool,
}

impl Default for Ui {
    fn default() -> Self {
        Self {
            open: false,
            tab: Tab::Queue,
            search: TextEdit::new(""),
            film_field: NumberFieldState::new(None),
            add_menu: false,
            toast: None,
            confirm: None,
            renaming: None,
            drag: None,
            copies_open: false,
            copies_field: NumberFieldState::new(Some(2.0)),
            other_open: false,
        }
    }
}

/// Totals of a list of jobs.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Totals {
    pub jobs: usize,
    pub film_mm: f64,
    pub ink_ml: f64,
    pub secs: f64,
    pub cost: f64,
}

impl Totals {
    fn add(&mut self, e: &Est, share: f64) {
        self.jobs += 1;
        self.film_mm += e.film_mm * share;
        self.ink_ml += e.ink_ml * share;
        self.secs += e.secs * share;
        self.cost += e.cost * share;
    }
}

pub struct Queue {
    /// The jobs in print order; the active one (if any) first.
    pub jobs: Vec<QueueJob>,
    pub active: Option<Active>,
    /// The queue starts its next job on its own when the printer is free.
    pub armed: bool,
    pub stop: Option<Stop>,
    pub pause_each: bool,
    pub between: Between,
    /// Film left on the roll, m (`None`: not tracked).
    pub film_left_m: Option<f64>,
    /// The length typed last: "I loaded a new roll" puts it back.
    pub film_roll_m: Option<f64>,
    /// Oldest first.
    pub history: Vec<HistoryEntry>,
    next_id: JobId,
    /// Jobs done since the queue last ran empty ("job N of M").
    pub run_done: usize,
    /// `<settings>/queue` (`None`: nothing is saved, as in tests).
    pub dir: Option<PathBuf>,
    pub ui: Ui,
    /// The active job's prepared print, waiting for the printer to be
    /// ready again (it went busy or away while the job was prepared).
    pub ready_prep: Option<print::Prepared>,
    /// Jobs whose sheet the writer couldn't save (taken off the queue).
    unsaved: Arc<Mutex<Vec<JobId>>>,
    /// What the history file holds compared with `history`.
    saved: HistorySaved,
    /// Writes the files (started with the first save).
    writer: Option<Writer>,
    /// Thumbnails being read after a launch: (files id, picture).
    thumbs: Option<mpsc::Receiver<(JobId, Pixels)>>,
}

/// The history file against [`Queue::history`].
#[derive(Default)]
struct HistorySaved {
    /// Entries at the end of the history not in the file yet.
    unsaved: usize,
    /// Lines in the file.
    lines: usize,
    /// Entries were removed (or the file is the old format): rewrite it.
    rewrite: bool,
}

impl Default for Queue {
    fn default() -> Self {
        Self {
            jobs: Vec::new(),
            active: None,
            armed: false,
            stop: None,
            pause_each: false,
            between: Between::Cut,
            film_left_m: None,
            film_roll_m: None,
            history: Vec::new(),
            next_id: 1,
            run_done: 0,
            dir: None,
            ui: Ui::default(),
            ready_prep: None,
            unsaved: Default::default(),
            saved: HistorySaved::default(),
            writer: None,
            thumbs: None,
        }
    }
}

impl Queue {
    pub fn new_id(&mut self) -> JobId {
        let id = self.next_id.max(1);
        self.next_id = id + 1;
        id
    }

    pub fn job(&self, id: JobId) -> Option<&QueueJob> {
        self.jobs.iter().find(|j| j.info.id == id)
    }

    fn index(&self, id: JobId) -> Option<usize> {
        self.jobs.iter().position(|j| j.info.id == id)
    }

    pub fn is_active(&self, id: JobId) -> bool {
        self.active.is_some_and(|a| a.id == id)
    }

    /// The jobs still to print (not the active one).
    pub fn waiting(&self) -> impl Iterator<Item = &QueueJob> {
        self.jobs.iter().filter(|j| !self.is_active(j.info.id))
    }

    pub fn waiting_count(&self) -> usize {
        self.waiting().count()
    }

    pub fn is_empty(&self) -> bool {
        self.jobs.is_empty()
    }

    /// Add a job at the end; its place in the queue (1-based).
    pub fn push(&mut self, job: QueueJob) -> usize {
        self.jobs.push(job);
        self.jobs.len()
    }

    /// Take a job out of the queue (never the one printing).
    pub fn remove(&mut self, id: JobId) -> Option<QueueJob> {
        if self.is_active(id) {
            return None;
        }
        let i = self.index(id)?;
        if self.stop.as_ref().is_some_and(|s| s.job == id) {
            self.stop = None;
        }
        let j = self.jobs.remove(i);
        if self.jobs.is_empty() {
            self.armed = false;
            self.run_done = 0;
        }
        Some(j)
    }

    /// Move a waiting job to position `to` (0-based in the whole list). The
    /// active job stays first.
    pub fn move_to(&mut self, id: JobId, to: usize) -> bool {
        if self.is_active(id) {
            return false;
        }
        let Some(from) = self.index(id) else {
            return false;
        };
        let first = usize::from(self.active.is_some());
        let to = to.clamp(first, self.jobs.len() - 1);
        if to == from {
            return false;
        }
        let j = self.jobs.remove(from);
        self.jobs.insert(to, j);
        true
    }

    /// Remove every waiting job (not the one printing).
    pub fn clear_waiting(&mut self) -> Vec<QueueJob> {
        let (keep, gone): (Vec<_>, Vec<_>) = std::mem::take(&mut self.jobs)
            .into_iter()
            .partition(|j| self.active.is_some_and(|a| a.id == j.info.id));
        self.jobs = keep;
        self.stop = None;
        if self.jobs.is_empty() {
            self.armed = false;
            self.run_done = 0;
        }
        gone
    }

    pub fn rename(&mut self, id: JobId, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        if let Some(i) = self.index(id) {
            self.jobs[i].info.name = name.to_string();
        }
    }

    /// Totals of every job in the queue.
    pub fn totals(&self) -> Totals {
        let mut t = Totals::default();
        for j in &self.jobs {
            t.add(&j.info.est, 1.0);
        }
        t
    }

    /// Seconds until the queue is done, with `active_done` of the active
    /// job printed (0..=1).
    pub fn secs_left(&self, active_done: f64) -> f64 {
        self.jobs
            .iter()
            .map(|j| {
                let share = if self.is_active(j.info.id) {
                    1.0 - active_done.clamp(0.0, 1.0)
                } else {
                    1.0
                };
                j.info.est.secs * share
            })
            .sum()
    }

    /// Seconds until job `id` starts.
    pub fn secs_before(&self, id: JobId, active_done: f64) -> f64 {
        let mut t = 0.0;
        for j in &self.jobs {
            if j.info.id == id {
                break;
            }
            let share = if self.is_active(j.info.id) {
                1.0 - active_done.clamp(0.0, 1.0)
            } else {
                1.0
            };
            t += j.info.est.secs * share;
        }
        t
    }

    /// The first job that won't fit on the film left (counting every job
    /// before it), with the film the queue needs up to and including it.
    pub fn film_short(&self) -> Option<(JobId, f64, f64)> {
        let left = self.film_left_m?;
        let mut need = 0.0;
        for j in &self.jobs {
            need += j.info.film_m();
            if need > left + 1e-9 {
                return Some((j.info.id, self.total_film_m(), left));
            }
        }
        None
    }

    fn total_film_m(&self) -> f64 {
        self.jobs.iter().map(|j| j.info.film_m()).sum()
    }

    /// The next waiting job, in order.
    pub fn next_job(&self) -> Option<&QueueJob> {
        self.waiting().next()
    }

    /// What the queue would do with the printer free.
    pub fn next(&self, printer_free: bool) -> Next {
        if !self.armed || self.stop.is_some() || self.active.is_some() {
            return Next::Nothing;
        }
        let Some(j) = self.next_job() else {
            return Next::Nothing;
        };
        if let Some(left) = self.film_left_m
            && j.info.film_m() > left + 1e-9
        {
            return Next::Wait(Hold::FilmLow {
                job: j.info.id,
                need_m: j.info.film_m(),
                left_m: left,
            });
        }
        if self.pause_each && !j.released {
            return Next::Wait(Hold::BeforeJob(j.info.id));
        }
        if !printer_free {
            return Next::Nothing;
        }
        Next::Start(j.info.id)
    }

    /// Why an armed queue waits, if it does.
    pub fn hold(&self) -> Option<Hold> {
        match self.next(true) {
            Next::Wait(h) => Some(h),
            _ => None,
        }
    }

    /// The job is going to the printer.
    pub fn begin(&mut self, id: JobId, print_now: bool) {
        if let Some(i) = self.index(id) {
            let j = self.jobs.remove(i);
            self.jobs.insert(0, j);
        }
        self.active = Some(Active {
            id,
            printing: print_now,
            print_now,
            started: now_ms(),
        });
    }

    /// The job ended. Records it in the history; a printed job leaves the
    /// queue, a stopped or failed one stops the queue (it stays, first, for
    /// "Restart this job"). The film used comes off the film left.
    pub fn end(&mut self, outcome: Outcome, secs: f64, film_mm: f64, reason: &str) -> Ended {
        let Some(a) = self.active.take() else {
            return Ended::default();
        };
        let Some(i) = self.index(a.id) else {
            return Ended::default();
        };
        if let Some(left) = self.film_left_m.as_mut() {
            *left = (*left - film_mm * outcome.fraction() / 1000.0).max(0.0);
        }
        let ok = outcome.ok();
        let entry = HistoryEntry {
            info: self.jobs[i].info.clone(),
            ended: now_ms(),
            secs,
            outcome: outcome.clone(),
            thumb: self.jobs[i].thumb.clone(),
            input: self.jobs[i].input.clone(),
        };
        let pruned = self.record(entry);
        let mut ended = Ended {
            pruned,
            ..Default::default()
        };
        if ok {
            let j = self.jobs.remove(i);
            ended.removed = Some(j.info.id);
            self.run_done += 1;
            if self.jobs.is_empty() {
                self.run_done = 0;
                ended.finished = self.armed || a.print_now;
                self.armed = false;
            }
        } else {
            // Safety: nothing starts after an error or a cancel.
            self.armed = false;
            let (done, total, canceled) = match outcome {
                Outcome::Canceled { done, total } => (done, total, true),
                Outcome::Failed { done, total, .. } => (done, total, false),
                Outcome::Printed => unreachable!(),
            };
            self.jobs[i].released = false;
            // A print-now job with nothing queued after it: no queue to stop.
            if a.print_now && self.jobs.len() == 1 {
                let j = self.jobs.remove(i);
                ended.removed = Some(j.info.id);
                self.run_done = 0;
            } else {
                self.stop = Some(Stop {
                    job: a.id,
                    name: self.jobs[i].info.name.clone(),
                    done,
                    total,
                    reason: reason.to_string(),
                    canceled,
                    at: now_ms(),
                });
                ended.stopped = true;
            }
        }
        ended
    }

    /// The active job never reached the printer (its sheet couldn't be
    /// prepared, or the worker didn't start): stop the queue on it.
    pub fn fail_start(&mut self, reason: &str) -> Ended {
        self.end(
            Outcome::Failed {
                done: 0,
                total: 0,
                reason: reason.to_string(),
            },
            0.0,
            0.0,
            reason,
        )
    }

    /// "Restart this job": the stopped job prints again from the start.
    pub fn restart(&mut self) {
        let Some(st) = self.stop.take() else { return };
        if let Some(i) = self.index(st.job) {
            self.jobs[i].released = true;
            let j = self.jobs.remove(i);
            let first = usize::from(self.active.is_some());
            self.jobs.insert(first.min(self.jobs.len()), j);
        }
        self.armed = true;
    }

    /// "Skip to next": drop the stopped job (it is in the history) and go
    /// on with the next.
    pub fn skip(&mut self) -> Option<QueueJob> {
        let st = self.stop.take()?;
        let gone = self.index(st.job).map(|i| self.jobs.remove(i));
        self.armed = !self.jobs.is_empty();
        self.run_done = if self.armed { self.run_done + 1 } else { 0 };
        let active = self.active;
        if let Some(j) = self
            .jobs
            .iter_mut()
            .find(|j| !active.is_some_and(|a| a.id == j.info.id))
        {
            // The user chose to go on: this job doesn't wait again.
            j.released = true;
        }
        gone
    }

    /// Start (or resume) the queue: the next job may start. With pause
    /// before each job, this is the "Start" for the next one.
    pub fn start(&mut self) {
        if self.stop.is_some() {
            return;
        }
        self.armed = true;
        let active = self.active;
        if let Some(j) = self
            .jobs
            .iter_mut()
            .find(|j| !active.is_some_and(|a| a.id == j.info.id))
        {
            j.released = true;
        }
    }

    /// Pause queue: the running job finishes, nothing starts after it.
    pub fn pause(&mut self) {
        self.armed = false;
    }

    /// "I loaded a new roll".
    pub fn new_roll(&mut self) {
        self.film_left_m = self.film_roll_m;
    }

    pub fn set_film_left(&mut self, m: Option<f64>) {
        let m = m.filter(|v| v.is_finite() && *v > 0.0);
        self.film_left_m = m;
        if m.is_some() {
            self.film_roll_m = m;
        }
    }

    // ── history ──────────────────────────────────────────────────────

    /// Add an entry; returns the files ids of the entries pruned (oldest)
    /// to stay within [`HISTORY_MAX`].
    pub fn record(&mut self, e: HistoryEntry) -> Vec<JobId> {
        self.history.push(e);
        self.saved.unsaved = (self.saved.unsaved + 1).min(self.history.len());
        let over = self.history.len().saturating_sub(HISTORY_MAX);
        self.history
            .drain(..over)
            .map(|e| e.info.files_id())
            .collect()
    }

    pub fn history_entry(&self, id: JobId) -> Option<&HistoryEntry> {
        self.history.iter().find(|e| e.info.id == id)
    }

    /// Remove an entry; returns its files id.
    pub fn remove_history(&mut self, id: JobId) -> Option<JobId> {
        let i = self.history.iter().position(|e| e.info.id == id)?;
        let e = self.history.remove(i);
        self.saved.rewrite = true;
        self.saved.unsaved = self.saved.unsaved.min(self.history.len());
        Some(e.info.files_id())
    }

    /// Empty the history; returns the entries' files ids.
    pub fn clear_history(&mut self) -> Vec<JobId> {
        self.saved.rewrite = true;
        self.saved.unsaved = 0;
        self.history.drain(..).map(|e| e.info.files_id()).collect()
    }

    /// History entries matching `query` (name or a design's name), newest
    /// first.
    pub fn search(&self, query: &str) -> Vec<&HistoryEntry> {
        let q = query.trim().to_lowercase();
        self.history
            .iter()
            .rev()
            .filter(|e| {
                q.is_empty()
                    || e.info.name.to_lowercase().contains(&q)
                    || e.info.designs.iter().any(|d| d.to_lowercase().contains(&q))
            })
            .collect()
    }

    /// Totals of the entries that ended at or after `since` (ms).
    pub fn history_totals(&self, since: i64) -> Totals {
        let mut t = Totals::default();
        for e in self.history.iter().filter(|e| e.ended >= since) {
            t.add(&e.info.est, e.outcome.fraction());
        }
        t
    }

    // ── files ────────────────────────────────────────────────────────

    pub fn snapshot_path(dir: &Path, id: JobId) -> PathBuf {
        dir.join("jobs").join(format!("{id}.odtf"))
    }

    pub fn thumb_path(dir: &Path, id: JobId) -> PathBuf {
        dir.join("thumbs").join(format!("{id}.png"))
    }

    /// A sheet's files (by files id) are still needed: a queued job or a
    /// history entry uses them.
    fn referenced(&self, files: JobId) -> bool {
        self.jobs.iter().any(|j| j.info.files_id() == files)
            || self.history.iter().any(|e| e.info.files_id() == files)
    }

    /// Delete the files (by files id) nothing refers to any more.
    pub fn forget_files(&mut self, files: &[JobId]) {
        let Some(dir) = self.dir.clone() else { return };
        for &id in files {
            if !self.referenced(id) {
                self.write(Write::Remove(Self::snapshot_path(&dir, id)));
                self.write(Write::Remove(Self::thumb_path(&dir, id)));
            }
        }
    }

    /// Hand a write to the writer thread (started on first use; in tests
    /// the write runs here unless they ask for the thread).
    fn write(&mut self, w: Write) {
        if cfg!(test) && !QUEUE_WRITER_IN_TESTS.with(|c| c.get()) {
            if let Err(e) = w.run_noting(&self.unsaved) {
                self.ui_error(e);
            }
            return;
        }
        let unsaved = self.unsaved.clone();
        self.writer
            .get_or_insert_with(|| Writer::spawn(unsaved))
            .send(w);
    }

    /// Jobs whose sheet couldn't be saved since the last call.
    pub fn take_unsaved(&mut self) -> Vec<JobId> {
        std::mem::take(&mut *self.unsaved.lock().unwrap_or_else(|e| e.into_inner()))
    }

    fn ui_error(&mut self, e: String) {
        if let Some(w) = self.writer.as_mut() {
            w.failed.push(e);
        } else {
            let mut w = Writer::idle(self.unsaved.clone());
            w.failed.push(e);
            self.writer = Some(w);
        }
    }

    /// A write that failed since the last call (the newest), for the user.
    pub fn take_save_error(&mut self) -> Option<String> {
        let w = self.writer.as_mut()?;
        while let Ok(e) = w.errors.try_recv() {
            w.failed.push(e);
        }
        let last = w.failed.pop();
        w.failed.clear();
        last
    }

    /// Wait until every write handed over so far is on disk.
    pub fn flush(&self) {
        if let Some(w) = &self.writer {
            w.flush();
        }
    }

    /// Save the queue and the history: the queue's small JSON file, the
    /// history's new lines (on the writer thread).
    pub fn save(&mut self) {
        let Some(dir) = self.dir.clone() else { return };
        if let Ok(q) = serde_json::to_string_pretty(&self.queue_file()) {
            self.write(Write::File(dir.join(QUEUE_FILE), q.into_bytes()));
        }
        let path = dir.join(HISTORY_FILE);
        let s = &self.saved;
        if s.rewrite || s.lines + s.unsaved >= HISTORY_COMPACT_AT {
            let text = history_text(&self.history);
            self.saved = HistorySaved {
                lines: self.history.len() + 1,
                ..Default::default()
            };
            self.write(Write::File(path, text.into_bytes()));
            self.write(Write::Remove(dir.join(LEGACY_HISTORY_FILE)));
        } else if s.unsaved > 0 {
            let new = &self.history[self.history.len() - s.unsaved..];
            let mut text = String::new();
            if s.lines == 0 {
                text += &history_header();
            }
            for e in new {
                if let Ok(l) = serde_json::to_string(e) {
                    text += &l;
                    text.push('\n');
                }
            }
            self.saved.lines += new.len() + usize::from(s.lines == 0);
            self.saved.unsaved = 0;
            self.write(Write::Append(path, text.into_bytes()));
        }
    }

    fn queue_file(&self) -> QueueFile {
        QueueFile {
            version: FORMAT_VERSION,
            jobs: self.jobs.iter().map(|j| j.info.clone()).collect(),
            pause_each: self.pause_each,
            between: self.between,
            film_left_m: self.film_left_m,
            film_roll_m: self.film_roll_m,
            next_id: self.next_id,
        }
    }

    /// Write both files now, on this thread (the whole history).
    pub fn save_to(&self, dir: &Path) -> Result<(), String> {
        let qj = serde_json::to_string_pretty(&self.queue_file()).map_err(|e| e.to_string())?;
        project::write_atomic(&dir.join(QUEUE_FILE), qj.as_bytes())?;
        project::write_atomic(
            &dir.join(HISTORY_FILE),
            history_text(&self.history).as_bytes(),
        )
    }

    /// Load the saved queue and history from `dir` (missing files: empty;
    /// damaged or newer ones are recovered as far as they read, see
    /// [`crate::store`], with a warning for the app). Never armed: the user
    /// starts a loaded queue.
    pub fn load(dir: &Path) -> Queue {
        let (q, warnings) = Self::load_checked(dir);
        for w in warnings {
            crate::store::warn(w);
        }
        q
    }

    /// [`Queue::load`] and its warnings.
    pub fn load_checked(dir: &Path) -> (Queue, Vec<String>) {
        let mut q = Queue {
            dir: Some(dir.to_path_buf()),
            ..Default::default()
        };
        let mut warnings = Vec::new();
        let qf = crate::store::load_json::<QueueFile>(
            &dir.join(QUEUE_FILE),
            FORMAT_VERSION,
            "The print queue",
        );
        warnings.extend(qf.warning);
        {
            let f = qf.value;
            q.pause_each = f.pause_each;
            q.between = f.between;
            q.film_left_m = f.film_left_m;
            q.film_roll_m = f.film_roll_m;
            q.next_id = f.next_id.max(1);
            q.jobs = f
                .jobs
                .into_iter()
                .map(|info| QueueJob {
                    thumb: None,
                    info,
                    input: None,
                    released: false,
                    art: None,
                })
                .collect();
        }
        let h = load_history(dir);
        warnings.extend(h.warning);
        q.history = h.entries;
        q.saved.lines = h.lines;
        q.saved.rewrite = h.rewrite;
        let over = q.history.len().saturating_sub(HISTORY_MAX);
        q.history.drain(..over);
        let top = q
            .jobs
            .iter()
            .map(|j| j.info.id)
            .chain(q.history.iter().map(|e| e.info.id))
            .max()
            .unwrap_or(0);
        q.next_id = q.next_id.max(top + 1);
        q.read_thumbs();
        (q, warnings)
    }

    /// Read the thumbnails on a worker, queued jobs and newest history first.
    fn read_thumbs(&mut self) {
        let Some(dir) = self.dir.clone() else { return };
        let mut ids: Vec<JobId> = self
            .jobs
            .iter()
            .map(|j| j.info.files_id())
            .chain(self.history.iter().rev().map(|e| e.info.files_id()))
            .collect();
        let mut seen = std::collections::HashSet::new();
        ids.retain(|id| seen.insert(*id));
        if ids.is_empty() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("opendtf-queue-thumbs".into())
            .spawn(move || {
                for id in ids {
                    if let Some(px) = load_thumb(&Self::thumb_path(&dir, id))
                        && tx.send((id, px)).is_err()
                    {
                        return;
                    }
                }
            });
        if spawned.is_ok() {
            self.thumbs = Some(rx);
        }
    }

    /// Put the thumbnails read so far on their jobs. True when some landed.
    pub fn poll_thumbs(&mut self) -> bool {
        let Some(rx) = &self.thumbs else { return false };
        let mut got = Vec::new();
        let done = loop {
            match rx.try_recv() {
                Ok(t) => got.push(t),
                Err(mpsc::TryRecvError::Empty) => break false,
                Err(mpsc::TryRecvError::Disconnected) => break true,
            }
        };
        if done {
            self.thumbs = None;
        }
        for (id, px) in &got {
            for j in self.jobs.iter_mut().filter(|j| j.info.files_id() == *id) {
                j.thumb.get_or_insert_with(|| px.clone());
            }
            for e in self.history.iter_mut().filter(|e| e.info.files_id() == *id) {
                e.thumb.get_or_insert_with(|| px.clone());
            }
        }
        !got.is_empty()
    }
}

thread_local! {
    /// Tests: write through the writer thread, as the app does.
    pub static QUEUE_WRITER_IN_TESTS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// One write to the queue's folder.
pub enum Write {
    /// Replace a file (atomically).
    File(PathBuf, Vec<u8>),
    /// Add to the end of a file.
    Append(PathBuf, Vec<u8>),
    /// A queued sheet's files: its thumbnail and its snapshot (the PNG and
    /// JSON are encoded on the writer thread).
    Job {
        /// The job (its files id): a failure takes it off the queue.
        id: JobId,
        thumb: (PathBuf, RgbaImage),
        sheet: (PathBuf, Box<project::Unfinished>),
    },
    Remove(PathBuf),
    /// Answer once everything before it is written.
    Flush(mpsc::Sender<()>),
}

impl Write {
    /// The queued job whose sheet this writes.
    fn job(&self) -> Option<JobId> {
        match self {
            Write::Job { id, .. } => Some(*id),
            _ => None,
        }
    }

    /// [`Write::run`]; a job whose sheet couldn't be written goes on
    /// `unsaved`.
    fn run_noting(self, unsaved: &Mutex<Vec<JobId>>) -> Result<(), String> {
        let job = self.job();
        let r = self.run();
        if r.is_err()
            && let Some(id) = job
        {
            unsaved.lock().unwrap_or_else(|e| e.into_inner()).push(id);
        }
        r
    }

    fn run(self) -> Result<(), String> {
        match self {
            Write::File(p, b) => project::write_atomic(&p, &b),
            Write::Append(p, b) => {
                use std::io::Write as _;
                if let Some(d) = p.parent() {
                    std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
                }
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&p)
                    // On the disk before the next write counts on it.
                    .and_then(|mut f| f.write_all(&b).and_then(|()| f.sync_all()))
                    .map_err(|e| format!("Couldn't write {}: {e}", p.display()))
            }
            Write::Job {
                thumb: (tp, thumb),
                sheet: (sp, sheet),
                ..
            } => {
                if let Some(d) = tp.parent() {
                    std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
                }
                thumb
                    .save(&tp)
                    .map_err(|e| format!("Couldn't write {}: {e}", tp.display()))?;
                let f = sheet.finish()?;
                let t = serde_json::to_string(&f).map_err(|e| e.to_string())?;
                project::write_atomic(&sp, t.as_bytes())
            }
            Write::Remove(p) => match std::fs::remove_file(&p) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    Err(format!("Couldn't remove {}: {e}", p.display()))
                }
                _ => Ok(()),
            },
            Write::Flush(done) => {
                let _ = done.send(());
                Ok(())
            }
        }
    }
}

/// The queue's background writer: writes run in order, off the UI thread;
/// failures come back through `errors`.
pub struct Writer {
    tx: Option<mpsc::Sender<Write>>,
    errors: mpsc::Receiver<String>,
    /// Failures picked up but not yet reported.
    failed: Vec<String>,
    thread: Option<std::thread::JoinHandle<()>>,
    /// Jobs whose sheet couldn't be written (shared with the queue).
    unsaved: Arc<Mutex<Vec<JobId>>>,
}

impl Writer {
    fn spawn(unsaved: Arc<Mutex<Vec<JobId>>>) -> Writer {
        let (tx, rx) = mpsc::channel::<Write>();
        let (etx, errors) = mpsc::channel();
        let noted = unsaved.clone();
        let thread = std::thread::Builder::new()
            .name("opendtf-queue-writer".into())
            .spawn(move || {
                for w in rx {
                    if let Err(e) = w.run_noting(&noted) {
                        let _ = etx.send(e);
                    }
                }
            })
            .ok();
        Writer {
            tx: Some(tx),
            errors,
            failed: Vec::new(),
            thread,
            unsaved,
        }
    }

    /// A writer with no thread (tests write on their own thread).
    fn idle(unsaved: Arc<Mutex<Vec<JobId>>>) -> Writer {
        let (_, errors) = mpsc::channel();
        Writer {
            tx: None,
            errors,
            failed: Vec::new(),
            thread: None,
            unsaved,
        }
    }

    fn send(&mut self, w: Write) {
        let sent = match (&self.tx, &self.thread) {
            (Some(tx), Some(_)) => tx.send(w).map_err(|e| e.0),
            _ => Err(w),
        };
        // No thread (the system had none to give): write it here.
        if let Err(w) = sent
            && let Err(e) = w.run_noting(&self.unsaved)
        {
            self.failed.push(e);
        }
    }

    fn flush(&self) {
        let (done, wait) = mpsc::channel();
        if let (Some(tx), Some(_)) = (&self.tx, &self.thread)
            && tx.send(Write::Flush(done)).is_ok()
        {
            let _ = wait.recv();
        }
    }
}

impl Drop for Writer {
    /// Everything handed over is written before the app goes.
    fn drop(&mut self) {
        self.tx = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// The history file's first line.
fn history_header() -> String {
    format!("{{\"format\":\"opendtf-history\",\"version\":{FORMAT_VERSION}}}\n")
}

/// The whole history as the file holds it: a header, one entry per line.
fn history_text(h: &[HistoryEntry]) -> String {
    let mut t = history_header();
    for e in h {
        if let Ok(l) = serde_json::to_string(e) {
            t += &l;
            t.push('\n');
        }
    }
    t
}

/// The history as loaded, with what to tell the user.
struct LoadedHistory {
    entries: Vec<HistoryEntry>,
    lines: usize,
    /// Write the whole file at the next save (old format, damaged, newer).
    rewrite: bool,
    warning: Option<String>,
}

/// Read `history.jsonl` (or the old `history.json`). A good file is kept
/// as `history.jsonl.bak`. Lines that don't read are left out, the file is
/// kept as `.bad-<time>` and rewritten (a last line cut short by a crash
/// mid-append is only dropped). A file from a newer OpenDTF is kept as
/// `.from-v<N>` and its entries read as far as they go. Unreadable: the
/// last good copy.
fn load_history(dir: &Path) -> LoadedHistory {
    let path = dir.join(HISTORY_FILE);
    let what = "The print history";
    let t = match std::fs::read(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let legacy = crate::store::load_json::<HistoryFile>(
                &dir.join(LEGACY_HISTORY_FILE),
                FORMAT_VERSION,
                what,
            );
            return LoadedHistory {
                rewrite: !legacy.value.entries.is_empty(),
                entries: legacy.value.entries,
                lines: 0,
                warning: legacy.warning,
            };
        }
        Err(e) => {
            return LoadedHistory {
                entries: Vec::new(),
                lines: 0,
                rewrite: false,
                warning: Some(format!("{what} couldn't be read ({e}).")),
            }
            .or_bak(&path);
        }
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
    };
    let (entries, lines, bad, version) = parse_history_checked(&t);
    let mut h = LoadedHistory {
        entries,
        lines,
        rewrite: false,
        warning: None,
    };
    if version > FORMAT_VERSION as u64 {
        let kept = crate::store::keep_newer_copy(&path, version);
        h.rewrite = true;
        h.warning = Some(format!(
            "{what} was saved by a newer version of OpenDTF. This version loaded the entries \
             it understands.{}",
            crate::store::kept_note(kept.as_deref())
        ));
        return h;
    }
    if bad == 0 {
        let _ = std::fs::copy(&path, crate::store::bak_path(&path));
        return h;
    }
    let kept = crate::store::keep_bad_copy(&path);
    h.rewrite = true;
    if h.entries.is_empty() {
        return h.or_bak(&path);
    }
    h.warning = Some(format!(
        "{what} was damaged: {bad} entr{} couldn't be read and {} left out.{}",
        if bad == 1 { "y" } else { "ies" },
        if bad == 1 { "was" } else { "were" },
        crate::store::kept_note(kept.as_deref())
    ));
    h
}

impl LoadedHistory {
    /// Nothing readable: the last good copy, if there is one.
    fn or_bak(mut self, path: &Path) -> Self {
        let bak = std::fs::read_to_string(crate::store::bak_path(path)).ok();
        let (entries, ..) = bak
            .as_deref()
            .map(parse_history_checked)
            .unwrap_or_default();
        let from = if entries.is_empty() {
            "It starts empty."
        } else {
            "It was restored from the last good copy."
        };
        self.entries = entries;
        self.rewrite = true;
        let first = self
            .warning
            .take()
            .unwrap_or_else(|| "The print history was damaged.".into());
        self.warning = Some(format!("{first} {from}"));
        self
    }
}

/// The entries of a history file, its line count, the lines that don't
/// read (not counting a last line cut short by a crash mid-append) and the
/// header's format version.
fn parse_history_checked(t: &str) -> (Vec<HistoryEntry>, usize, usize, u64) {
    #[derive(Deserialize)]
    struct Header {
        format: String,
        version: u64,
    }
    let mut out = Vec::new();
    let (mut lines, mut bad, mut version) = (0, 0, 0);
    let all: Vec<&str> = t.lines().collect();
    let cut_short = !t.is_empty() && !t.ends_with('\n');
    for (i, l) in all.iter().enumerate() {
        lines += 1;
        if i == 0
            && let Ok(h) = serde_json::from_str::<Header>(l)
            && h.format == "opendtf-history"
        {
            version = h.version;
            continue;
        }
        if l.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<HistoryEntry>(l) {
            Ok(e) => out.push(e),
            Err(_) if cut_short && i + 1 == all.len() => {}
            Err(_) => bad += 1,
        }
    }
    (out, lines, bad, version)
}

/// What [`Queue::end`] did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ended {
    /// The queue stopped on this job (error or cancel).
    pub stopped: bool,
    /// The job left the queue.
    pub removed: Option<JobId>,
    /// That was the last job.
    pub finished: bool,
    /// The files ids of the history entries pruned.
    pub pruned: Vec<JobId>,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct QueueFile {
    version: u32,
    jobs: Vec<JobInfo>,
    pause_each: bool,
    between: Between,
    film_left_m: Option<f64>,
    film_roll_m: Option<f64>,
    next_id: JobId,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct HistoryFile {
    version: u32,
    entries: Vec<HistoryEntry>,
}

fn load_thumb(p: &Path) -> Option<Pixels> {
    let img = image::open(p).ok()?.to_rgba8();
    Some(Pixels::from_rgba(img.width(), img.height(), img.into_raw()))
}

fn pixels(img: RgbaImage) -> Pixels {
    Pixels::from_rgba(img.width(), img.height(), img.into_raw())
}

/// "9 min" / "45 s" / "1 h 05 min".
pub fn fmt_min(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    if s < 60 {
        format!("{s} s")
    } else if s < 3600 {
        format!("{} min", (s + 30) / 60)
    } else {
        let m = (s + 30) / 60;
        format!("{} h {:02} min", m / 60, m % 60)
    }
}

/// Local midnight (ms) of the day `ms` falls on, and of the Sunday that
/// starts its week.
pub fn day_start(ms: i64) -> i64 {
    let t = rune::LocalTime::at(ms);
    ms - (t.hour as i64 * 3600 + t.minute as i64 * 60 + t.second as i64) * 1000 - ms % 1000
}

pub fn week_start(ms: i64) -> i64 {
    let d = day_start(ms);
    let t = rune::LocalTime::at(d);
    let days = (d + t.offset as i64 * 1000).div_euclid(86_400_000);
    // 1970-01-01 was a Thursday: (days + 4) % 7 == 0 on a Sunday.
    let since_sunday = (days + 4).rem_euclid(7);
    day_start(d - since_sunday * 86_400_000 + 12 * 3_600_000)
}

/// "2:14 PM".
pub fn clock(ms: i64) -> String {
    let t = rune::LocalTime::at(ms);
    let (h, pm) = match t.hour {
        0 => (12, false),
        1..=11 => (t.hour, false),
        12 => (12, true),
        h => (h - 12, true),
    };
    format!("{h}:{:02} {}", t.minute, if pm { "PM" } else { "AM" })
}

/// "Today", "Yesterday", "Tuesday, Dec 15".
pub fn day_label(ms: i64, now: i64) -> String {
    let today = day_start(now);
    let day = day_start(ms);
    if day >= today {
        return "Today".into();
    }
    if day >= day_start(today - 12 * 3_600_000) {
        return "Yesterday".into();
    }
    let t = rune::LocalTime::at(ms);
    let days = (day + t.offset as i64 * 1000).div_euclid(86_400_000);
    const WEEKDAYS: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    format!(
        "{}, {} {}",
        WEEKDAYS[(days + 4).rem_euclid(7) as usize],
        MONTHS[(t.month as usize).clamp(1, 12) - 1],
        t.day
    )
}

/// A small picture of the whole sheet: the roll's width is [`THUMB_W`] px.
pub fn sheet_thumb(s: &State) -> RgbaImage {
    let len = s.length_mm().max(1.0);
    let scale = THUMB_W as f32 / s.roll_mm.max(1.0);
    let h = ((len * scale).round() as u32).clamp(8, THUMB_MAX_H);
    let scale_y = h as f32 / len;
    let mut img = RgbaImage::from_pixel(THUMB_W, h, image::Rgba([42, 45, 52, 255]));
    for it in &s.items {
        let w = ((it.w_mm * scale).round() as u32).max(1);
        let ih = ((it.h_mm() * scale_y).round() as u32).max(1);
        // From the display-size artwork (edits applied), not the full
        // resolution image: a few hundred thousand pixels, not millions.
        let small = it
            .art
            .with_rgba(|aw, ah, px| {
                image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(aw, ah, px)
                    .filter(|_| aw > 0 && ah > 0 && !it.live_stale())
                    .map(|v| image::imageops::thumbnail(&v, w, ih))
            })
            .flatten()
            .unwrap_or_else(|| image::imageops::thumbnail(&*it.image, w, ih));
        image::imageops::overlay(
            &mut img,
            &small,
            (it.x_mm * scale).round() as i64,
            (it.y_mm * scale_y).round() as i64,
        );
    }
    img
}

// ── the app side ───────────────────────────────────────────────────────

impl State {
    /// The sheet as a queued job: frozen print input, settings, estimate,
    /// thumbnail. Saves its snapshot file (and thumbnail) when the queue
    /// has a folder.
    pub fn snapshot_job(&mut self) -> QueueJob {
        let id = self.jobs.new_id();
        let input = JobInput {
            sheet: self.sheet_jobs(),
            roll_mm: self.roll_mm,
            mirror: self.print.mirror,
            margin_mm: self.print.margin_mm,
            weave: self.job_weave(),
        };
        let e = self.sheet_estimate();
        let mut est = Est {
            ink_ml: e.ink_total_ml(),
            film_mm: e.film_mm,
            secs: e.secs,
            cost: e.cost(&self.prices).total,
            passes: e.passes,
        };
        // The queue's own cut or gap, not the sheet's.
        let (cut, gap) = self.between_jobs(self.print.auto_cut);
        if cut && !self.print.auto_cut {
            est.film_mm += opendtf_usb::cutter::CUT_NET_MM;
            est.secs += opendtf_usb::cutter::CUT_SECS;
        }
        est.film_mm += gap;
        let name = self.job_name();
        let info = JobInfo {
            id,
            name,
            added: now_ms(),
            width_mm: self.roll_mm,
            length_mm: self.length_mm(),
            designs: self.items.iter().map(|i| i.name.clone()).collect(),
            print: self.print,
            est,
            files: None,
            printer: self.sheet_printer.clone(),
        };
        let thumb = sheet_thumb(self);
        if let Some(dir) = self.jobs.dir.clone() {
            // PNG-encoding the thumbnail and any embedded image, the JSON
            // and the disk: all on the writer thread.
            let sheet = self.project_file_later(None, project::Embed::Needed);
            self.jobs.write(Write::Job {
                id,
                thumb: (Queue::thumb_path(&dir, id), thumb.clone()),
                sheet: (Queue::snapshot_path(&dir, id), Box::new(sheet)),
            });
        }
        // Another printer: no film or passes; its artwork as it sits.
        let desktop = self.sheet_printer.is_some();
        let mut info = info;
        if desktop {
            info.est = Est {
                cost: info.est.cost,
                ..Est::default()
            };
        }
        QueueJob {
            info,
            input: Some(Arc::new(input)),
            thumb: Some(pixels(thumb)),
            released: false,
            art: desktop.then(|| self.system_print_artwork()).flatten(),
        }
    }

    /// The name a new job gets: the project's, else its first design's.
    fn job_name(&self) -> String {
        if self.project.path.is_some() {
            return self.project_name();
        }
        let first = self
            .items
            .first()
            .map(|i| {
                Path::new(&i.name)
                    .file_stem()
                    .map_or(i.name.clone(), |s| s.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| "Sheet".into());
        match self.items.len() {
            0 | 1 => first,
            n => format!("{first} + {} more", n - 1),
        }
    }

    /// The cut and the gap after a queued job: the queue's setting, or the
    /// sheet's own automatic cut.
    pub fn between_jobs(&self, sheet_cut: bool) -> (bool, f64) {
        // Never on a printer whose cutter OpenDTF doesn't drive.
        let cut =
            (sheet_cut || self.jobs.between == Between::Cut) && self.printer_model().has_cutter();
        (cut, if cut { 0.0 } else { GAP_MM })
    }

    /// Share of the active job printed so far.
    pub fn active_done(&self) -> f64 {
        self.print_flow
            .printing()
            .filter(|_| self.jobs.active.is_some_and(|a| a.printing))
            .map_or(0.0, |p| p.done as f64 / p.total.max(1) as f64)
    }

    /// The printer can take the queue's next job: nothing runs or is asked,
    /// no start-up, no dialog (maintenance, jog, settings, print), no
    /// driver switch, the printer is ready.
    pub fn printer_free_for_queue(&self) -> bool {
        self.idle()
            && self.jobs.active.is_none()
            && self.print_now.is_none()
            && self.printer_ready_for_queue()
    }

    /// The printer may take a queued job now (also checked again right
    /// before a prepared job starts).
    pub fn printer_ready_for_queue(&self) -> bool {
        self.printer_tools()
            && !device::starting()
            && self.link == device::Link::Ready
            && !self.modal_open()
            && !self.device.lock().map_or(true, |d| d.hands_off)
    }

    /// Print sheet ▾ → Add to queue (⇧⌘P).
    pub fn add_to_queue(&mut self) {
        self.jobs.ui.add_menu = false;
        if self.items.is_empty() {
            return;
        }
        // The M1630's checks; other printers check their own page.
        if self.sheet_printer.is_none() {
            if self.refuse_printer_off() {
                return;
            }
            if let Some(msg) = self.fit_problem() {
                self.message = Some(msg);
                return;
            }
        }
        let job = self.snapshot_job();
        let id = job.info.id;
        let name = job.info.name.clone();
        let n = self.jobs.push(job);
        let total = self.jobs.jobs.len();
        let note = if self.jobs.armed || self.jobs.active.is_some() {
            let wait = self.jobs.secs_before(id, self.active_done());
            if self.jobs.active.is_some() || wait > 0.0 {
                format!(
                    "“{name}” added to the queue: job {n} of {total}, starts in ≈ {}.",
                    fmt_min(wait)
                )
            } else {
                format!("“{name}” added to the queue: job {n} of {total}.")
            }
        } else {
            format!("“{name}” added to the queue: job {n} of {total}. Start the queue to print.")
        };
        self.toast(note);
        self.jobs.save();
    }

    /// "Add copies of this sheet to the queue…": `n` jobs of the same sheet.
    pub fn add_copies_to_queue(&mut self, n: usize) {
        self.jobs.ui.copies_open = false;
        let n = n.clamp(1, 99);
        if self.items.is_empty() {
            return;
        }
        let first = self.snapshot_job();
        let base = first.info.name.clone();
        let mut jobs = vec![first];
        for _ in 1..n {
            let mut j = jobs[0].clone();
            j.info.id = self.jobs.new_id();
            // One snapshot and thumbnail for all the copies.
            j.info.files = Some(jobs[0].info.files_id());
            jobs.push(j);
        }
        if n > 1 {
            for (i, j) in jobs.iter_mut().enumerate() {
                j.info.name = format!("{base} ({} of {n})", i + 1);
            }
        }
        for j in jobs {
            self.jobs.push(j);
        }
        let total = self.jobs.jobs.len();
        self.toast(format!(
            "{n} {} of “{base}” added to the queue: {total} {} in all.",
            if n == 1 { "copy" } else { "copies" },
            if total == 1 { "job" } else { "jobs" }
        ));
        self.jobs.save();
    }

    pub fn toast(&mut self, t: String) {
        self.jobs.ui.toast = Some((t, Instant::now()));
    }

    /// Jobs whose sheet couldn't be saved leave the queue (one that is
    /// already printing finishes): a restart would lose them. Says which.
    fn drop_unsaved_jobs(&mut self) -> bool {
        let ids = self.jobs.take_unsaved();
        if ids.is_empty() {
            return false;
        }
        let mut gone = Vec::new();
        for id in ids {
            // Copies share one snapshot: all of them go.
            let hit: Vec<JobId> = self
                .jobs
                .jobs
                .iter()
                .filter(|j| j.info.files_id() == id && !self.jobs.is_active(j.info.id))
                .map(|j| j.info.id)
                .collect();
            for j in hit {
                if let Some(j) = self.jobs.remove(j) {
                    gone.push(j.info.name);
                }
            }
        }
        if gone.is_empty() {
            return false;
        }
        self.message = Some(format!(
            "Not queued: the sheet of “{}” couldn't be saved. Free some disk space or check the \
             settings folder's permissions, then add it again.",
            gone.join("”, “")
        ));
        self.jobs.save();
        true
    }

    /// The queue's next step, called from the poll: start the next job when
    /// it may. True when the UI should redraw; `retry` asks to be polled
    /// again soon (the print worker is still letting go of the printer).
    pub fn pump_queue(&mut self) -> (bool, bool) {
        let mut changed = self.jobs.poll_thumbs();
        if let Some(e) = self.jobs.take_save_error() {
            self.message = Some(format!("Couldn't save the queue: {e}"));
            changed = true;
        }
        changed |= self.drop_unsaved_jobs();
        // A prepared job waits while the printer isn't ready; if the queue
        // was paused meanwhile, it goes back to waiting in the list.
        if let Some(a) = self.jobs.active
            && !a.printing
            && self.jobs.ready_prep.is_some()
            && !self.jobs.armed
            && !a.print_now
        {
            self.jobs.ready_prep = None;
            self.jobs.active = None;
            changed = true;
        }
        // Checked again right before a job goes to the printer: it may have
        // gone busy or away while the job was prepared (a dialog, a driver
        // switch, unplugged).
        let ready = self.printer_ready_for_queue() && !print::busy();
        let pending = match self.jobs.ready_prep.take() {
            Some(p) if ready => Some(Ok(p)),
            Some(p) => {
                self.jobs.ready_prep = Some(p);
                None
            }
            None => self.queue_prep.take(),
        };
        // A job being prepared: pick up its plan.
        if let Some(r) = pending
            && let Some(a) = self.jobs.active
            && !a.printing
        {
            changed = true;
            match r {
                Ok(prep) if prep.plan.printable() && !ready => {
                    self.jobs.ready_prep = Some(prep);
                    return (changed, false);
                }
                Ok(prep) if prep.plan.printable() => {
                    if let Some(i) = self.jobs.index(a.id) {
                        let e = crate::cost::Estimate::from_plan(&prep.plan, self.roll_mm);
                        let est = &mut self.jobs.jobs[i].info.est;
                        est.ink_ml = e.ink_total_ml();
                        est.film_mm = e.film_mm;
                        est.secs = e.secs;
                        est.passes = e.passes;
                        est.cost = e.cost(&self.prices).total;
                    }
                    match self.start_prepared(prep) {
                        Ok(()) => {
                            if let Some(a) = self.jobs.active.as_mut() {
                                a.printing = true;
                            }
                        }
                        Err(e) => {
                            let e = print::explain(&e);
                            let ended = self.jobs.fail_start(&e);
                            self.after_end(&ended);
                        }
                    }
                }
                Ok(prep) => {
                    let e = prep.plan.blocker.unwrap_or_default();
                    let ended = self.jobs.fail_start(&e);
                    self.after_end(&ended);
                }
                Err(e) => {
                    let ended = self.jobs.fail_start(&e);
                    self.after_end(&ended);
                }
            }
            self.jobs.save();
        }
        let free = match self.jobs.next_job().map(|j| j.info.printer.clone()) {
            Some(Some(p)) => self.desktop_free_for_queue(&p),
            _ => self.printer_free_for_queue(),
        };
        match self.jobs.next(free) {
            Next::Start(id) => {
                self.start_queue_job(id);
                changed = true;
            }
            Next::Nothing => {
                let wants = self.jobs.armed
                    && self.jobs.stop.is_none()
                    && self.jobs.active.is_none()
                    && self.jobs.next_job().is_some();
                return (changed, wants && print::busy());
            }
            Next::Wait(_) => {}
        }
        (changed, false)
    }

    /// Compose and weave job `id` on a worker; it starts when ready.
    fn start_queue_job(&mut self, id: JobId) {
        let Some(job) = self.jobs.job(id).cloned() else {
            return;
        };
        if let Some(p) = job.info.printer.clone() {
            self.start_desktop_job(id, &p, job.art.clone());
            return;
        }
        let input = match job.input.clone() {
            Some(i) => Ok(i),
            None => self.input_from_snapshot(id).map(Arc::new),
        };
        self.jobs.begin(id, false);
        let input = match input {
            Ok(i) => i,
            Err(e) => {
                let ended = self.jobs.fail_start(&e);
                self.after_end(&ended);
                self.jobs.save();
                return;
            }
        };
        if let Some(i) = self.jobs.index(id) {
            self.jobs.jobs[i].input = Some(input.clone());
        }
        self.banner = None;
        let (cut, gap) = self.between_jobs(job.info.print.auto_cut);
        self.queue_prep.request(
            ((*input).clone(), cut, gap),
            |(input, cut, gap): (JobInput, bool, f64)| input.prepare(cut, gap),
        );
    }

    /// The queue may send to printer `key` (not the M1630) now: nothing
    /// else prints or is asked, no dialog, the printer is added and can be
    /// reached.
    pub fn desktop_free_for_queue(&self, key: &str) -> bool {
        let reachable = match key.strip_prefix(crate::escp_ui::SHEET_PREFIX) {
            Some(id) => {
                self.escp_printer(id).is_some()
                    && !self.escp_status(id).state.unreachable()
                    && !self.escp.sending
            }
            None => self.sys_printers().iter().any(|p| p.name == key) && !self.sys.sending,
        };
        reachable
            && self.idle()
            && self.jobs.active.is_none()
            && self.print_now.is_none()
            && !self.modal_open()
    }

    /// Start a queued job on a printer other than the M1630: plan its page
    /// and send it (an Epson) or hand it to the computer's printing.
    fn start_desktop_job(
        &mut self,
        id: JobId,
        key: &str,
        art: Option<crate::export::SheetArtwork>,
    ) {
        self.jobs.begin(id, false);
        let art = match art {
            Some(a) => Ok(a),
            None => self.art_from_snapshot(id),
        };
        let art = match art {
            Ok(a) => a,
            Err(e) => {
                let ended = self.jobs.fail_start(&e);
                self.after_end(&ended);
                self.jobs.save();
                return;
            }
        };
        if let Some(a) = self.jobs.active.as_mut() {
            a.printing = true;
        }
        self.banner = None;
        let r = match key.strip_prefix(crate::escp_ui::SHEET_PREFIX) {
            Some(pid) => self.escp_queue_send(pid, art),
            None => self.sys_queue_send(key, art),
        };
        if let Err(e) = r {
            self.queue_desktop_ended(Err(e));
        }
    }

    /// A desktop job's artwork from its snapshot file.
    fn art_from_snapshot(&self, id: JobId) -> Result<crate::export::SheetArtwork, String> {
        let dir = self
            .jobs
            .dir
            .clone()
            .ok_or_else(|| "This job's sheet wasn't saved.".to_string())?;
        let files = self.jobs.job(id).map_or(id, |j| j.info.files_id());
        self.jobs.flush();
        let f = project::read(&Queue::snapshot_path(&dir, files))?;
        let t = project::scratch_state(f)?;
        t.system_print_artwork()
            .ok_or_else(|| "This job's sheet is empty.".to_string())
    }

    /// A queued job on another printer ended: sent (or handed to the
    /// computer), stopped, or failed. Stopped and failed stop the queue.
    pub(crate) fn queue_desktop_ended(&mut self, r: Result<(String, bool), String>) {
        let Some(a) = self.jobs.active else {
            match r {
                Ok((m, _)) => self.message = Some(m),
                Err(e) => {
                    self.banner_title = "Printing didn't start".into();
                    self.banner = Some(e);
                }
            }
            return;
        };
        let secs = ((now_ms() - a.started) as f64 / 1000.0).max(0.0);
        let (outcome, reason) = match &r {
            Ok((_, false)) => (Outcome::Printed, String::new()),
            Ok((_, true)) => (
                Outcome::Canceled { done: 0, total: 1 },
                "You stopped the job: the page was ended and ejects. Nothing else in the \
                 queue will start until you choose."
                    .to_string(),
            ),
            Err(e) => (
                Outcome::Failed {
                    done: 0,
                    total: 1,
                    reason: e.clone(),
                },
                format!("{e} Nothing else in the queue will start until you choose."),
            ),
        };
        if let Ok((m, _)) = &r {
            self.message = Some(m.clone());
        }
        let ended = self.jobs.end(outcome, secs, 0.0, &reason);
        self.after_end(&ended);
        self.jobs.save();
    }

    /// The print input of a job loaded from disk, from its snapshot file.
    pub fn input_from_snapshot(&self, id: JobId) -> Result<JobInput, String> {
        let dir = self
            .jobs
            .dir
            .clone()
            .ok_or_else(|| "This job's sheet wasn't saved.".to_string())?;
        let files = self
            .jobs
            .job(id)
            .map(|j| j.info.files_id())
            .or_else(|| self.jobs.history_entry(id).map(|e| e.info.files_id()))
            .unwrap_or(id);
        self.jobs.flush();
        let f = project::read(&Queue::snapshot_path(&dir, files))?;
        let t = project::scratch_state(f)?;
        Ok(JobInput {
            sheet: t.sheet_jobs(),
            // This printer's printable width for that sheet's film and start.
            // The printer's print start (not the one the snapshot stored).
            roll_mm: self.usable_with(
                t.film_mm(),
                self.prefs.prefs.margin_mm,
                t.sheet_printer.is_some(),
            ),
            mirror: t.print.mirror,
            margin_mm: self.prefs.prefs.margin_mm,
            weave: self.weave_for(&t.print),
        })
    }

    /// A sheet job confirmed in the Print dialog: it becomes the queue's
    /// active job (first in the list), so it shows in the panel and its
    /// end is recorded.
    pub fn queue_print_now_started(&mut self) {
        let Some(job) = self.print_now.take() else {
            return;
        };
        let id = job.info.id;
        self.jobs.jobs.insert(0, job);
        self.jobs.begin(id, true);
        if self.jobs.jobs.len() == 1 {
            // Jobs added while this prints follow it.
            self.jobs.armed = true;
        }
        self.jobs.save();
    }

    /// A sheet job ended on the print worker. Returns true when the queue
    /// stopped on it (its banner shows the reason; no other banner).
    pub fn queue_job_ended(
        &mut self,
        plan: &print::Plan,
        now: &print::Progress,
        done: &Result<f64, String>,
    ) -> bool {
        let Some(a) = self.jobs.active else {
            return false;
        };
        let secs = ((now_ms() - a.started) as f64 / 1000.0).max(0.0);
        let (outcome, reason) = match done {
            Ok(_) => (Outcome::Printed, String::new()),
            Err(e) if e == print::CANCELED => (
                Outcome::Canceled {
                    done: now.done,
                    total: now.total,
                },
                "You stopped the job. The head is parked and capped. Nothing else in the queue \
                 will start until you choose."
                    .to_string(),
            ),
            Err(e) => (
                Outcome::Failed {
                    done: now.done,
                    total: now.total,
                    reason: e.clone(),
                },
                format!(
                    "{} Nothing else in the queue will start until you choose.",
                    print::explain(e)
                ),
            ),
        };
        if let Some(i) = self.jobs.index(a.id) {
            let e = crate::cost::Estimate::from_plan(plan, self.roll_mm);
            let est = &mut self.jobs.jobs[i].info.est;
            est.ink_ml = e.ink_total_ml();
            est.film_mm = e.film_mm;
            est.passes = e.passes;
            est.cost = e.cost(&self.prices).total;
        }
        let ended = self.jobs.end(outcome, secs, plan.film_mm, &reason);
        self.after_end(&ended);
        self.jobs.save();
        ended.stopped
    }

    fn after_end(&mut self, ended: &Ended) {
        self.jobs.forget_files(&ended.pruned);
        if ended.finished && self.jobs.history.len() > 1 {
            self.message = Some("Queue finished.".into());
        }
    }

    /// Safety banner → "Restart this job".
    pub fn queue_restart(&mut self) {
        self.jobs.restart();
        self.jobs.save();
    }

    /// Safety banner → "Skip to next".
    pub fn queue_skip(&mut self) {
        self.jobs.skip();
        self.jobs.save();
    }

    /// Footer: Start / Pause / Resume queue.
    pub fn queue_toggle(&mut self) {
        if self.jobs.armed {
            self.jobs.pause();
            self.message = Some(if self.jobs.active.is_some() {
                "Queue paused: the job printing now finishes, nothing starts after it.".into()
            } else {
                "Queue paused.".into()
            });
        } else {
            self.jobs.start();
        }
        self.jobs.save();
    }

    /// Hold before a job → "Start job".
    pub fn queue_release_next(&mut self) {
        self.jobs.start();
    }

    pub fn queue_remove(&mut self, id: JobId) {
        if let Some(j) = self.jobs.remove(id) {
            self.jobs.forget_files(&[j.info.files_id()]);
            self.jobs.save();
        }
    }

    pub fn queue_clear(&mut self) {
        self.jobs.ui.confirm = None;
        let gone: Vec<JobId> = self
            .jobs
            .clear_waiting()
            .iter()
            .map(|j| j.info.files_id())
            .collect();
        self.jobs.forget_files(&gone);
        self.jobs.save();
    }

    pub fn queue_new_roll(&mut self) {
        self.jobs.new_roll();
        self.jobs.ui.film_field.set_value(self.jobs.film_left_m);
        self.jobs.save();
    }

    pub fn queue_set_film(&mut self, m: Option<f64>) {
        self.jobs.set_film_left(m);
        self.jobs.save();
    }

    /// History → Reprint: a new job of the same sheet, at the end.
    pub fn reprint(&mut self, id: JobId) {
        let Some(e) = self.jobs.history_entry(id).cloned() else {
            return;
        };
        let new = self.jobs.new_id();
        let mut info = e.info.clone();
        // The history's sheet files serve the reprint too.
        info.files = Some(e.info.files_id());
        info.id = new;
        info.added = now_ms();
        let name = info.name.clone();
        let n = self.jobs.push(QueueJob {
            info,
            input: e.input.clone(),
            thumb: e.thumb.clone(),
            released: false,
            art: None,
        });
        self.toast(format!(
            "“{name}” added to the queue: job {n} of {}.",
            self.jobs.jobs.len()
        ));
        self.jobs.save();
    }

    /// History → Open: the job's sheet becomes the current sheet (asks
    /// about unsaved changes first).
    pub fn open_history(&mut self, id: JobId, tx: &mut rune::Tx) {
        project::guard(self, tx, project::After::OpenJob(id));
    }

    /// Load a history entry's snapshot as an untitled sheet.
    pub fn open_history_now(&mut self, id: JobId) {
        let Some(dir) = self.jobs.dir.clone() else {
            self.message = Some("This job's sheet wasn't saved.".into());
            return;
        };
        let (name, files) = self
            .jobs
            .history_entry(id)
            .map(|e| (e.info.name.clone(), e.info.files_id()))
            .unwrap_or((String::new(), id));
        self.jobs.flush();
        match project::read(&Queue::snapshot_path(&dir, files)) {
            Ok(f) => {
                self.load_project(f, None);
                self.project.path = None;
                self.project.mark_saved(self.fingerprint());
                let missing = self.project.relink.len();
                self.message = Some(if missing == 0 {
                    format!("Opened “{name}” from the history.")
                } else {
                    format!("Opened “{name}”: {missing} image(s) missing.")
                });
            }
            Err(e) => self.message = Some(e),
        }
    }

    pub fn remove_history(&mut self, id: JobId) {
        if let Some(files) = self.jobs.remove_history(id) {
            self.jobs.forget_files(&[files]);
            self.jobs.save();
        }
    }

    pub fn clear_history(&mut self) {
        self.jobs.ui.confirm = None;
        let ids = self.jobs.clear_history();
        self.jobs.forget_files(&ids);
        self.jobs.save();
    }

    /// Drop the toast once it has been up long enough; ask to be woken
    /// then.
    pub fn tick_toast(&mut self, tx: &mut rune::Tx) -> bool {
        if let Some((_, at)) = &self.jobs.ui.toast {
            let age = at.elapsed();
            if age >= TOAST_FOR {
                self.jobs.ui.toast = None;
                return true;
            }
            tx.wake_after(TOAST_FOR - age);
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Item;

    fn info(id: JobId, film_mm: f64, secs: f64) -> JobInfo {
        JobInfo {
            id,
            name: format!("job {id}"),
            est: Est {
                film_mm,
                secs,
                ink_ml: 1.0,
                cost: 0.5,
                passes: 10,
            },
            ..Default::default()
        }
    }

    fn job(id: JobId, film_mm: f64, secs: f64) -> QueueJob {
        QueueJob {
            info: info(id, film_mm, secs),
            input: None,
            thumb: None,
            released: false,
            art: None,
        }
    }

    fn queue(n: u64) -> Queue {
        let mut q = Queue::default();
        for _ in 0..n {
            let id = q.new_id();
            q.push(job(id, 500.0, 300.0));
        }
        q
    }

    fn ids(q: &Queue) -> Vec<JobId> {
        q.jobs.iter().map(|j| j.info.id).collect()
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "opendtf-queue-{tag}-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn jobs_reorder_and_remove_but_the_printing_job_stays_first() {
        let mut q = queue(4);
        assert!(q.move_to(4, 0));
        assert_eq!(ids(&q), [4, 1, 2, 3]);
        assert!(q.move_to(4, 9), "clamped to the end");
        assert_eq!(ids(&q), [1, 2, 3, 4]);
        q.begin(1, false);
        assert!(!q.move_to(3, 0) || ids(&q)[0] == 1);
        assert_eq!(ids(&q)[0], 1, "nothing goes before the active job");
        assert!(!q.move_to(1, 2), "the active job doesn't move");
        assert!(q.remove(1).is_none(), "the active job can't be removed");
        assert_eq!(q.remove(3).map(|j| j.info.id), Some(3));
        assert_eq!(ids(&q), [1, 2, 4]);
        let gone = q.clear_waiting();
        assert_eq!(gone.len(), 2);
        assert_eq!(ids(&q), [1]);
    }

    #[test]
    fn totals_and_time_left() {
        let mut q = queue(3);
        let t = q.totals();
        assert_eq!(t.jobs, 3);
        assert!((t.film_mm - 1500.0).abs() < 1e-9);
        assert!((t.ink_ml - 3.0).abs() < 1e-9);
        assert!((t.cost - 1.5).abs() < 1e-9);
        assert!((q.secs_left(0.0) - 900.0).abs() < 1e-9);
        q.begin(1, false);
        assert!((q.secs_left(0.5) - 750.0).abs() < 1e-9);
        assert!((q.secs_before(3, 0.5) - 450.0).abs() < 1e-9);
    }

    #[test]
    fn the_queue_pauses_before_a_job_that_wont_fit_on_the_film_left() {
        let mut q = queue(3);
        q.set_film_left(Some(1.2));
        // 0.5 + 0.5 fit, the third crosses 1.2 m.
        assert_eq!(q.film_short().map(|s| s.0), Some(3));
        q.armed = true;
        assert_eq!(q.next(true), Next::Start(1));
        q.begin(1, false);
        q.end(Outcome::Printed, 300.0, 500.0, "");
        assert!((q.film_left_m.unwrap() - 0.7).abs() < 1e-9);
        q.begin(2, false);
        q.end(Outcome::Printed, 300.0, 500.0, "");
        // 0.2 m left, the job needs 0.5 m: wait before it.
        assert!(matches!(
            q.next(true),
            Next::Wait(Hold::FilmLow { job: 3, .. })
        ));
        assert!(q.armed, "a hold is not a stop");
        q.new_roll();
        assert_eq!(q.film_left_m, Some(1.2));
        assert_eq!(q.next(true), Next::Start(3));
    }

    #[test]
    fn an_error_or_a_cancel_stops_the_queue_and_nothing_starts_after_it() {
        for outcome in [
            Outcome::Canceled { done: 3, total: 9 },
            Outcome::Failed {
                done: 4,
                total: 9,
                reason: "usb".into(),
            },
        ] {
            let mut q = queue(3);
            q.armed = true;
            assert_eq!(q.next(true), Next::Start(1));
            q.begin(1, false);
            let e = q.end(outcome.clone(), 30.0, 500.0, "why");
            assert!(e.stopped);
            assert!(!q.armed);
            assert_eq!(q.stop.as_ref().map(|s| s.job), Some(1));
            // Never auto-starts the next, however often it is asked.
            for _ in 0..3 {
                assert_eq!(q.next(true), Next::Nothing);
            }
            // Arming it alone doesn't get past the stop.
            q.start();
            assert_eq!(q.next(true), Next::Nothing);
            assert_eq!(q.history.last().map(|h| h.outcome.clone()), Some(outcome));
            // Restart: the same job again, first.
            q.restart();
            assert_eq!(q.next(true), Next::Start(1));
            q.begin(1, false);
            q.end(Outcome::Canceled { done: 1, total: 9 }, 1.0, 500.0, "");
            // Skip: the stopped job leaves, the next one starts.
            q.skip();
            assert_eq!(ids(&q), [2, 3]);
            assert_eq!(q.next(true), Next::Start(2));
        }
    }

    #[test]
    fn pause_queue_lets_the_job_finish_and_starts_nothing_after_it() {
        let mut q = queue(2);
        q.armed = true;
        q.begin(1, false);
        q.pause();
        q.end(Outcome::Printed, 300.0, 500.0, "");
        assert_eq!(ids(&q), [2]);
        assert_eq!(q.next(true), Next::Nothing);
        q.start();
        assert_eq!(q.next(true), Next::Start(2));
    }

    #[test]
    fn pause_before_each_job_waits_for_the_user_every_time() {
        let mut q = queue(3);
        q.pause_each = true;
        q.start(); // "Start queue" releases the first job.
        assert_eq!(q.next(true), Next::Start(1));
        q.begin(1, false);
        q.end(Outcome::Printed, 300.0, 500.0, "");
        assert_eq!(q.next(true), Next::Wait(Hold::BeforeJob(2)));
        assert_eq!(
            q.next(true),
            Next::Wait(Hold::BeforeJob(2)),
            "still waiting"
        );
        q.start();
        assert_eq!(q.next(true), Next::Start(2));
        assert_eq!(q.next(false), Next::Nothing, "the printer is busy");
    }

    #[test]
    fn history_is_capped_and_round_trips_through_its_files() {
        let mut q = Queue::default();
        for _ in 0..HISTORY_MAX + 3 {
            let id = q.new_id();
            q.record(HistoryEntry {
                info: info(id, 100.0, 60.0),
                ended: now_ms(),
                secs: 60.0,
                outcome: Outcome::Printed,
                thumb: None,
                input: None,
            });
        }
        assert_eq!(q.history.len(), HISTORY_MAX);
        assert_eq!(q.history[0].info.id, 4, "the oldest went first");
        let dir = temp_dir("history");
        q.push(job(9_999, 10.0, 5.0));
        q.pause_each = true;
        q.between = Between::Gap;
        q.set_film_left(Some(42.0));
        q.armed = true;
        q.save_to(&dir).unwrap();
        let back = Queue::load(&dir);
        assert_eq!(back.history, q.history);
        assert_eq!(ids(&back), [9_999]);
        assert!(back.pause_each);
        assert_eq!(back.between, Between::Gap);
        assert_eq!(back.film_left_m, Some(42.0));
        assert!(!back.armed, "a loaded queue waits for the user");
        assert!(back.next_id > 9_999);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn test_state(tag: &str) -> (State, PathBuf) {
        let dir = temp_dir(tag);
        let mut s = State::default();
        s.jobs.dir = Some(dir.clone());
        let img = RgbaImage::from_fn(120, 80, |x, y| {
            image::Rgba([(x * 2) as u8, (y * 3) as u8, 90, 255])
        });
        let mut it = Item::new("badge.png", img, 40.0);
        it.x_mm = 5.0;
        it.y_mm = 5.0;
        s.items.push(it);
        crate::scenes::render_all_now(&mut s);
        (s, dir)
    }

    #[test]
    fn a_queued_job_is_a_snapshot_later_edits_dont_change_it() {
        let (mut s, dir) = test_state("snapshot");
        s.add_to_queue();
        let job = s.jobs.jobs[0].clone();
        let input = job.input.clone().unwrap();
        let before = (input.sheet[0].0.x_mm, input.sheet[0].0.w_mm, input.mirror);
        let image = input.sheet[0].0.image.clone();
        // Edit the sheet: move, resize, print settings, a new item.
        s.items[0].x_mm = 60.0;
        s.items[0].w_mm = 80.0;
        s.set_print(|p| p.mirror = false);
        s.items[0].edits.flip_h = true;
        s.items.push(s.items[0].clone());
        let input = s.jobs.jobs[0].input.clone().unwrap();
        assert_eq!(
            (input.sheet[0].0.x_mm, input.sheet[0].0.w_mm, input.mirror),
            before
        );
        assert_eq!(input.sheet.len(), 1);
        assert!(Arc::ptr_eq(&input.sheet[0].0.image, &image));
        assert!(s.jobs.jobs[0].info.print.mirror);
        // Its files were written: the sheet as it was, and a thumbnail.
        let f = project::read(&Queue::snapshot_path(&dir, job.info.id)).unwrap();
        assert_eq!(f.items.len(), 1);
        assert_eq!(f.items[0].x_mm, 5.0);
        assert!(Queue::thumb_path(&dir, job.info.id).is_file());
        // Made again from the file (after a restart): the same layout.
        let again = s.input_from_snapshot(job.info.id).unwrap();
        assert_eq!(again.sheet.len(), 1);
        assert_eq!(again.sheet[0].0.x_mm, 5.0);
        assert!(again.mirror);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reprint_adds_a_history_job_to_the_queue_and_open_loads_it() {
        let (mut s, dir) = test_state("reprint");
        s.add_to_queue();
        let id = s.jobs.jobs[0].info.id;
        s.jobs.begin(id, false);
        s.jobs.end(Outcome::Printed, 60.0, 100.0, "");
        assert!(s.jobs.is_empty());
        assert_eq!(s.jobs.history.len(), 1);
        s.reprint(id);
        assert_eq!(s.jobs.jobs.len(), 1);
        let new = s.jobs.jobs[0].info.id;
        assert_ne!(new, id);
        assert_eq!(
            s.jobs.jobs[0].info.files_id(),
            id,
            "shares the history's files"
        );
        assert!(!Queue::snapshot_path(&dir, new).exists(), "no copy");
        assert_eq!(s.jobs.jobs[0].info.name, s.jobs.history[0].info.name);
        // Open: the history's sheet replaces the current one.
        s.items.clear();
        s.open_history_now(id);
        assert_eq!(s.items.len(), 1);
        assert_eq!(s.items[0].x_mm, 5.0);
        assert!(s.project.path.is_none(), "never the history's own file");
        // Remove and clear delete the files nothing uses any more.
        s.remove_history(id);
        assert!(
            Queue::snapshot_path(&dir, id).is_file(),
            "the reprint uses it"
        );
        s.queue_remove(new);
        assert!(!Queue::snapshot_path(&dir, id).is_file());
        assert!(!Queue::thumb_path(&dir, id).is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Run the queue on the simulated printer until it settles.
    fn run_until_idle(s: &mut State, fail: &std::sync::Mutex<Vec<Option<usize>>>) {
        let t = Instant::now();
        loop {
            s.poll_print();
            s.pump_queue();
            let busy = s.jobs.active.is_some() || !matches!(s.print_flow, crate::PrintFlow::Idle);
            if !busy && s.jobs.next(true) == Next::Nothing {
                break;
            }
            if !busy && matches!(s.jobs.next(true), Next::Wait(_)) {
                break;
            }
            assert!(t.elapsed() < Duration::from_secs(120), "the queue hung");
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = fail;
    }

    #[test]
    fn three_jobs_run_on_the_simulator_and_an_error_stops_the_rest() {
        use opendtf_usb::sim_wire::{SimHandle, sim_printer};
        let (mut s, dir) = test_state("simulated");
        s.link = device::Link::Ready;
        s.jobs.between = Between::Gap;
        let sims: Arc<std::sync::Mutex<Vec<SimHandle>>> = Default::default();
        // The second run of job 2 fails on its 40th USB operation.
        let plan_fail: Arc<std::sync::Mutex<Vec<Option<usize>>>> =
            Arc::new(std::sync::Mutex::new(vec![None, Some(40), None, None]));
        {
            let sims = sims.clone();
            let plan_fail = plan_fail.clone();
            s.sim_printer = Some(Box::new(move || {
                let (p, sim) = sim_printer(13_000);
                let mut f = plan_fail.lock().unwrap();
                if !f.is_empty() {
                    sim.lock().unwrap().fail_op = f.remove(0);
                }
                sims.lock().unwrap().push(sim.clone());
                p
            }));
        }
        for x in [5.0, 30.0, 55.0] {
            s.items[0].x_mm = x;
            s.add_to_queue();
        }
        assert_eq!(s.jobs.jobs.len(), 3);
        assert_eq!(s.jobs.next(true), Next::Nothing, "not started yet");
        s.queue_toggle(); // Start queue
        let lock = std::sync::Mutex::new(Vec::new());
        run_until_idle(&mut s, &lock);
        // Job 1 printed; job 2 failed and stopped the queue; job 3 waits.
        assert_eq!(s.jobs.history.len(), 2, "{:?}", s.jobs.history);
        assert!(s.jobs.history[0].outcome.ok());
        assert!(matches!(s.jobs.history[1].outcome, Outcome::Failed { .. }));
        let stop = s.jobs.stop.clone().expect("stopped");
        assert_eq!(stop.job, s.jobs.jobs[0].info.id);
        assert_eq!(s.jobs.jobs.len(), 2);
        assert_eq!(sims.lock().unwrap().len(), 2, "job 3 never started");
        assert!(s.banner.is_none(), "the queue's banner says why");
        // Waiting around changes nothing.
        for _ in 0..20 {
            s.poll_print();
            s.pump_queue();
        }
        assert_eq!(sims.lock().unwrap().len(), 2);
        // Restart job 2: it prints, then job 3.
        s.queue_restart();
        run_until_idle(&mut s, &lock);
        assert!(s.jobs.is_empty(), "{:?}", s.jobs.stop);
        assert_eq!(s.jobs.history.len(), 4);
        assert!(s.jobs.history[2..].iter().all(|h| h.outcome.ok()));
        let sims = sims.lock().unwrap();
        assert_eq!(sims.len(), 4);
        for (i, sim) in sims.iter().enumerate() {
            let sim = sim.lock().unwrap();
            assert!(sim.violations.is_empty(), "job {i}: {:?}", sim.violations);
            // Every job, the failed one too, ends at rest: pump off, capped.
            assert!(
                sim.safe_at_rest().is_ok(),
                "job {i}: {:?}",
                sim.safe_at_rest()
            );
            if i != 1 {
                // The 20 mm gap after each printed job: its last feeds.
                let gap: u32 = (opendtf_protocol::motion::Y_STEPS_PER_MM * GAP_MM).round() as u32;
                let fed: u32 = sim.feeds.iter().rev().take(4).sum();
                assert!(fed >= gap / 2, "job {i}: {:?}", sim.feeds);
            }
        }
        // The pass counter carried across the jobs.
        assert!(s.prefs.prefs.passes_since_clean > 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stop_on_the_control_bar_cancels_the_job_and_pauses_the_queue() {
        use opendtf_usb::sim_wire::sim_printer;
        let (mut s, dir) = test_state("cancel");
        s.link = device::Link::Ready;
        s.sim_printer = Some(Box::new(|| sim_printer(13_000).0));
        // The test hook pauses the job as it starts (so the simulator can't
        // finish it first); then Stop → Cancel printing, as on the control bar.
        s.sim_pause_at_start = true;
        s.add_to_queue();
        s.add_to_queue();
        s.queue_toggle();
        let t = Instant::now();
        while s.print_flow.printing().is_none() {
            s.poll_print();
            s.pump_queue();
            assert!(t.elapsed() < Duration::from_secs(60), "never started");
            std::thread::sleep(Duration::from_millis(2));
        }
        s.request_cancel_print();
        assert!(s.cancel_confirm);
        s.confirm_cancel_print();
        let lock = std::sync::Mutex::new(Vec::new());
        run_until_idle(&mut s, &lock);
        let stop = s.jobs.stop.clone().expect("stopped");
        assert!(stop.canceled);
        assert_eq!(s.jobs.jobs.len(), 2, "the stopped job stays for a restart");
        assert_eq!(s.jobs.next(true), Next::Nothing);
        assert!(matches!(
            s.jobs.history[0].outcome,
            Outcome::Canceled { .. }
        ));
        assert!(s.jobs.history.len() == 1, "the second job never started");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_queue_waits_for_dialogs_a_driver_switch_and_a_ready_printer() {
        let (mut s, dir) = test_state("gating");
        s.link = device::Link::Ready;
        s.add_to_queue();
        s.queue_toggle();
        assert!(s.printer_free_for_queue());
        type Set = fn(&mut State, bool);
        let blockers: [(&str, Set); 5] = [
            ("maintenance", |s, on| s.maint_open = on),
            ("jog", |s, on| s.jog_open = on),
            ("settings", |s, on| s.prefs.open = on),
            ("cancel dialog", |s, on| s.cancel_confirm = on),
            ("driver switch", |s, on| {
                s.device.lock().unwrap().hands_off = on
            }),
        ];
        for (what, set) in blockers {
            set(&mut s, true);
            assert!(!s.printer_free_for_queue(), "{what}");
            s.pump_queue();
            assert!(s.jobs.active.is_none(), "nothing starts during {what}");
            set(&mut s, false);
            assert!(s.printer_free_for_queue(), "{what}");
        }
        for link in [device::Link::Checking, device::Link::Absent] {
            s.link = link;
            assert!(!s.printer_free_for_queue());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_driver_switch_is_refused_while_the_queue_runs() {
        let (mut s, dir) = test_state("driver");
        s.add_to_queue();
        s.queue_toggle();
        s.switch_driver(crate::driver::Target::Lancelot);
        assert!(
            s.message
                .as_deref()
                .unwrap_or("")
                .contains("queue is running"),
            "{:?}",
            s.message
        );
        assert!(!s.device.lock().unwrap().hands_off);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_prepared_job_waits_when_the_printer_went_busy_then_prints() {
        use opendtf_usb::sim_wire::{SimHandle, sim_printer};
        let (mut s, dir) = test_state("not-ready");
        s.link = device::Link::Ready;
        let sims: Arc<std::sync::Mutex<Vec<SimHandle>>> = Default::default();
        {
            let sims = sims.clone();
            s.sim_printer = Some(Box::new(move || {
                let (p, sim) = sim_printer(13_000);
                sims.lock().unwrap().push(sim);
                p
            }));
        }
        s.add_to_queue();
        s.queue_toggle();
        s.pump_queue();
        assert!(s.jobs.active.is_some(), "being prepared");
        // The maintenance panel opens while the job is prepared.
        s.maint_open = true;
        let t = Instant::now();
        while s.jobs.ready_prep.is_none() {
            s.pump_queue();
            assert!(t.elapsed() < Duration::from_secs(60), "never prepared");
            std::thread::sleep(Duration::from_millis(2));
        }
        for _ in 0..10 {
            s.pump_queue();
        }
        assert!(
            sims.lock().unwrap().is_empty(),
            "nothing went to the printer"
        );
        assert!(
            s.jobs.stop.is_none() && s.jobs.history.is_empty(),
            "not failed"
        );
        assert!(s.jobs.active.is_some_and(|a| !a.printing));
        // Not ready: the link drops too. Still waiting.
        s.maint_open = false;
        s.link = device::Link::Checking;
        s.pump_queue();
        assert!(sims.lock().unwrap().is_empty());
        // Ready again: it prints.
        s.link = device::Link::Ready;
        let lock = std::sync::Mutex::new(Vec::new());
        run_until_idle(&mut s, &lock);
        assert_eq!(sims.lock().unwrap().len(), 1);
        assert_eq!(s.jobs.history.len(), 1);
        assert!(s.jobs.history[0].outcome.ok(), "{:?}", s.jobs.history);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_waiting_prepared_job_goes_back_to_the_list_when_the_queue_is_paused() {
        let (mut s, dir) = test_state("not-ready-pause");
        s.link = device::Link::Ready;
        s.add_to_queue();
        s.queue_toggle();
        s.pump_queue();
        s.jog_open = true;
        let t = Instant::now();
        while s.jobs.ready_prep.is_none() {
            s.pump_queue();
            assert!(t.elapsed() < Duration::from_secs(60), "never prepared");
            std::thread::sleep(Duration::from_millis(2));
        }
        s.queue_toggle(); // Pause queue
        s.pump_queue();
        assert!(s.jobs.active.is_none() && s.jobs.ready_prep.is_none());
        assert_eq!(s.jobs.jobs.len(), 1, "still queued");
        assert!(s.jobs.stop.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_ui_crashing_mid_print_aborts_the_job_home_and_capped() {
        use opendtf_usb::sim_wire::{SimHandle, sim_printer};
        let (mut s, dir) = test_state("ui-panic");
        s.link = device::Link::Ready;
        let sims: Arc<std::sync::Mutex<Vec<SimHandle>>> = Default::default();
        {
            let sims = sims.clone();
            s.sim_printer = Some(Box::new(move || {
                let (p, sim) = sim_printer(13_000);
                sims.lock().unwrap().push(sim);
                p
            }));
        }
        s.sim_pause_at_start = true;
        s.add_to_queue();
        s.queue_toggle();
        let t = Instant::now();
        let ctl = loop {
            s.poll_print();
            s.pump_queue();
            if let Some(p) = s.print_flow.printing() {
                break p.control.clone();
            }
            assert!(t.elapsed() < Duration::from_secs(60), "never started");
            std::thread::sleep(Duration::from_millis(2));
        };
        // What the panic hook does: stop the job, wait (bounded) for it.
        assert!(crate::safety::abort_jobs(
            std::slice::from_ref(&ctl),
            crate::safety::ABORT_WAIT
        ));
        s.poll_print();
        assert!(
            matches!(s.jobs.history[0].outcome, Outcome::Canceled { .. }),
            "{:?}",
            s.jobs.history[0].outcome
        );
        let sims = sims.lock().unwrap();
        let sim = sims[0].lock().unwrap();
        assert!(sim.safe_at_rest().is_ok(), "{:?}", sim.safe_at_rest());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn damaged_or_newer_queue_files_are_recovered_and_kept() {
        let dir = temp_dir("recover");
        let mut q = queue(3);
        q.dir = Some(dir.clone());
        q.begin(1, false);
        q.end(Outcome::Printed, 60.0, 100.0, "");
        q.begin(2, false);
        q.end(Outcome::Printed, 60.0, 100.0, "");
        q.save_to(&dir).unwrap();
        let (_, w) = Queue::load_checked(&dir);
        assert!(w.is_empty(), "{w:?}");
        assert!(crate::store::bak_path(&dir.join(QUEUE_FILE)).is_file());
        assert!(crate::store::bak_path(&dir.join(HISTORY_FILE)).is_file());
        let kept = |prefix: &str| {
            std::fs::read_dir(&dir)
                .unwrap()
                .flatten()
                .any(|e| e.file_name().to_string_lossy().starts_with(prefix))
        };
        // A damaged job in queue.json: the others stay.
        let mut v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join(QUEUE_FILE)).unwrap()).unwrap();
        v["jobs"] = serde_json::json!([v["jobs"][0].clone(), v["jobs"][0].clone()]);
        v["jobs"][0]["name"] = 42.into();
        std::fs::write(dir.join(QUEUE_FILE), v.to_string()).unwrap();
        // A damaged line in history.jsonl: the other entry stays, the file
        // is kept and rewritten.
        let h = std::fs::read_to_string(dir.join(HISTORY_FILE)).unwrap();
        let mut lines: Vec<&str> = h.lines().collect();
        lines[1] = "{\"info\": 7}";
        std::fs::write(dir.join(HISTORY_FILE), lines.join("\n") + "\n").unwrap();
        let (back, w) = Queue::load_checked(&dir);
        assert_eq!(ids(&back), [3], "{w:?}");
        assert_eq!(back.history.len(), 1);
        assert!(back.saved.rewrite);
        assert_eq!(w.len(), 2, "{w:?}");
        assert!(kept("queue.json.bad-") && kept("history.jsonl.bad-"));
        // A last line cut short by a crash mid-append: dropped quietly.
        let h = history_text(&q.history);
        std::fs::write(dir.join(HISTORY_FILE), format!("{h}{{\"info\":{{")).unwrap();
        let (back, w) = Queue::load_checked(&dir);
        assert_eq!(back.history.len(), 2);
        assert!(w.is_empty(), "{w:?}");
        // Nothing readable: the last good copy.
        std::fs::write(dir.join(HISTORY_FILE), "garbage\nmore garbage\n").unwrap();
        let (back, w) = Queue::load_checked(&dir);
        assert_eq!(back.history.len(), 2, "{w:?}");
        assert!(w[0].contains("last good copy"), "{w:?}");
        // From a newer OpenDTF: kept aside, with a warning, and rewritten
        // (never appended to) at the next save.
        v["version"] = 5.into();
        v["jobs"][0]["name"] = "fine".into();
        std::fs::write(dir.join(QUEUE_FILE), v.to_string()).unwrap();
        let newer = h.replacen("\"version\":1", "\"version\":9", 1);
        std::fs::write(dir.join(HISTORY_FILE), &newer).unwrap();
        let (back, w) = Queue::load_checked(&dir);
        assert_eq!(back.jobs.len(), 2);
        assert_eq!(back.history.len(), 2);
        assert!(back.saved.rewrite);
        assert_eq!(
            w.iter().filter(|w| w.contains("newer version")).count(),
            2,
            "{w:?}"
        );
        assert!(dir.join("queue.json.from-v5").is_file());
        assert_eq!(
            std::fs::read_to_string(dir.join("history.jsonl.from-v9")).unwrap(),
            newer
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn save_failures_are_shown_and_unsaved_jobs_are_refused() {
        use std::os::unix::fs::PermissionsExt;
        let (mut s, dir) = test_state("readonly");
        let ro = dir.join("ro");
        std::fs::create_dir_all(&ro).unwrap();
        std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o555)).unwrap();
        if std::fs::write(ro.join("probe"), b"x").is_ok() {
            // Running as root: permissions don't apply.
            let _ = std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o755));
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        // An atomic write fails cleanly (no temp file left, error returned).
        assert!(project::write_atomic(&ro.join("x.json"), b"{}").is_err());
        s.jobs.dir = Some(ro.clone());
        s.add_to_queue();
        s.pump_queue();
        assert!(s.jobs.is_empty(), "taken off the queue");
        let m = s.message.clone().unwrap_or_default();
        assert!(
            m.contains("Not queued") && m.contains("couldn't be saved"),
            "{m}"
        );
        // The queue file itself: the failure is shown.
        s.message = None;
        s.jobs.push(job(7, 100.0, 60.0));
        s.jobs.save();
        s.pump_queue();
        let m = s.message.clone().unwrap_or_default();
        assert!(m.contains("Couldn't save the queue"), "{m}");
        // Through the writer thread, as in the app.
        QUEUE_WRITER_IN_TESTS.with(|c| c.set(true));
        let _ = s.jobs.take_save_error();
        s.jobs.writer = None;
        s.message = None;
        s.add_to_queue();
        s.jobs.flush();
        s.pump_queue();
        QUEUE_WRITER_IN_TESTS.with(|c| c.set(false));
        assert_eq!(ids(&s.jobs), [7], "the new job was refused");
        std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o755)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_crash_in_the_rip_threads_is_caught_where_the_job_is_prepared() {
        let r = crate::safety::catching(|| {
            std::thread::scope(|s| {
                s.spawn(|| -> u32 { panic!("rip bug") })
                    .join()
                    .unwrap_or_else(|p| std::panic::resume_unwind(p))
            })
        });
        assert_eq!(r, Err("rip bug".to_string()));
    }
}
