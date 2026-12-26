//! The status bar's rules: fixed zones, one activity at a time in the middle,
//! messages for a few seconds and then in the message list, and lasting
//! conditions as notices (the most urgent as a chip, the rest folded).

use std::time::{Duration, Instant};

use crate::State;

/// How long a new message stays in the status bar.
pub const MESSAGE_FOR: Duration = Duration::from_secs(8);
/// Messages kept in the list.
pub const LOG_MAX: usize = 50;
/// Below this status-bar width: shorter labels, every notice folded into
/// the count, the estimate shows its cost only.
pub const NARROW_W: f32 = 1200.0;

/// A lasting condition worth a chip.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Notice {
    Waste,
    Battery,
    Queue,
    Update,
}

/// The message shown now, and since when.
#[derive(Clone, Debug)]
pub struct Seen {
    pub text: String,
    pub at: Instant,
    pub expired: bool,
}

impl State {
    /// Notes a new message (into the list, timed) and hides it after
    /// `MESSAGE_FOR`. True when the bar changes.
    pub fn tick_message(&mut self, tx: &mut rune::Tx) -> bool {
        let (changed, wake) = self.note_message();
        if let Some(d) = wake {
            tx.wake_after(d);
        }
        changed
    }

    /// `tick_message` without the waker: (the bar changed, wake after).
    pub fn note_message(&mut self) -> (bool, Option<Duration>) {
        let Some(m) = self.message.clone() else {
            // Cleared: the same words later count as new.
            return (self.msg_seen.take().is_some_and(|s| !s.expired), None);
        };
        match &mut self.msg_seen {
            Some(seen) if seen.text == m => {
                if seen.expired {
                    return (false, None);
                }
                let age = seen.at.elapsed();
                if age >= MESSAGE_FOR {
                    seen.expired = true;
                    return (true, None);
                }
                (false, Some(MESSAGE_FOR - age))
            }
            _ => {
                self.log_message(m);
                (true, Some(MESSAGE_FOR))
            }
        }
    }

    fn log_message(&mut self, m: String) {
        if self.msg_log.last().is_none_or(|(_, last)| *last != m) {
            self.msg_log.push((crate::queue::now_ms(), m.clone()));
            if self.msg_log.len() > LOG_MAX {
                self.msg_log.remove(0);
            }
            self.msg_unread = true;
        }
        self.msg_seen = Some(Seen {
            text: m,
            at: Instant::now(),
            expired: false,
        });
    }

    /// The message for the middle of the bar: a new one, for `MESSAGE_FOR`.
    pub fn bar_message(&self) -> Option<&str> {
        let m = self.message.as_deref()?;
        match &self.msg_seen {
            Some(s) if s.text == m && s.expired => None,
            _ => Some(m),
        }
    }

    /// The notices now, most urgent first.
    pub fn notices(&self) -> Vec<Notice> {
        let mut v = Vec::new();
        if self.waste_full() {
            v.push(Notice::Waste);
        }
        if self.battery_warn.is_some() {
            v.push(Notice::Battery);
        }
        if self.printer_tools() && !self.jobs.is_empty() {
            v.push(Notice::Queue);
        }
        if self.update_ready().is_some() || self.update_notice().is_some() {
            v.push(Notice::Update);
        }
        v
    }

    /// The notice shown as the chip: the one picked from the list while it
    /// lasts, else the most urgent.
    pub fn first_notice(&self, all: &[Notice]) -> Option<Notice> {
        self.notice_pick
            .filter(|p| all.contains(p))
            .or_else(|| all.first().copied())
    }

    /// A notice picked from the folded list: it becomes the chip, opened.
    pub fn open_notice(&mut self, n: Notice) {
        self.notices_open = false;
        self.notice_pick = Some(n);
        match n {
            Notice::Queue => self.jobs.ui.open = true,
            Notice::Update => self.update_open = true,
            Notice::Battery => {
                self.open_prefs();
                self.prefs_open_page(crate::prefs::Page::Schedule);
            }
            Notice::Waste => {
                self.open_prefs();
                self.prefs_open_page(crate::prefs::Page::InkWaste);
            }
        }
    }

    pub fn bar_narrow(&self) -> bool {
        self.bar_w > 0.0 && self.bar_w < NARROW_W
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_shows_for_a_while_then_waits_in_the_list() {
        let mut s = State::new();
        s.message = Some("Nested 19 items".into());
        assert_eq!(s.bar_message(), Some("Nested 19 items"), "shown at once");
        assert!(s.note_message().0);
        assert_eq!(s.msg_log.len(), 1);
        assert!(s.msg_unread);
        // Time passes.
        s.msg_seen.as_mut().unwrap().at = Instant::now() - MESSAGE_FOR;
        assert!(s.note_message().0, "hidden once");
        assert_eq!(s.bar_message(), None);
        assert!(!s.note_message().0);
        // The same words again, after a clear: new.
        s.message = None;
        s.note_message();
        s.message = Some("Nested 19 items".into());
        assert_eq!(s.bar_message(), Some("Nested 19 items"));
        s.note_message();
        assert_eq!(s.msg_log.len(), 1, "no repeat in the list");
        s.message = Some("Saved".into());
        s.note_message();
        assert_eq!(s.msg_log.len(), 2);
    }

    #[test]
    fn the_list_keeps_the_latest_messages() {
        let mut s = State::new();
        for i in 0..(LOG_MAX + 5) {
            s.message = Some(format!("m{i}"));
            s.note_message();
        }
        assert_eq!(s.msg_log.len(), LOG_MAX);
        assert_eq!(s.msg_log.last().unwrap().1, format!("m{}", LOG_MAX + 4));
    }

    #[test]
    fn a_picked_notice_becomes_the_chip_while_it_lasts() {
        let mut s = State::new();
        let all = [Notice::Queue, Notice::Update];
        assert_eq!(s.first_notice(&all), Some(Notice::Queue));
        s.open_notice(Notice::Update);
        assert!(s.update_open);
        assert_eq!(s.first_notice(&all), Some(Notice::Update));
        assert_eq!(s.first_notice(&[Notice::Queue]), Some(Notice::Queue));
    }

    #[test]
    fn waste_and_battery_notices_open_the_page_that_holds_them() {
        let mut s = State::new();
        s.open_notice(Notice::Waste);
        assert!(s.prefs.open);
        assert_eq!(s.prefs.page, crate::prefs::Page::InkWaste);
        s.open_notice(Notice::Battery);
        assert_eq!(s.prefs.page, crate::prefs::Page::Schedule);
    }
}
