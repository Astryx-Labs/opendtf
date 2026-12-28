//! Scheduled maintenance (Settings › Printers › Maintenance): a head clean,
//! a nozzle check and a film feed at set times, every few hours, or after
//! the printer has sat idle, so the head stays healthy on days nobody
//! prints. Thanks to Ben for the idea.
//!
//! This module is the plan and the clock: when a schedule is due, missed
//! or skipped. [`crate::State::tick_schedule`] runs it with the same safe
//! operations as the Printer menu (each one computed from the printer's
//! live position, never replayed), only while the printer is ready and
//! idle, and always ends with Home & cap.
//!
//! Times are local wall-clock times: "1:00 AM" stays 1:00 AM across
//! daylight saving changes (a time that doesn't exist that night runs at
//! the first moment after it).

use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveTime, TimeZone};
use serde::{Deserialize, Serialize};

/// A run that was due while OpenDTF was closed or the computer slept still
/// runs when OpenDTF next opens within this long; later, it is skipped.
pub const CATCH_UP_SECS: i64 = 6 * 3600;
/// The longest a schedule may wait for a busy printer.
pub const WAIT_BUSY_CHOICES: [u32; 4] = [30, 60, 120, 240];
/// "Skip if a print ran in the last …" (0 = never skip).
pub const SKIP_AFTER_PRINT_CHOICES: [u32; 4] = [0, 30, 60, 120];
pub const EVERY_HOURS_CHOICES: [u32; 5] = [4, 6, 8, 12, 24];
pub const IDLE_HOURS_CHOICES: [u32; 5] = [2, 4, 8, 12, 24];
pub const FEED_MM_CHOICES: [u32; 4] = [50, 100, 150, 200];
/// The heads-up before a run starts.
pub const HEADS_UP_SECS: u64 = 60;
/// History entries are kept this long.
pub const HISTORY_DAYS: u64 = 90;
const HISTORY_MAX: usize = 400;
pub const MAX_STEPS: usize = 6;
pub const MAX_TIMES: usize = 6;

/// When a schedule runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum When {
    /// At these local times of day, minutes after midnight.
    Times { minutes: Vec<u16> },
    /// Every this many hours since the last run.
    Every { hours: u32 },
    /// After the printer has done nothing for this many hours.
    Idle { hours: u32 },
}

/// One step of a run, in order. Every step is one of the Printer menu's own
/// operations; the run always ends with Home & cap on top of these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Step {
    /// Head cleaning (≈ 40 s).
    Clean,
    /// Power flush, then a head cleaning: much more ink.
    StrongClean,
    /// The nozzle check pattern (one pass).
    NozzleCheck,
    /// Film forward by this many mm.
    Feed { mm: u32 },
}

impl Step {
    pub fn title(self) -> String {
        match self {
            Step::Clean => "Head clean".into(),
            Step::StrongClean => "Strong clean (power flush)".into(),
            Step::NozzleCheck => "Nozzle check".into(),
            Step::Feed { mm } => format!("Feed film {}", fmt_mm(mm)),
        }
    }
    /// The short form for a schedule's summary line.
    pub fn short(self) -> String {
        match self {
            Step::Clean => "Head clean".into(),
            Step::StrongClean => "Strong clean".into(),
            Step::NozzleCheck => "Nozzle check".into(),
            Step::Feed { mm } => format!("Feed {}", fmt_mm(mm)),
        }
    }
    /// A clean of either kind: resets the pass count of the clean during
    /// long prints.
    pub fn cleans(self) -> bool {
        matches!(self, Step::Clean | Step::StrongClean)
    }
}

fn fmt_mm(mm: u32) -> String {
    format!("{mm} mm")
}

/// One schedule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Schedule {
    pub on: bool,
    pub when: When,
    /// Monday first. A run is due only on a ticked day.
    pub days: [bool; 7],
    pub steps: Vec<Step>,
    /// Wait this long for a busy or not-ready printer, then skip the run.
    pub wait_busy_min: u32,
    /// Skip the run when a print ended this recently (the head was just
    /// used); 0 = never skip.
    pub skip_after_print_min: u32,
    /// A 60-second heads-up first, with Skip and Run now.
    pub heads_up: bool,
    /// The last slot this schedule ran, skipped or was set up at (seconds
    /// since 1970). A slot at or before it never runs again.
    pub last_slot: i64,
}

impl Default for Schedule {
    /// The idea it came from: twice a day, a clean, a nozzle check and
    /// 100 mm of film.
    fn default() -> Self {
        Self {
            on: true,
            when: When::Times {
                minutes: vec![60, 13 * 60],
            },
            days: [true; 7],
            steps: vec![Step::Clean, Step::NozzleCheck, Step::Feed { mm: 100 }],
            wait_busy_min: 120,
            skip_after_print_min: 60,
            heads_up: true,
            last_slot: 0,
        }
    }
}

/// What a schedule should do right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Due {
    /// Nothing yet.
    No,
    /// This slot is due: run it (once the printer is free).
    Run(i64),
    /// This slot was missed by more than [`CATCH_UP_SECS`]: skip it.
    Missed(i64),
}

impl Schedule {
    fn day_on<Tz: TimeZone>(&self, t: &DateTime<Tz>) -> bool {
        self.days[t.weekday().num_days_from_monday() as usize]
    }

    /// Whether a run is due at `now`. `last_activity` = when the printer
    /// last printed or ran maintenance (seconds since 1970), for
    /// [`When::Idle`].
    pub fn due<Tz: TimeZone>(&self, now: &DateTime<Tz>, last_activity: i64) -> Due {
        if !self.on || self.steps.is_empty() || !self.days.iter().any(|d| *d) {
            return Due::No;
        }
        let now_s = now.timestamp();
        let slot = match &self.when {
            When::Times { minutes } => {
                // The latest ticked slot at or before now (today, or the
                // days before it within the catch-up window).
                let tz = now.timezone();
                let today = now.date_naive();
                let mut best: Option<i64> = None;
                for back in 0..=1 {
                    let date = today - Duration::days(back);
                    for m in minutes {
                        let Some(t) = local_slot(&tz, date, *m) else {
                            continue;
                        };
                        if t.timestamp() <= now_s
                            && self.day_on(&t)
                            && best.is_none_or(|b| t.timestamp() > b)
                        {
                            best = Some(t.timestamp());
                        }
                    }
                }
                match best {
                    Some(b) => b,
                    None => return Due::No,
                }
            }
            When::Every { hours } => {
                let s = self.last_slot + i64::from((*hours).max(1)) * 3600;
                if s > now_s || !self.day_on(now) {
                    return Due::No;
                }
                // An interval never piles up: one run now.
                return Due::Run(now_s);
            }
            When::Idle { hours } => {
                let since = last_activity.max(self.last_slot);
                if now_s - since < i64::from((*hours).max(1)) * 3600 || !self.day_on(now) {
                    return Due::No;
                }
                return Due::Run(now_s);
            }
        };
        if slot <= self.last_slot {
            Due::No
        } else if now_s - slot > CATCH_UP_SECS {
            Due::Missed(slot)
        } else {
            Due::Run(slot)
        }
    }

    /// The next time this schedule will be due after `now`, for the
    /// settings card ("Next: today, 1:00 PM"). `None` when off, or for
    /// [`When::Idle`] (it depends on what the printer does).
    pub fn next<Tz: TimeZone>(&self, now: &DateTime<Tz>) -> Option<DateTime<Tz>> {
        if !self.on || self.steps.is_empty() || !self.days.iter().any(|d| *d) {
            return None;
        }
        let tz = now.timezone();
        match &self.when {
            When::Times { minutes } => {
                let today = now.date_naive();
                let mut best: Option<DateTime<Tz>> = None;
                for d in 0..=7 {
                    let date = today + Duration::days(d);
                    for m in minutes {
                        let Some(t) = local_slot(&tz, date, *m) else {
                            continue;
                        };
                        if t.timestamp() > now.timestamp()
                            && self.day_on(&t)
                            && best.as_ref().is_none_or(|b| t.timestamp() < b.timestamp())
                        {
                            best = Some(t);
                        }
                    }
                }
                best
            }
            When::Every { hours } => {
                let mut t = tz
                    .timestamp_opt(self.last_slot + i64::from((*hours).max(1)) * 3600, 0)
                    .single()?;
                if t.timestamp() < now.timestamp() {
                    t = now.clone();
                }
                // The first ticked day from then on.
                for _ in 0..8 {
                    if self.day_on(&t) {
                        return Some(t);
                    }
                    let date = t.date_naive() + Duration::days(1);
                    t = local_slot(&tz, date, 0)?;
                }
                None
            }
            When::Idle { .. } => None,
        }
    }

