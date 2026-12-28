//! Settings › Maintenance › Waste ink bottle: an estimate that learns.
//!
//! Every head cleaning, power flush and ink load pumps ink into the waste
//! bottle, and OpenDTF knows how long each runs the pump (measured on the
//! printer). It doesn't know how many ml that is, or how big the bottle is,
//! so it learns: when the user empties the bottle and says how full it was,
//! (how full) ÷ (pump seconds since the last emptying) is this printer's fill
//! rate. Until then the card shows counts, never a made-up percentage.

use serde::{Deserialize, Serialize};

use crate::State;
use crate::print::MaintOp;

/// Pump time per operation, seconds (the printer's own sequences).
pub const CLEAN_PUMP_S: f64 = 18.3;
pub const FLUSH_PUMP_S: f64 = 23.3;
pub const LOAD_PUMP_S: f64 = 5.0;
/// Less pumping than this since the last emptying teaches nothing.
pub const MIN_LEARN_PUMP_S: f64 = 3.0 * CLEAN_PUMP_S;
/// Later emptyings refine the rate; the newest counts as one of this many.
const LEARN_WEIGHT: u32 = 4;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Waste {
    /// Since when it counts (the last emptying, or the first count),
    /// seconds since 1970; 0 = nothing counted yet.
    pub since: i64,
    pub cleans: u32,
    pub flushes: u32,
    pub loads: u32,
    /// Pump seconds since `since`.
    pub pump_s: f64,
    /// Learned: bottle fraction per pump second.
    pub rate: Option<f64>,
    /// Emptyings it learned from.
    pub learned: u32,
    /// Warn at this % full (70, 80 or 90): the status bar notice.
    pub warn_pct: u8,
    /// Pause scheduled maintenance that would fill the bottle past
    /// `pause_pct` (once learned). Preferences from before 1.12.8 get it on
    /// at 90 %: the warning stays where it was, the pause is the default.
    pub pause_on: bool,
    /// 70–95, in steps of 5.
    pub pause_pct: u8,
}

/// The pause level's choices.
pub const PAUSE_MIN: u8 = 70;
pub const PAUSE_MAX: u8 = 95;
pub const PAUSE_STEP: u8 = 5;

impl Default for Waste {
    fn default() -> Self {
        Self {
            since: 0,
            cleans: 0,
            flushes: 0,
            loads: 0,
            pump_s: 0.0,
            rate: None,
            learned: 0,
            warn_pct: 80,
            pause_on: true,
            pause_pct: 90,
        }
    }
}

/// How full the user says the bottle was when emptied.
pub const ANSWERS: [(&str, f64); 4] = [("¼", 0.25), ("½", 0.5), ("¾", 0.75), ("Full", 1.0)];

impl Waste {
    /// One operation's ink went into the bottle.
    pub fn add(&mut self, op: MaintOp, now: i64) {
        let s = match op {
            MaintOp::Clean => {
                self.cleans += 1;
                CLEAN_PUMP_S
            }
            MaintOp::PowerFlush => {
                self.flushes += 1;
                FLUSH_PUMP_S
            }
            MaintOp::LoadInk => {
                self.loads += 1;
                LOAD_PUMP_S
            }
            _ => return,
        };
        if self.since == 0 {
            self.since = now;
        }
        self.pump_s += s;
    }

    /// Emptied: learn from how full it was (`None`: not sure, just reset).
    pub fn emptied(&mut self, full: Option<f64>, now: i64) {
        if let Some(f) = full
            && self.pump_s >= MIN_LEARN_PUMP_S
        {
            let sample = f / self.pump_s;
            let w = self.learned.min(LEARN_WEIGHT) as f64;
            self.rate = Some(match self.rate {
                Some(r) if self.learned > 0 => (r * w + sample) / (w + 1.0),
                _ => sample,
            });
            self.learned += 1;
        }
        self.since = now;
        self.cleans = 0;
        self.flushes = 0;
        self.loads = 0;
        self.pump_s = 0.0;
    }

    /// The estimate, 0–1, once learned.
    pub fn fraction(&self) -> Option<f64> {
        self.rate.map(|r| (r * self.pump_s).clamp(0.0, 1.0))
    }