    /// "Every day at 1:00 AM and 1:00 PM", "Every 12 hours", "After 4 hours
    /// idle", with the days when not every day.
    pub fn summary(&self) -> String {
        let days = days_label(&self.days);
        match &self.when {
            When::Times { minutes } => {
                let mut m = minutes.clone();
                m.sort_unstable();
                let times: Vec<String> = m.iter().map(|m| fmt_minutes(*m)).collect();
                format!("{days} at {}", join_and(&times))
            }
            When::Every { hours } => {
                let every = if *hours == 1 {
                    "Every hour".to_string()
                } else {
                    format!("Every {hours} hours")
                };
                if self.days.iter().all(|d| *d) {
                    every
                } else {
                    format!("{every}, {}", days.to_lowercase())
                }
            }
            When::Idle { hours } => {
                let idle = format!(
                    "After {hours} hour{} idle",
                    if *hours == 1 { "" } else { "s" }
                );
                if self.days.iter().all(|d| *d) {
                    idle
                } else {
                    format!("{idle}, {}", days.to_lowercase())
                }
            }
        }
    }

    /// "Head clean → Nozzle check → Feed 100 mm".
    pub fn steps_line(&self) -> String {
        self.steps
            .iter()
            .map(|s| s.short())
            .collect::<Vec<_>>()
            .join(" → ")
    }
}

/// `date` at `minutes` after midnight, local. A time skipped by a daylight
/// saving change runs at the first moment after the gap; a repeated one
/// runs the first time.
pub fn local_slot<Tz: TimeZone>(tz: &Tz, date: NaiveDate, minutes: u16) -> Option<DateTime<Tz>> {
    let m = u32::from(minutes.min(24 * 60 - 1));
    let t = NaiveTime::from_hms_opt(m / 60, m % 60, 0)?;
    let naive = date.and_time(t);
    if let Some(t) = tz.from_local_datetime(&naive).earliest() {
        return Some(t);
    }
    // In a spring-forward gap: try each minute after it (gaps are ≤ 2 h).
    (1..=180).find_map(|i| {
        tz.from_local_datetime(&(naive + Duration::minutes(i)))
            .earliest()
    })
}

/// "1:00 AM", "12:30 PM".
pub fn fmt_minutes(m: u16) -> String {
    let m = m.min(24 * 60 - 1);
    let (h, mi) = (m / 60, m % 60);
    let (h12, ap) = match h {
        0 => (12, "AM"),
        1..=11 => (h, "AM"),
        12 => (12, "PM"),
        _ => (h - 12, "PM"),
    };
    format!("{h12}:{mi:02} {ap}")
}

pub const DAY_NAMES: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

fn days_label(days: &[bool; 7]) -> String {
    if days.iter().all(|d| *d) {
        return "Every day".into();
    }
    if days[..5].iter().all(|d| *d) && !days[5] && !days[6] {
        return "Weekdays".into();
    }
    if !days[..5].iter().any(|d| *d) && days[5] && days[6] {
        return "Weekends".into();
    }
    let on: Vec<String> = DAY_NAMES
        .iter()
        .zip(days)
        .filter(|(_, on)| **on)
        .map(|(n, _)| n.to_string())
        .collect();
    join_and(&on)
}

fn join_and(v: &[String]) -> String {
    match v.len() {
        0 => String::new(),
        1 => v[0].clone(),
        2 => format!("{} and {}", v[0], v[1]),
        n => format!("{}, and {}", v[..n - 1].join(", "), v[n - 1]),
    }
}

/// A day and time relative to `now`: "today, 1:00 PM", "tomorrow, 1:00 AM",
/// "Fri, 1:00 AM", "Dec 2, 1:00 AM".
pub fn fmt_when<Tz: TimeZone>(t: &DateTime<Tz>, now: &DateTime<Tz>) -> String {
    let m = (t.hour_min().0 * 60 + t.hour_min().1) as u16;
    let time = fmt_minutes(m);
    let days = (t.date_naive() - now.date_naive()).num_days();
    let day = match days {
        0 => "today".to_string(),
        1 => "tomorrow".to_string(),
        -1 => "yesterday".to_string(),
        2..=6 => DAY_NAMES[t.weekday().num_days_from_monday() as usize].to_string(),
        _ => format!("{} {}", MONTHS[t.month0() as usize], t.day()),
    };
    format!("{day}, {time}")
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

trait HourMin {
    fn hour_min(&self) -> (u32, u32);
}
impl<Tz: TimeZone> HourMin for DateTime<Tz> {
    fn hour_min(&self) -> (u32, u32) {
        use chrono::Timelike;
        (self.hour(), self.minute())
    }
}

// ── history ───────────────────────────────────────────────────────────

/// How a run (or a Printer-menu operation) ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Done,
    /// Waited for a busy printer, then ran.
    RanLate,
    Failed,
    Stopped,
    /// Skipped by the user from the heads-up.
    Skipped,
    /// The printer stayed busy or not ready past the wait.
    SkippedBusy,
    /// A print had just ended.
    SkippedPrinted,
    /// OpenDTF was closed or the computer slept past the catch-up window.
    Missed,
    /// The run would have filled the waste bottle past the pause level.
    SkippedWaste,
}

impl Outcome {
    pub fn label(self) -> &'static str {
        match self {
            Outcome::Done => "Done",
            Outcome::RanLate => "Done, ran late",
            Outcome::Failed => "Failed",
            Outcome::Stopped => "Stopped",
            Outcome::Skipped => "Skipped",
            Outcome::SkippedBusy => "Skipped: busy or off",
            Outcome::SkippedPrinted => "Skipped: just printed",
            Outcome::Missed => "Missed: OpenDTF closed",
            Outcome::SkippedWaste => "Skipped: waste bottle full",
        }
    }
    pub fn good(self) -> bool {
        matches!(self, Outcome::Done | Outcome::RanLate)
    }
}

/// A history line as shown: entries saved before 1.11.0 said "Feed 10 cm";
/// OpenDTF shows millimeters ("Feed 100 mm"). The saved text is unchanged.
pub fn history_text(what: &str) -> String {
    let mut out = String::new();
    let mut rest = what;
    while let Some(i) = rest.find("Feed ") {
        out.push_str(&rest[..i + 5]);
        rest = &rest[i + 5..];
        let n = rest.bytes().take_while(u8::is_ascii_digit).count();
        match (rest[..n].parse::<u32>(), rest[n..].strip_prefix(" cm")) {
            (Ok(cm), Some(after)) if n > 0 => {
                out.push_str(&format!("{} mm", cm * 10));
                rest = after;
            }
            _ => {}
        }
    }
    out.push_str(rest);
    out
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntry {
    /// Seconds since 1970.
    pub at: i64,
    pub what: String,
    pub outcome: Outcome,
    /// Why it failed, when it did.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// Add an entry (newest first) and drop what is older than
/// [`HISTORY_DAYS`] or past the cap.
pub fn record(history: &mut Vec<HistoryEntry>, e: HistoryEntry) {
    let keep_from = e.at - (HISTORY_DAYS * 86_400) as i64;
    history.insert(0, e);
    history.retain(|h| h.at >= keep_from);
    history.truncate(HISTORY_MAX);
}

// ── the running state (not saved) ─────────────────────────────────────

/// Where the scheduler is.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Phase {
    #[default]
    Idle,
    /// Schedule `idx`'s `slot` is due; waiting for the printer to be ready
    /// and idle since `since` (seconds since 1970).
    Waiting { idx: usize, slot: i64, since: i64 },
    /// The heads-up counts down to `until` (seconds since 1970).
    HeadsUp {
        idx: usize,
        slot: i64,
        since: i64,
        until: i64,
    },
    /// Running `steps`; `next` is the step to start once the one running
    /// (if `started`) finishes.
    Running {
        /// The schedule ([`FULL_MAINTENANCE`] for the Printer menu's Full
        /// maintenance).
        idx: usize,
        /// For the history: "Scheduled: Head clean → …".
        what: String,
        steps: Vec<RunStep>,
        next: usize,
        started: bool,
        late: bool,
        stop: bool,
        at: i64,
    },
}

/// How long a run waits for a printer that's busy for a moment between
/// steps before it gives up.
pub const STEP_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

/// The Printer menu's Full maintenance runs on the same steps machinery
/// with this in place of a schedule's index.
pub const FULL_MAINTENANCE: usize = usize::MAX;

/// Full maintenance: two head cleanings, a nozzle check, then the film
/// 50 mm forward (and Home & cap, as every run).
pub const FULL_STEPS: [Step; 4] = [
    Step::Clean,
    Step::Clean,
    Step::NozzleCheck,
    Step::Feed { mm: 50 },
];

/// A step as it runs: the schedule's steps plus the closing Home & cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunStep {
    Step(Step),
    HomeAndCap,
}

impl RunStep {
    pub fn title(self) -> String {
        match self {
            RunStep::Step(s) => s.title(),
            RunStep::HomeAndCap => "Home & cap".into(),
        }
    }
}

/// The steps a run performs: the schedule's, then Home & cap so the head
/// always ends capped (a nozzle check or a feed leaves it parked).
pub fn run_steps(steps: &[Step]) -> Vec<RunStep> {
    steps
        .iter()
        .take(MAX_STEPS)
        .map(|s| RunStep::Step(*s))
        .chain(std::iter::once(RunStep::HomeAndCap))
        .collect()
}

/// Pump seconds a run's steps send into the waste bottle (a strong clean is
/// a power flush and a head cleaning; nozzle checks and feeds add none).
pub fn run_pump_s(steps: &[Step]) -> f64 {
    use crate::waste::{CLEAN_PUMP_S, FLUSH_PUMP_S};
    steps
        .iter()
        .take(MAX_STEPS)
        .map(|s| match s {
            Step::Clean => CLEAN_PUMP_S,
            Step::StrongClean => FLUSH_PUMP_S + CLEAN_PUMP_S,
            Step::NozzleCheck | Step::Feed { .. } => 0.0,
        })
        .sum()
}

/// The printer as the scheduler sees it this tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Printer {
    /// Started, ready, and nothing runs (no job, maintenance, move, start-up).
    pub free: bool,
    /// The queue holds jobs it is about to print.
    pub queue_busy: bool,
}

/// What the scheduler should do after a tick.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    None,
    /// Record this and set the schedule's `last_slot`.
    Skip {
        idx: usize,
        slot: i64,
        outcome: Outcome,
    },
    /// Start the run of schedule `idx` (its slot recorded as `last_slot`).
    Start {
        idx: usize,
        slot: i64,
        late: bool,
    },
}

/// One tick of the waiting / heads-up phases (the running phase is driven
/// by the print worker's results). Pure, for the tests.
pub fn tick(
    phase: &mut Phase,
    schedules: &[Schedule],
    now: i64,
    due: impl Fn(usize) -> Due,
    printer: Printer,
    last_print_end: i64,
    overfills: impl Fn(usize) -> bool,
) -> Act {
    loop {
        match phase.clone() {
            Phase::Running { .. } => return Act::None,
            Phase::Idle => {
                for i in 0..schedules.len() {
                    match due(i) {
                        Due::No => {}
                        Due::Missed(slot) => {
                            return Act::Skip {
                                idx: i,
                                slot,
                                outcome: Outcome::Missed,
                            };
                        }
                        Due::Run(slot) => {
                            *phase = Phase::Waiting {
                                idx: i,
                                slot,
                                since: now,
                            };
                            break;
                        }
                    }
                }
                if matches!(phase, Phase::Idle) {
                    return Act::None;
                }
            }
            Phase::Waiting { idx, slot, since }
            | Phase::HeadsUp {
                idx, slot, since, ..
            } => {
                let Some(s) = schedules.get(idx).filter(|s| s.on) else {
                    *phase = Phase::Idle;
                    return Act::None;
                };
                // Its cleanings would overfill the waste bottle: skipped (not
                // made up later; the next run is checked the same way).
                if overfills(idx) {
                    *phase = Phase::Idle;
                    return Act::Skip {
                        idx,
                        slot,
                        outcome: Outcome::SkippedWaste,
                    };
                }
                let free = printer.free && !printer.queue_busy;
                if !free {
                    if now - since > i64::from(s.wait_busy_min) * 60 {
                        *phase = Phase::Idle;
                        return Act::Skip {
                            idx,
                            slot,
                            outcome: Outcome::SkippedBusy,
                        };
                    }
                    // A heads-up that went busy waits again.
                    *phase = Phase::Waiting { idx, slot, since };
                    return Act::None;
                }
                if s.skip_after_print_min > 0
                    && last_print_end > 0
                    && now - last_print_end < i64::from(s.skip_after_print_min) * 60
                {
                    *phase = Phase::Idle;
                    return Act::Skip {
                        idx,
                        slot,
                        outcome: Outcome::SkippedPrinted,
                    };
                }
                let late = now - since > 5 * 60;
                match phase.clone() {
                    Phase::Waiting { .. } if s.heads_up => {
                        *phase = Phase::HeadsUp {
                            idx,
                            slot,
                            since,
                            until: now + HEADS_UP_SECS as i64,
                        };
                        return Act::None;
                    }
                    Phase::HeadsUp { until, .. } if now < until => return Act::None,
                    _ => return Act::Start { idx, slot, late },
                }
            }
        }
    }
}

// ── running it ────────────────────────────────────────────────────────

use crate::State;
use crate::print::{self, MaintOp, ManualOp};

fn now_s() -> i64 {
    chrono::Local::now().timestamp()
}

impl State {
    /// The printer as the scheduler sees it: started, ready, nothing
    /// running, no manual moves or driver switch under way.
    fn sched_printer(&self) -> Printer {
        // (A full waste bottle skips the run: see `tick`'s `overfills`.)
        let free = self.manual_ready().is_ok()
            && !self.jog_open
            && !self.driver_close_confirm
            && !self.device.lock().map_or(true, |d| d.hands_off);
        Printer {
            free,
            queue_busy: self.jobs.active.is_some()
                || (self.jobs.armed && self.jobs.waiting_count() > 0),
        }
    }

    /// The print worker finished something: note it for the idle clock,
    /// the "just printed" rule, the history and a running schedule.
    pub(crate) fn worker_finished(&mut self, done: &Result<f64, String>) {
        let now = now_s();
        let sheet = matches!(&self.print_flow, crate::PrintFlow::Printing { plan, .. } if !plan.nozzle_check);
        let scheduled = matches!(self.sched, Phase::Running { started: true, .. });
        if scheduled {
            self.sched_result = Some(done.as_ref().map(|_| ()).map_err(|e| e.clone()));
        }
        // Printer-menu maintenance goes into the history too.
        let menu_op = if scheduled {
            None
        } else {
            match &self.print_flow {
                crate::PrintFlow::Maintaining { op, .. } if *op != MaintOp::Cut => {
                    Some(op.title().to_string())
                }
                crate::PrintFlow::Printing { plan, .. } if plan.nozzle_check => {
                    Some("Nozzle check".to_string())
                }
                _ => None,
            }
        };
        self.set_prefs_quiet(|p| {
            p.last_printer_activity = now;
            if sheet {
                p.last_print_end = now;
            }
            if let Some(what) = menu_op {
                record(
                    &mut p.maint_history,
                    HistoryEntry {
                        at: now,
                        what: format!("{what} (Printer menu)"),
                        outcome: if done.is_ok() {
                            Outcome::Done
                        } else {
                            Outcome::Failed
                        },
                        note: done.as_ref().err().cloned().unwrap_or_default(),
                    },
                );
            }
        });
    }

    /// One scheduler tick (every poll; at least every 30 s from the
    /// autosave ticker, every second during a heads-up).
    pub fn tick_schedule(&mut self, tx: &mut rune::Tx) -> bool {
        let changed = self.step_schedule();
        // Wake on time for a run due in the next two minutes (else nothing
        // may wake the window until some other event, up to ~30 s late).
        if self.sched == Phase::Idle
            && let Some(at) = self.sched_due_within(120)
        {
            let secs = (at - now_s()).clamp(1, 30) as u64;
            tx.wake_after(std::time::Duration::from_secs(secs));
        }
        if matches!(
            self.sched,
            Phase::HeadsUp { .. } | Phase::Running { started: false, .. }
        ) {
            tx.wake_after(std::time::Duration::from_millis(300));
        }
        changed
    }