    /// Head cleanings left until full, once learned.
    pub fn cleans_left(&self) -> Option<u32> {
        let r = self.rate.filter(|r| *r > 0.0)?;
        let left = (1.0 - self.fraction()?) / (r * CLEAN_PUMP_S);
        Some(left.floor().max(0.0) as u32)
    }

    /// Pump seconds an operation sends into the bottle.
    pub fn pump_of(op: MaintOp) -> f64 {
        match op {
            MaintOp::Clean => CLEAN_PUMP_S,
            MaintOp::PowerFlush => FLUSH_PUMP_S,
            MaintOp::LoadInk => LOAD_PUMP_S,
            _ => 0.0,
        }
    }

    /// The estimate in percent, once learned.
    pub fn pct(&self) -> Option<f64> {
        self.fraction().map(|f| f * 100.0)
    }

    /// Would `extra` more pump seconds fill it past the pause level? Only
    /// once learned, with the pause on, and for work that adds waste.
    pub fn would_overfill(&self, extra: f64) -> bool {
        let Some(r) = self.rate else {
            return false;
        };
        self.pause_on
            && extra > 0.0
            && (r * (self.pump_s + extra)) * 100.0 > f64::from(self.pause_pct)
    }

    /// At or past the warning level.
    pub fn warn(&self) -> bool {
        self.fraction()
            .is_some_and(|f| f * 100.0 >= f64::from(self.warn_pct))
    }

    /// "14 head cleanings, 2 power flushes, 1 ink load" (or "Nothing yet").
    pub fn counts(&self) -> String {
        let part = |n: u32, one: &str, many: &str| {
            (n > 0).then(|| format!("{n} {}", if n == 1 { one } else { many }))
        };
        let v: Vec<String> = [
            part(self.cleans, "head cleaning", "head cleanings"),
            part(self.flushes, "power flush", "power flushes"),
            part(self.loads, "ink load", "ink loads"),
        ]
        .into_iter()
        .flatten()
        .collect();
        if v.is_empty() {
            "nothing yet".into()
        } else {
            v.join(", ")
        }
    }
}

impl State {
    /// A finished operation (or a clean during a print) adds to the bottle.
    pub fn waste_add(&mut self, op: MaintOp) {
        let now = crate::queue::now_ms() / 1000;
        self.set_prefs_quiet(|p| p.waste.add(op, now));
    }

    /// "Since Dec 20: 14 head cleanings, 2 power flushes".
    pub fn waste_since_line(&self) -> String {
        let w = &self.prefs.prefs.waste;
        if w.since == 0 {
            return "Nothing pumped into it yet".to_string();
        }
        let now = crate::queue::now_ms();
        let day = crate::queue::day_label(w.since * 1000, now);
        // "Since today", "Since yesterday", "Since Sunday, Dec 20".
        let day = match day.as_str() {
            "Today" | "Yesterday" => day.to_lowercase(),
            _ => day,
        };
        format!("Since {day}: {}", w.counts())
    }

    pub fn waste_full(&self) -> bool {
        self.printer_tools() && self.prefs.prefs.waste.warn()
    }

    /// Would this much more pumping overfill the bottle (pause on, learned)?
    pub fn waste_overfills(&self, extra: f64) -> bool {
        self.printer_tools() && self.prefs.prefs.waste.would_overfill(extra)
    }

    /// Schedule `idx`'s run would overfill the bottle: it's paused.
    pub fn sched_paused(&self, idx: usize) -> bool {
        self.prefs
            .prefs
            .maint_schedules
            .get(idx)
            .is_some_and(|s| self.waste_overfills(crate::schedule::run_pump_s(&s.steps)))
    }

    /// "about 92 %" for the messages.
    pub fn waste_pct_words(&self) -> String {
        format!("about {:.0} %", self.prefs.prefs.waste.pct().unwrap_or(0.0))
    }

    /// The pause level, from the card's − / +.
    pub fn set_waste_pause_pct(&mut self, pct: u8) {
        let pct = pct.clamp(PAUSE_MIN, PAUSE_MAX) / PAUSE_STEP * PAUSE_STEP;
        self.set_prefs(|p| p.waste.pause_pct = pct);
    }