    /// [`State::tick_schedule`] without the window's timer.
    pub(crate) fn step_schedule(&mut self) -> bool {
        // A run in progress always finishes (or stops) safely, whatever
        // the settings say meanwhile.
        if let Phase::Running { started, .. } = self.sched {
            if let Some(r) = self.sched_result.take() {
                self.sched_advance(r);
                return true;
            }
            if !started {
                self.sched_start_step();
                return true;
            }
            return false;
        }
        let on = self.prefs.prefs.maint_schedule_on && self.printer_tools();
        if !on {
            if self.sched != Phase::Idle {
                self.sched = Phase::Idle;
                return true;
            }
            return false;
        }
        let now_l = chrono::Local::now();
        let now = now_l.timestamp();
        let schedules = self.prefs.prefs.maint_schedules.clone();
        let last_act = self.prefs.prefs.last_printer_activity;
        let printer = self.sched_printer();
        let before = self.sched.clone();
        let paused: Vec<bool> = (0..schedules.len()).map(|i| self.sched_paused(i)).collect();
        let act = tick(
            &mut self.sched,
            &schedules,
            now,
            |i| schedules[i].due(&now_l, last_act),
            printer,
            self.prefs.prefs.last_print_end,
            |i| paused.get(i).copied().unwrap_or(false),
        );
        let mut changed = before != self.sched;
        match act {
            Act::None => {}
            Act::Skip { idx, slot, outcome } => {
                let what = format!("Scheduled: {}", schedules[idx].steps_line());
                crate::support::info(format!("scheduled maintenance: {}", outcome.label()));
                let note = if outcome == Outcome::SkippedWaste {
                    let pct = self.prefs.prefs.waste.pct().unwrap_or(0.0);
                    self.waste_paused = Some(pct);
                    format!("≈ {pct:.0} %")
                } else {
                    String::new()
                };
                self.set_prefs_quiet(|p| {
                    if let Some(s) = p.maint_schedules.get_mut(idx) {
                        s.last_slot = s.last_slot.max(slot);
                    }
                    record(
                        &mut p.maint_history,
                        HistoryEntry {
                            at: if outcome == Outcome::Missed {
                                slot
                            } else {
                                now
                            },
                            what,
                            outcome,
                            note,
                        },
                    );
                });
                changed = true;
            }
            Act::Start { idx, slot, late } => {
                self.sched_begin(idx, slot, late);
                changed = true;
            }
        }
        changed
    }

    fn sched_begin(&mut self, idx: usize, slot: i64, late: bool) {
        let Some(s) = self.prefs.prefs.maint_schedules.get(idx).cloned() else {
            self.sched = Phase::Idle;
            return;
        };
        self.set_prefs_quiet(|p| {
            if let Some(s) = p.maint_schedules.get_mut(idx) {
                s.last_slot = s.last_slot.max(slot);
            }
        });
        crate::support::info(format!(
            "scheduled maintenance: starting {}",
            s.steps_line()
        ));
        self.sched = Phase::Running {
            idx,
            what: format!("Scheduled: {}", s.steps_line()),
            steps: run_steps(&s.steps),
            next: 0,
            started: false,
            late,
            stop: false,
            at: now_s(),
        };
        self.sched_start_step();
    }

    /// Start the run's next step on the print worker.
    fn sched_start_step(&mut self) {
        let Phase::Running { steps, next, .. } = &self.sched else {
            return;
        };
        let Some(step) = steps.get(*next).copied() else {
            self.sched_end(Outcome::Done, String::new());
            return;
        };
        if let Err(e) = self.manual_ready() {
            // Between steps the printer is busy for a moment (the worker
            // letting go of it, the white-ink timing being sent): wait and
            // try again. Only a printer that's gone or not started, or a
            // wait past STEP_WAIT, ends the run.
            let busy_only = self.link == crate::device::Link::Ready && self.printer_tools();
            let since = *self.sched_wait.get_or_insert_with(std::time::Instant::now);
            if busy_only && since.elapsed() < STEP_WAIT {
                return;
            }
            self.sched_wait = None;
            self.sched_end(Outcome::Failed, e.to_string());
            return;
        }
        self.sched_wait = None;
        self.banner = None;
        let r: Result<(), String> = match step {
            RunStep::Step(Step::Clean) => self.sched_maint(MaintOp::Clean),
            RunStep::Step(Step::StrongClean) => self.sched_maint(MaintOp::PowerFlush),
            RunStep::Step(Step::NozzleCheck) => self.start_prepared(print::nozzle_check_job()),
            RunStep::Step(Step::Feed { mm }) => {
                self.sched_manual(ManualOp::Feed(f64::from(mm.clamp(10, 200))))
            }
            RunStep::HomeAndCap => self.sched_manual(ManualOp::HomeAndCap),
        };
        match r {
            Ok(()) => {
                if let Phase::Running { started, .. } = &mut self.sched {
                    *started = true;
                }
                let name = match &self.sched {
                    Phase::Running { idx, .. } if *idx == FULL_MAINTENANCE => "Full maintenance",
                    _ => "Scheduled maintenance",
                };
                self.message = Some(format!("{name}: {}…", step.title()));
            }
            Err(e) => self.sched_end(Outcome::Failed, e),
        }
    }

    fn sched_maint(&mut self, op: MaintOp) -> Result<(), String> {
        let shared = print::start_maint(op, self.waker.clone())?;
        let progress = shared.lock().map(|p| p.clone()).unwrap_or_default();
        self.print_progress = Some(shared);
        self.print_flow = crate::PrintFlow::Maintaining { op, progress };
        Ok(())
    }

    fn sched_manual(&mut self, op: ManualOp) -> Result<(), String> {
        let shared = print::start_manual(op, self.waker.clone())?;
        let progress = shared.lock().map(|p| p.clone()).unwrap_or_default();
        self.print_progress = Some(shared);
        self.print_flow = crate::PrintFlow::Manual { op, progress };
        Ok(())
    }

    /// The running step finished: the next one, Home & cap after a Stop,
    /// or the end of the run. A failed step ends the run where it is (the
    /// failure's banner says what to check): no more moves on a printer
    /// that just reported a problem.
    fn sched_advance(&mut self, r: Result<(), String>) {
        let Phase::Running {
            steps,
            next,
            started,
            stop,
            ..
        } = &mut self.sched
        else {
            return;
        };
        if let Err(e) = r {
            let note = if e == print::CANCELED {
                "canceled".to_string()
            } else {
                e
            };
            self.sched_end(Outcome::Failed, note);
            return;
        }
        let was = steps.get(*next).copied();
        *started = false;
        if was == Some(RunStep::HomeAndCap) || *next + 1 >= steps.len() {
            let stopped = *stop;
            self.sched_end(
                if stopped {
                    Outcome::Stopped
                } else {
                    Outcome::Done
                },
                String::new(),
            );
            return;
        }
        *next = if *stop {
            // Stop: straight to the closing Home & cap.
            steps.len() - 1
        } else {
            *next + 1
        };
        self.sched_start_step();
    }

    fn sched_end(&mut self, outcome: Outcome, note: String) {
        let Phase::Running {
            idx,
            late,
            at,
            what,
            ..
        } = self.sched.clone()
        else {
            return;
        };
        self.sched = Phase::Idle;
        let outcome = if outcome == Outcome::Done && late {
            Outcome::RanLate
        } else {
            outcome
        };
        let name = if idx == FULL_MAINTENANCE {
            "Full maintenance"
        } else {
            "Scheduled maintenance"
        };
        crate::support::info(format!(
            "{}: {}{}",
            name.to_lowercase(),
            outcome.label(),
            if note.is_empty() {
                String::new()
            } else {
                format!(" ({note})")
            }
        ));
        match outcome {
            Outcome::Done | Outcome::RanLate => {
                self.message = Some(format!("{name} done; head capped."))
            }
            Outcome::Stopped => self.message = Some(format!("{name} stopped; head capped.")),
            _ => {
                if self.banner.is_none() {
                    self.banner_title = format!("{name} failed");
                    self.banner = Some(print::explain(&note));
                }
            }
        }
        self.set_prefs_quiet(|p| {
            record(
                &mut p.maint_history,
                HistoryEntry {
                    at,
                    what,
                    outcome,
                    note,
                },
            );
        });
    }

    // ── actions ──

    /// The heads-up's Skip this time.
    pub fn sched_skip(&mut self) {
        if let Phase::HeadsUp { idx, slot, .. } | Phase::Waiting { idx, slot, .. } =
            self.sched.clone()
        {
            self.sched = Phase::Idle;
            let what = self
                .prefs
                .prefs
                .maint_schedules
                .get(idx)
                .map_or_else(String::new, |s| s.steps_line());
            let now = now_s();
            self.set_prefs_quiet(|p| {
                if let Some(s) = p.maint_schedules.get_mut(idx) {
                    s.last_slot = s.last_slot.max(slot);
                }
                record(
                    &mut p.maint_history,
                    HistoryEntry {
                        at: now,
                        what: format!("Scheduled: {what}"),
                        outcome: Outcome::Skipped,
                        note: String::new(),
                    },
                );
            });
            self.message = Some("Scheduled maintenance skipped this time.".into());
        }
    }

    /// The heads-up's Run now.
    pub fn sched_run_now(&mut self) {
        if let Phase::HeadsUp { idx, slot, .. } = self.sched.clone()
            && self.sched_printer().free
        {
            self.sched_begin(idx, slot, false);
        }
    }

    /// Printer menu › Full maintenance…: ask first.
    pub fn request_full_maint(&mut self) {
        self.jog_open = false;
        if self.sched != Phase::Idle {
            return;
        }
        if let Err(e) = self.manual_ready() {
            self.message = Some(e.into());
            return;
        }
        self.full_maint_confirm = true;
    }

    /// Full maintenance confirmed: two cleanings, a nozzle check, 50 mm of
    /// film, then Home & cap, with the scheduled runs' Stop and history.
    pub fn confirm_full_maint(&mut self) {
        self.full_maint_confirm = false;
        if self.sched != Phase::Idle {
            return;
        }
        if let Err(e) = self.manual_ready() {
            self.message = Some(e.into());
            return;
        }
        let steps = run_steps(&FULL_STEPS);
        crate::support::info("full maintenance: starting");
        self.sched = Phase::Running {
            idx: FULL_MAINTENANCE,
            what: "Full maintenance (Printer menu)".into(),
            steps,
            next: 0,
            started: false,
            late: false,
            stop: false,
            at: now_s(),
        };
        self.sched_start_step();
    }

    /// Run a schedule now from Settings (the printer must be ready).
    pub fn run_schedule_now(&mut self, idx: usize) {
        if self.sched != Phase::Idle {
            return;
        }
        if let Err(e) = self.manual_ready() {
            self.message = Some(e.into());
            return;
        }
        // Paused for the waste bottle: Run now still works, after a warning.
        if self.sched_paused(idx) {
            self.waste_run_confirm = Some(idx);
            return;
        }
        self.run_schedule_now_confirmed(idx);
    }

    /// Run now, past the waste warning ("Run anyway").
    pub fn run_schedule_now_confirmed(&mut self, idx: usize) {
        self.waste_run_confirm = None;
        if self.sched != Phase::Idle || self.manual_ready().is_err() {
            return;
        }
        let slot = self
            .prefs
            .prefs
            .maint_schedules
            .get(idx)
            .map_or(0, |s| s.last_slot);
        self.close_prefs();
        self.sched_begin(idx, slot, false);
    }

    /// The status bar's Stop: finish the step that runs, then Home & cap.
    pub fn sched_stop(&mut self) {
        if let Phase::Running { stop, .. } = &mut self.sched {
            *stop = true;
            self.message = Some("Stopping after this step; then the head is capped.".into());
        }
    }

    /// Settings › Maintenanced maintenance on/off. Turning it on never runs a
    /// slot that passed before (it counts from now).
    pub fn set_schedule_on(&mut self, on: bool) {
        let now = now_s();
        self.set_prefs(|p| {
            p.maint_schedule_on = on;
            if on {
                for s in &mut p.maint_schedules {
                    s.last_slot = s.last_slot.max(now);
                }
            }
        });
        if !on && !matches!(self.sched, Phase::Running { .. }) {
            self.sched = Phase::Idle;
        }
    }

    /// Change one schedule; a change counts from now (no catch-up of a
    /// slot that the edit put in the past).
    pub fn edit_schedule(&mut self, idx: usize, f: impl FnOnce(&mut Schedule)) {
        let now = now_s();
        self.set_prefs(|p| {
            if let Some(s) = p.maint_schedules.get_mut(idx) {
                f(s);
                s.last_slot = s.last_slot.max(now);
            }
        });
        if matches!(self.sched, Phase::Waiting { idx: i, .. } | Phase::HeadsUp { idx: i, .. } if i == idx)
        {
            self.sched = Phase::Idle;
        }
    }

    pub fn add_schedule(&mut self) {
        let now = now_s();
        self.set_prefs(|p| {
            if p.maint_schedules.len() < 4 {
                p.maint_schedules.push(Schedule {
                    last_slot: now,
                    ..Default::default()
                });
            }
        });
        self.sched_edit = Some(self.prefs.prefs.maint_schedules.len() - 1);
    }

    pub fn remove_schedule(&mut self, idx: usize) {
        if matches!(self.sched, Phase::Running { .. }) {
            return;
        }
        self.sched = Phase::Idle;
        self.set_prefs(|p| {
            if idx < p.maint_schedules.len() {
                p.maint_schedules.remove(idx);
            }
        });
        self.sched_edit = None;
    }

    pub fn clear_maint_history(&mut self) {
        self.set_prefs(|p| p.maint_history.clear());
    }

    /// The heads-up / running / waiting line for the status bar, if any;
    /// `true` while a run is under way (Stop instead of Skip).
    pub fn sched_status(&self) -> Option<(String, bool)> {
        let now = now_s();
        match &self.sched {
            Phase::HeadsUp { idx, until, .. } => {
                self.prefs.prefs.maint_schedules.get(*idx)?;
                let left = (*until - now).max(0);
                Some((format!("Scheduled maintenance in 0:{left:02}"), false))
            }
            Phase::Running {
                steps, next, stop, ..
            } => {
                let step = steps.get(*next)?;
                Some((
                    format!(
                        "Maintenance · step {} of {}: {}{}",
                        next + 1,
                        steps.len(),
                        step.title(),
                        if *stop { " · then Home & cap" } else { "" }
                    ),
                    true,
                ))
            }
            Phase::Waiting { idx, .. } => {
                self.prefs.prefs.maint_schedules.get(*idx)?;
                Some((
                    "Scheduled maintenance due · waiting for the printer".to_string(),
                    false,
                ))
            }
            Phase::Idle => None,
        }
    }
}