    /// "I emptied it…": ask how full it was.
    pub fn waste_ask(&mut self) {
        self.waste_answer = Some(None);
    }

    pub fn waste_confirm(&mut self, full: Option<f64>) {
        self.waste_answer = None;
        // Emptied: scheduled maintenance resumes by itself.
        self.waste_paused = None;
        let now = crate::queue::now_ms() / 1000;
        self.set_prefs(|p| p.waste.emptied(full, now));
        crate::support::info(format!(
            "waste bottle: emptied ({})",
            full.map_or("not sure".to_string(), |f| format!(
                "{:.0} % full",
                f * 100.0
            ))
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_until_it_learns_then_estimates() {
        let mut w = Waste::default();
        for _ in 0..10 {
            w.add(MaintOp::Clean, 100);
        }
        w.add(MaintOp::PowerFlush, 200);
        w.add(MaintOp::Cut, 200);
        assert_eq!(w.counts(), "10 head cleanings, 1 power flush");
        assert_eq!(w.since, 100);
        assert_eq!(w.fraction(), None, "no percentage before learning");
        assert!(!w.warn());
        // Half full after 10 cleanings and a flush.
        w.emptied(Some(0.5), 300);
        assert_eq!(w.learned, 1);
        assert_eq!(w.pump_s, 0.0);
        assert_eq!(w.since, 300);
        for _ in 0..10 {
            w.add(MaintOp::Clean, 400);
        }
        w.add(MaintOp::PowerFlush, 400);
        assert!((w.fraction().unwrap() - 0.5).abs() < 1e-9);
        // About 11 more cleanings to full (a flush is 1.27 cleanings).
        assert_eq!(w.cleans_left(), Some(11));
        for _ in 0..8 {
            w.add(MaintOp::Clean, 500);
        }
        assert!(w.warn(), "about 85 %");
    }

    #[test]
    fn later_emptyings_refine_and_unsure_or_tiny_ones_teach_nothing() {
        let mut w = Waste::default();
        for _ in 0..10 {
            w.add(MaintOp::Clean, 1);
        }
        w.emptied(Some(0.5), 2);
        let r1 = w.rate.unwrap();
        for _ in 0..10 {
            w.add(MaintOp::Clean, 3);
        }
        w.emptied(Some(1.0), 4);
        let r2 = w.rate.unwrap();
        assert!(r2 > r1 && r2 < 2.0 * r1, "averaged, not replaced");
        assert_eq!(w.learned, 2);
        w.add(MaintOp::Clean, 5);
        w.emptied(Some(1.0), 6);
        assert_eq!(w.rate, Some(r2), "one cleaning is too little to learn from");
        for _ in 0..10 {
            w.add(MaintOp::Clean, 7);
        }
        w.emptied(None, 8);
        assert_eq!(w.rate, Some(r2), "not sure: reset only");
        assert_eq!(w.cleans, 0);
    }

    #[test]
    fn the_estimate_stops_at_full() {
        let mut w = Waste {
            rate: Some(0.01),
            learned: 1,
            ..Default::default()
        };
        for _ in 0..20 {
            w.add(MaintOp::Clean, 1);
        }
        assert_eq!(w.fraction(), Some(1.0));
        assert_eq!(w.cleans_left(), Some(0));
    }

    #[test]
    fn emptying_from_settings_learns_and_the_full_bottle_holds_schedules() {
        let mut s = State::new();
        s.prefs.prefs.printer_tools = true;
        for _ in 0..12 {
            s.waste_add(MaintOp::Clean);
        }
        assert!(!s.waste_full(), "nothing learned yet");
        s.waste_ask();
        assert!(s.modal_open());
        s.waste_answer = Some(Some(1));
        s.waste_confirm(Some(ANSWERS[1].1));
        assert_eq!(s.waste_answer, None);
        assert_eq!(s.prefs.prefs.waste.learned, 1);
        for _ in 0..20 {
            s.waste_add(MaintOp::Clean);
        }
        assert!(s.waste_full());
        assert!(s.notices().contains(&crate::status_bar::Notice::Waste));
    }
}