#[cfg(test)]
// The app-side tests set a running phase on a default State.
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;
    use chrono::{FixedOffset, Utc};

    fn cst() -> FixedOffset {
        FixedOffset::west_opt(6 * 3600).unwrap()
    }
    fn at(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> DateTime<FixedOffset> {
        cst().with_ymd_and_hms(y, mo, d, h, mi, 0).unwrap()
    }
    fn ts(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> i64 {
        at(y, mo, d, h, mi).timestamp()
    }

    #[test]
    fn the_default_is_bens_twice_a_day_clean_check_and_feed() {
        let s = Schedule::default();
        assert_eq!(s.summary(), "Every day at 1:00 AM and 1:00 PM");
        assert_eq!(s.steps_line(), "Head clean → Nozzle check → Feed 100 mm");
        // History saved before 1.11.0 shows in millimeters too.
        assert_eq!(
            history_text("Scheduled: Head clean → Feed 10 cm → Feed 5 cm"),
            "Scheduled: Head clean → Feed 100 mm → Feed 50 mm"
        );
        assert_eq!(history_text("Feed 70 mm"), "Feed 70 mm");
        assert_eq!(history_text("Feed film"), "Feed film");
    }

    #[test]
    fn a_set_time_is_due_once_then_not_again() {
        let mut s = Schedule {
            last_slot: ts(2026, 12, 24, 0, 0),
            ..Default::default()
        };
        assert_eq!(s.due(&at(2026, 12, 24, 0, 59), 0), Due::No);
        let slot = ts(2026, 12, 24, 1, 0);
        assert_eq!(s.due(&at(2026, 12, 24, 1, 0), 0), Due::Run(slot));
        assert_eq!(s.due(&at(2026, 12, 24, 3, 0), 0), Due::Run(slot));
        s.last_slot = slot;
        assert_eq!(s.due(&at(2026, 12, 24, 3, 0), 0), Due::No);
        assert_eq!(
            s.due(&at(2026, 12, 24, 13, 0), 0),
            Due::Run(ts(2026, 12, 24, 13, 0))
        );
    }

    #[test]
    fn a_run_missed_by_more_than_six_hours_is_skipped_not_run() {
        let s = Schedule {
            last_slot: ts(2026, 12, 23, 14, 0),
            ..Default::default()
        };
        // Closed overnight: at 7:30 AM the 1:00 AM run is 6.5 h old.
        assert_eq!(
            s.due(&at(2026, 12, 24, 7, 30), 0),
            Due::Missed(ts(2026, 12, 24, 1, 0))
        );
        // Opened at 6:30 AM: still caught up.
        assert_eq!(
            s.due(&at(2026, 12, 24, 6, 30), 0),
            Due::Run(ts(2026, 12, 24, 1, 0))
        );
    }

    #[test]
    fn only_ticked_days_run() {
        let mut s = Schedule {
            last_slot: ts(2026, 12, 23, 0, 0),
            ..Default::default()
        };
        // 2026-12-24 is a Thursday.
        s.days = [true, true, true, false, true, true, true];
        // Thursday off: the latest ticked slot is Wednesday 1:00 PM, 13 h
        // ago: missed, never run late.
        assert_eq!(
            s.due(&at(2026, 12, 24, 2, 0), 0),
            Due::Missed(ts(2026, 12, 23, 13, 0))
        );
        s.last_slot = ts(2026, 12, 23, 13, 0);
        assert_eq!(s.due(&at(2026, 12, 24, 2, 0), 0), Due::No);
        assert_eq!(
            s.next(&at(2026, 12, 24, 2, 0)),
            Some(at(2026, 12, 25, 1, 0))
        );
        assert_eq!(
            s.summary(),
            "Mon, Tue, Wed, Fri, Sat, and Sun at 1:00 AM and 1:00 PM"
        );
    }

    #[test]
    fn off_or_empty_schedules_never_run() {
        let now = at(2026, 12, 24, 2, 0);
        let s = Schedule {
            on: false,
            ..Default::default()
        };
        assert_eq!(s.due(&now, 0), Due::No);
        assert_eq!(s.next(&now), None);
        let s = Schedule {
            steps: vec![],
            ..Default::default()
        };
        assert_eq!(s.due(&now, 0), Due::No);
        let s = Schedule {
            days: [false; 7],
            ..Default::default()
        };
        assert_eq!(s.due(&now, 0), Due::No);
    }

    #[test]
    fn every_n_hours_counts_from_the_last_run_and_never_piles_up() {
        let s = Schedule {
            when: When::Every { hours: 12 },
            last_slot: ts(2026, 12, 20, 8, 0),
            ..Default::default()
        };
        let now = at(2026, 12, 24, 9, 0);
        assert_eq!(s.due(&now, 0), Due::Run(now.timestamp()));
        let s = Schedule {
            last_slot: ts(2026, 12, 24, 8, 0),
            ..s
        };
        assert_eq!(s.due(&now, 0), Due::No);
        assert_eq!(s.next(&now), Some(at(2026, 12, 24, 20, 0)));
        assert_eq!(s.summary(), "Every 12 hours");
    }

    #[test]
    fn after_idle_waits_for_both_the_last_activity_and_the_last_run() {
        let s = Schedule {
            when: When::Idle { hours: 4 },
            last_slot: ts(2026, 12, 24, 1, 0),
            ..Default::default()
        };
        let now = at(2026, 12, 24, 9, 0);
        assert_eq!(s.due(&now, ts(2026, 12, 24, 6, 0)), Due::No);
        assert_eq!(
            s.due(&now, ts(2026, 12, 24, 4, 59)),
            Due::Run(now.timestamp())
        );
        assert_eq!(s.summary(), "After 4 hours idle");
    }

    #[test]
    fn a_slot_is_the_local_wall_clock_time() {
        let d = NaiveDate::from_ymd_opt(2026, 3, 8).unwrap();
        let t = local_slot(&cst(), d, 2 * 60 + 30).unwrap();
        assert_eq!(t, at(2026, 3, 8, 2, 30));
        let u = local_slot(&Utc, d, 0).unwrap();
        assert_eq!(
            u.timestamp(),
            Utc.with_ymd_and_hms(2026, 3, 8, 0, 0, 0)
                .unwrap()
                .timestamp()
        );
    }

    #[test]
    fn times_and_days_read_naturally() {
        assert_eq!(fmt_minutes(0), "12:00 AM");
        assert_eq!(fmt_minutes(60), "1:00 AM");
        assert_eq!(fmt_minutes(12 * 60 + 30), "12:30 PM");
        assert_eq!(fmt_minutes(23 * 60 + 59), "11:59 PM");
        let now = at(2026, 12, 24, 9, 0);
        assert_eq!(fmt_when(&at(2026, 12, 24, 13, 0), &now), "today, 1:00 PM");
        assert_eq!(fmt_when(&at(2026, 12, 25, 1, 0), &now), "tomorrow, 1:00 AM");
        assert_eq!(
            fmt_when(&at(2026, 12, 23, 13, 0), &now),
            "yesterday, 1:00 PM"
        );
        assert_eq!(fmt_when(&at(2026, 12, 28, 1, 0), &now), "Mon, 1:00 AM");
        assert_eq!(fmt_when(&at(2027, 1, 5, 1, 0), &now), "Jan 5, 1:00 AM");
        let mut s = Schedule {
            days: [true, true, true, true, true, false, false],
            ..Default::default()
        };
        assert_eq!(s.summary(), "Weekdays at 1:00 AM and 1:00 PM");
        s.days = [false, false, false, false, false, true, true];
        s.when = When::Times {
            minutes: vec![9 * 60],
        };
        assert_eq!(s.summary(), "Weekends at 9:00 AM");
    }

    #[test]
    fn every_run_ends_with_home_and_cap() {
        let r = run_steps(&Schedule::default().steps);
        assert_eq!(r.len(), 4);
        assert_eq!(r[3], RunStep::HomeAndCap);
        assert_eq!(run_steps(&[]), vec![RunStep::HomeAndCap]);
    }

    fn free() -> Printer {
        Printer {
            free: true,
            queue_busy: false,
        }
    }

    #[test]
    fn a_due_run_gives_a_heads_up_then_starts() {
        let s = vec![Schedule::default()];
        let mut p = Phase::Idle;
        let due = |_| Due::Run(1000);
        assert_eq!(tick(&mut p, &s, 1000, due, free(), 0, |_| false), Act::None);
        assert!(matches!(p, Phase::HeadsUp { until: 1060, .. }));
        assert_eq!(tick(&mut p, &s, 1030, due, free(), 0, |_| false), Act::None);
        assert_eq!(
            tick(&mut p, &s, 1060, due, free(), 0, |_| false),
            Act::Start {
                idx: 0,
                slot: 1000,
                late: false
            }
        );
        // Without a heads-up it starts at once.
        let s = vec![Schedule {
            heads_up: false,
            ..Default::default()
        }];
        let mut p = Phase::Idle;
        assert!(matches!(
            tick(&mut p, &s, 1000, due, free(), 0, |_| false),
            Act::Start { idx: 0, .. }
        ));
    }

    #[test]
    fn a_busy_printer_is_waited_for_then_the_run_is_skipped() {
        let s = vec![Schedule::default()];
        let mut p = Phase::Idle;
        let due = |_| Due::Run(0);
        let busy = Printer {
            free: false,
            queue_busy: false,
        };
        assert_eq!(tick(&mut p, &s, 0, due, busy, 0, |_| false), Act::None);
        assert!(matches!(p, Phase::Waiting { .. }));
        // The queue counts as busy too.
        let queued = Printer {
            free: true,
            queue_busy: true,
        };
        assert_eq!(tick(&mut p, &s, 3600, due, queued, 0, |_| false), Act::None);
        assert_eq!(
            tick(&mut p, &s, 2 * 3600 + 1, due, busy, 0, |_| false),
            Act::Skip {
                idx: 0,
                slot: 0,
                outcome: Outcome::SkippedBusy
            }
        );
        assert_eq!(p, Phase::Idle);
    }

    #[test]
    fn a_heads_up_that_goes_busy_waits_again_and_a_late_run_says_so() {
        let s = vec![Schedule {
            skip_after_print_min: 0,
            ..Default::default()
        }];
        let mut p = Phase::Idle;
        let due = |_| Due::Run(0);
        tick(&mut p, &s, 0, due, free(), 0, |_| false);
        assert!(matches!(p, Phase::HeadsUp { .. }));
        let busy = Printer {
            free: false,
            queue_busy: false,
        };
        tick(&mut p, &s, 10, due, busy, 0, |_| false);
        assert!(matches!(p, Phase::Waiting { since: 0, .. }));
        tick(&mut p, &s, 1200, due, free(), 0, |_| false);
        assert!(matches!(p, Phase::HeadsUp { until: 1260, .. }));
        assert_eq!(
            tick(&mut p, &s, 1260, due, free(), 0, |_| false),
            Act::Start {
                idx: 0,
                slot: 0,
                late: true
            }
        );
    }

    #[test]
    fn a_print_that_just_ended_skips_the_run() {
        let s = vec![Schedule::default()];
        let mut p = Phase::Idle;
        let due = |_| Due::Run(10_000);
        assert_eq!(
            tick(&mut p, &s, 10_000, due, free(), 10_000 - 59 * 60, |_| false),
            Act::Skip {
                idx: 0,
                slot: 10_000,
                outcome: Outcome::SkippedPrinted
            }
        );
        let mut p = Phase::Idle;
        tick(&mut p, &s, 10_000, due, free(), 10_000 - 61 * 60, |_| false);
        assert!(matches!(p, Phase::HeadsUp { .. }));
    }

    #[test]
    fn a_missed_run_is_recorded_as_missed() {
        let s = vec![Schedule::default()];
        let mut p = Phase::Idle;
        assert_eq!(
            tick(&mut p, &s, 99_999, |_| Due::Missed(5), free(), 0, |_| false),
            Act::Skip {
                idx: 0,
                slot: 5,
                outcome: Outcome::Missed
            }
        );
    }

    #[test]
    fn a_schedule_turned_off_while_waiting_stops_waiting() {
        let mut s = vec![Schedule::default()];
        let mut p = Phase::Waiting {
            idx: 0,
            slot: 0,
            since: 0,
        };
        s[0].on = false;
        assert_eq!(
            tick(&mut p, &s, 10, |_| Due::No, free(), 0, |_| false),
            Act::None
        );
        assert_eq!(p, Phase::Idle);
    }

    #[test]
    fn history_keeps_ninety_days_newest_first() {
        let mut h = vec![];
        let day = 86_400;
        record(
            &mut h,
            HistoryEntry {
                at: 0,
                what: "old".into(),
                outcome: Outcome::Done,
                note: String::new(),
            },
        );
        record(
            &mut h,
            HistoryEntry {
                at: 91 * day,
                what: "new".into(),
                outcome: Outcome::Done,
                note: String::new(),
            },
        );
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].what, "new");
    }

    #[test]
    fn settings_round_trip_through_json() {
        let s = Schedule {
            when: When::Every { hours: 8 },
            steps: vec![Step::StrongClean, Step::Feed { mm: 50 }],
            ..Default::default()
        };
        let j = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<Schedule>(&j).unwrap(), s);
        // An older or hand-trimmed entry fills in the defaults.
        let s: Schedule = serde_json::from_str(r#"{"on":false}"#).unwrap();
        assert!(!s.on);
        assert_eq!(s.steps.len(), 3);
    }

    // ── the app side ──

    use crate::PrintFlow;
    use std::sync::{Arc, Mutex};

    fn finish(s: &mut State, flow: PrintFlow, r: Result<f64, String>) {
        let progress = print::Progress {
            finished: Some(r),
            ..Default::default()
        };
        s.print_progress = Some(Arc::new(Mutex::new(progress)));
        s.print_flow = flow;
        s.poll_print();
    }

    fn running(steps: Vec<RunStep>, next: usize) -> Phase {
        Phase::Running {
            idx: 0,
            what: "Scheduled: Head clean".into(),
            steps,
            next,
            started: true,
            late: false,
            stop: false,
            at: 1_000,
        }
    }

    #[test]
    fn turning_it_on_never_runs_a_time_that_already_passed() {
        let mut s = State::default();
        s.prefs.prefs.maint_schedules[0].last_slot = 0;
        s.set_schedule_on(true);
        let now = chrono::Local::now();
        assert!(s.prefs.prefs.maint_schedule_on);
        assert_eq!(s.prefs.prefs.maint_schedules[0].due(&now, 0), Due::No);
        // Editing counts from now too.
        s.prefs.prefs.maint_schedules[0].last_slot = 0;
        s.edit_schedule(0, |sc| sc.days = [true; 7]);
        assert_eq!(s.prefs.prefs.maint_schedules[0].due(&now, 0), Due::No);
    }

    #[test]
    fn off_by_default_and_idle_when_off() {
        let mut s = State::default();
        assert!(!s.prefs.prefs.maint_schedule_on);
        assert_eq!(s.prefs.prefs.maint_schedules, vec![Schedule::default()]);
        s.sched = Phase::Waiting {
            idx: 0,
            slot: 0,
            since: 0,
        };
        assert!(s.step_schedule());
        assert_eq!(s.sched, Phase::Idle);
        assert_eq!(s.sched_status(), None);
    }

    #[test]
    fn the_closing_home_and_cap_ends_the_run_as_done_in_the_history() {
        let mut s = State::default();
        s.sched = running(vec![RunStep::Step(Step::Clean), RunStep::HomeAndCap], 1);
        let op = ManualOp::HomeAndCap;
        finish(
            &mut s,
            PrintFlow::Manual {
                op,
                progress: Default::default(),
            },
            Ok(3.0),
        );
        assert!(s.sched_result.is_some());
        s.step_schedule();
        assert_eq!(s.sched, Phase::Idle);
        let h = &s.prefs.prefs.maint_history[0];
        assert_eq!(h.outcome, Outcome::Done);
        assert_eq!(h.at, 1_000);
        assert!(h.what.starts_with("Scheduled: Head clean"));
        assert_eq!(
            s.message.as_deref(),
            Some("Scheduled maintenance done; head capped.")
        );
    }

    #[test]
    fn a_failed_step_ends_the_run_without_more_moves() {
        let mut s = State::default();
        s.sched = running(run_steps(&Schedule::default().steps), 0);
        finish(
            &mut s,
            PrintFlow::Maintaining {
                op: MaintOp::Clean,
                progress: Default::default(),
            },
            Err("pump timeout".into()),
        );
        s.step_schedule();
        assert_eq!(s.sched, Phase::Idle);
        assert!(!s.print_flow.running());
        let h = &s.prefs.prefs.maint_history[0];
        assert_eq!(h.outcome, Outcome::Failed);
        assert_eq!(h.note, "pump timeout");
        // Not recorded twice as a Printer-menu clean.
        assert_eq!(s.prefs.prefs.maint_history.len(), 1);
    }

    #[test]
    fn a_next_step_that_cannot_start_fails_the_run_instead_of_waiting() {
        // In the tests the printer is never started: the next step can't go.
        let mut s = State::default();
        s.sched = running(run_steps(&Schedule::default().steps), 0);
        finish(
            &mut s,
            PrintFlow::Maintaining {
                op: MaintOp::Clean,
                progress: Default::default(),
            },
            Ok(40.0),
        );
        s.step_schedule();
        assert_eq!(s.sched, Phase::Idle);
        assert_eq!(s.prefs.prefs.maint_history[0].outcome, Outcome::Failed);
        // The scheduled clean still reset the long-print count.
        assert_eq!(s.prefs.prefs.passes_since_clean, 0);
    }

    #[test]
    fn printer_menu_maintenance_and_prints_feed_the_history_and_clocks() {
        let mut s = State::default();
        finish(
            &mut s,
            PrintFlow::Maintaining {
                op: MaintOp::Clean,
                progress: Default::default(),
            },
            Ok(40.0),
        );
        let h = &s.prefs.prefs.maint_history;
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].what, "Head cleaning (Printer menu)");
        assert!(s.prefs.prefs.last_printer_activity > 0);
        assert_eq!(s.prefs.prefs.last_print_end, 0, "not a sheet print");
        // A cut isn't maintenance history.
        finish(
            &mut s,
            PrintFlow::Maintaining {
                op: MaintOp::Cut,
                progress: Default::default(),
            },
            Ok(20.0),
        );
        assert_eq!(s.prefs.prefs.maint_history.len(), 1);
    }

    #[test]
    fn stop_goes_straight_to_home_and_cap() {
        let mut s = State::default();
        s.sched = running(run_steps(&Schedule::default().steps), 0);
        s.sched_stop();
        assert!(matches!(s.sched, Phase::Running { stop: true, .. }));
        let (line, running) = s.sched_status().unwrap();
        assert!(running);
        assert!(line.contains("then Home & cap"), "{line}");
    }

    #[test]
    fn the_heads_up_can_be_skipped_and_is_recorded() {
        let mut s = State::default();
        s.prefs.prefs.maint_schedule_on = true;
        s.sched = Phase::HeadsUp {
            idx: 0,
            slot: 5_000,
            since: 5_000,
            until: i64::MAX,
        };
        assert!(
            s.sched_status()
                .unwrap()
                .0
                .starts_with("Scheduled maintenance in 0:")
        );
        s.sched_skip();
        assert_eq!(s.sched, Phase::Idle);
        assert_eq!(s.prefs.prefs.maint_schedules[0].last_slot, 5_000);
        assert_eq!(s.prefs.prefs.maint_history[0].outcome, Outcome::Skipped);
    }

    #[test]
    fn schedules_can_be_added_up_to_four_and_removed() {
        let mut s = State::default();
        for _ in 0..5 {
            s.add_schedule();
        }
        assert_eq!(s.prefs.prefs.maint_schedules.len(), 4);
        s.remove_schedule(0);
        assert_eq!(s.prefs.prefs.maint_schedules.len(), 3);
        // Never while one runs.
        s.sched = running(vec![RunStep::HomeAndCap], 0);
        s.remove_schedule(0);
        assert_eq!(s.prefs.prefs.maint_schedules.len(), 3);
    }

    #[test]
    fn full_maintenance_is_two_cleans_a_check_and_5_cm_then_capped() {
        let r = run_steps(&FULL_STEPS);
        assert_eq!(
            r,
            vec![
                RunStep::Step(Step::Clean),
                RunStep::Step(Step::Clean),
                RunStep::Step(Step::NozzleCheck),
                RunStep::Step(Step::Feed { mm: 50 }),
                RunStep::HomeAndCap
            ]
        );
        // Not started printer (the tests): asked, but refused with why.
        let mut s = State::default();
        s.request_full_maint();
        assert!(!s.full_maint_confirm);
        assert!(s.message.is_some());
        // Confirmed anyway: the first step can't start, so it's recorded
        // as failed, under its own name.
        s.confirm_full_maint();
        assert_eq!(s.sched, Phase::Idle);
        assert!(
            s.prefs.prefs.maint_history.is_empty(),
            "refused before starting"
        );
    }

    /// A learned waste bottle at `pct` % with the pause at 90 %.
    fn waste_at(s: &mut State, pct: f64) {
        let pump = 20.0 * crate::waste::CLEAN_PUMP_S;
        s.prefs.prefs.waste = crate::waste::Waste {
            since: 1,
            cleans: 20,
            pump_s: pump,
            rate: Some(pct / 100.0 / pump),
            learned: 2,
            ..Default::default()
        };
    }

    #[test]
    fn a_run_that_would_overfill_the_waste_bottle_is_skipped_and_logged() {
        let mut s = State::default();
        s.prefs.prefs.maint_schedule_on = true;
        // A clean adds ≈ 5 % here: at 87 % it would end past 90 %.
        waste_at(&mut s, 87.0);
        assert!(s.sched_paused(0));
        s.sched = Phase::Waiting {
            idx: 0,
            slot: 4242,
            since: now_s(),
        };
        assert!(s.step_schedule());
        assert_eq!(s.sched, Phase::Idle);
        let h = &s.prefs.prefs.maint_history[0];
        assert_eq!(h.outcome, Outcome::SkippedWaste);
        assert_eq!(h.note, "≈ 87 %");
        assert_eq!(h.outcome.label(), "Skipped: waste bottle full");
        // Not made up later: the slot counts as done.
        assert_eq!(s.prefs.prefs.maint_schedules[0].last_slot, 4242);
        assert_eq!(s.waste_paused.map(|p| p.round()), Some(87.0));
        // Emptied: the banner goes and the schedule runs again.
        s.waste_confirm(Some(0.9));
        assert_eq!(s.waste_paused, None);
        assert!(!s.sched_paused(0));
    }

    #[test]
    fn a_run_that_fits_still_runs_and_nozzle_checks_never_pause() {
        let mut s = State::default();
        // 80 % plus one clean (≈ 4 %) stays under 90 %.
        waste_at(&mut s, 80.0);
        assert!(!s.sched_paused(0));
        // Past the limit, a run with no cleaning adds nothing: not paused.
        waste_at(&mut s, 95.0);
        s.prefs.prefs.maint_schedules[0].steps = vec![Step::NozzleCheck, Step::Feed { mm: 50 }];
        assert!(!s.sched_paused(0));
        // Pause off, or still learning: never paused.
        s.prefs.prefs.maint_schedules[0].steps = vec![Step::Clean];
        assert!(s.sched_paused(0));
        s.prefs.prefs.waste.pause_on = false;
        assert!(!s.sched_paused(0));
        s.prefs.prefs.waste.pause_on = true;
        s.prefs.prefs.waste.rate = None;
        assert!(!s.sched_paused(0));
        // A strong clean counts the power flush too.
        assert!((run_pump_s(&[Step::StrongClean]) - (23.3 + 18.3)).abs() < 1e-9);
    }

    #[test]
    fn run_now_on_a_paused_schedule_asks_first_and_printing_is_never_blocked() {
        let mut s = State::default();
        s.prefs.prefs.printer_model = Some(opendtf_protocol::model::PrinterModel::Pro);
        s.link = crate::device::Link::Ready;
        waste_at(&mut s, 92.0);
        s.run_schedule_now(0);
        assert_eq!(s.waste_run_confirm, Some(0), "asked, not started");
        assert_eq!(s.sched, Phase::Idle);
        s.waste_run_confirm = None;
        // The sheet still prints: nothing in the print path checks the bottle.
        assert!(s.driver_blocked().is_none() && s.manual_ready().is_ok());
    }

    #[test]
    fn old_preferences_keep_their_warning_and_get_the_pause_at_90() {
        let w: crate::waste::Waste =
            serde_json::from_str(r#"{"warn_pct": 70, "rate": 0.001, "learned": 1}"#).unwrap();
        assert_eq!(w.warn_pct, 70);
        assert!(w.pause_on);
        assert_eq!(w.pause_pct, 90);
        let mut s = State::default();
        s.set_waste_pause_pct(97);
        assert_eq!(s.prefs.prefs.waste.pause_pct, 95);
        s.set_waste_pause_pct(72);
        assert_eq!(s.prefs.prefs.waste.pause_pct, 70);
    }

    fn keys(s: State) -> Vec<String> {
        let mut rt = rune::Runtime::new(
            s,
            crate::view::view,
            (1400.0, 900.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(1.0 / 60.0);
        rt.elements()
            .into_iter()
            .filter_map(|e| e.key.clone())
            .collect()
    }

    #[test]
    fn the_paused_state_shows_in_the_banner_card_schedules_and_clean_dialog() {
        let mut s = State::default();
        s.prefs.prefs.maint_schedule_on = true;
        waste_at(&mut s, 92.0);
        s.waste_paused = Some(92.0);
        s.print_flow = PrintFlow::MaintConfirm(MaintOp::Clean);
        let k = keys(s);
        for key in [
            "waste-paused-banner",
            "waste-paused-emptied",
            "waste-paused-settings",
            "maint-waste-warning",
        ] {
            assert!(k.iter().any(|x| x == key), "{key}: {k:?}");
        }
        // Settings › Maintenance: the pause row, the emptied button, the chip.
        let mut s = State::default();
        s.prefs.prefs.maint_schedule_on = true;
        waste_at(&mut s, 92.0);
        s.open_prefs();
        s.prefs_open_page(crate::prefs::Page::Maintenance);
        let k = keys(s);
        for key in [
            "waste-pause",
            "waste-pause-on",
            "waste-emptied",
            "sched-paused-0",
        ] {
            assert!(k.iter().any(|x| x == key), "{key}: {k:?}");
        }
        // Full maintenance's confirmation warns too.
        let mut s = State::default();
        waste_at(&mut s, 92.0);
        s.full_maint_confirm = true;
        let k = keys(s);
        assert!(k.iter().any(|x| x == "full-maint-waste-warning"), "{k:?}");
        let mut s = State::default();
        waste_at(&mut s, 50.0);
        s.full_maint_confirm = true;
        assert!(!keys(s).iter().any(|x| x == "full-maint-waste-warning"));
        // So does the day's first connect.
        let mut s = State::default();
        waste_at(&mut s, 92.0);
        s.daily_open = true;
        assert!(keys(s).iter().any(|x| x == "daily-waste-warning"));
        // Still learning: the row shows, disabled.
        let mut s = State::default();
        s.open_prefs();
        s.prefs_open_page(crate::prefs::Page::Maintenance);
        let k = keys(s);
        assert!(k.iter().any(|x| x == "waste-pause"));
        assert!(!k.iter().any(|x| x == "sched-paused-0"));
    }
}
