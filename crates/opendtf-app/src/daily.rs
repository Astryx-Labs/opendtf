//! "Start the day with Full maintenance?": on the day's first connect with
//! no print, nozzle check or maintenance yet today, OpenDTF offers Full
//! maintenance once (Settings › Maintenance turns the offer off).

use crate::State;
use crate::device::Link;

/// A local day number for seconds since 1970 (days since 1970 in local
/// time), so "today" follows the computer's clock and time zone.
pub fn local_day(secs: i64) -> i64 {
    if secs <= 0 {
        return i64::MIN;
    }
    let t = rune::LocalTime::at(secs * 1000);
    (secs + t.offset as i64).div_euclid(86_400)
}

fn now_s() -> i64 {
    crate::queue::now_ms() / 1000
}

impl State {
    /// Shows the offer when the printer has just become ready on a day it
    /// hasn't been used yet. True when the screen changes.
    pub fn tick_daily(&mut self) -> bool {
        let ready = self.link == Link::Ready && self.usb.is_some();
        let became = ready && !self.daily_was_ready;
        self.daily_was_ready = ready;
        if self.daily_open && !self.daily_can_show() {
            // Something else took the printer (the queue, a schedule).
            self.daily_open = false;
            return true;
        }
        if !became || !self.daily_should_offer(now_s()) || !self.daily_can_show() {
            return false;
        }
        let now = now_s();
        self.set_prefs_quiet(|p| p.daily_offered = now);
        self.daily_open = true;
        crate::support::info("daily: Full maintenance offered");
        true
    }

    /// Not offered or used yet today, and the offer is on.
    pub fn daily_should_offer(&self, now: i64) -> bool {
        let p = &self.prefs.prefs;
        let today = local_day(now);
        p.daily_offer
            && self.printer_tools()
            && local_day(p.daily_offered) != today
            && local_day(p.last_printer_activity) != today
    }

    /// The printer is free for it: nothing printing, running or queued to
    /// start, no other dialog asking.
    fn daily_can_show(&self) -> bool {
        matches!(self.print_flow, crate::PrintFlow::Idle)
            && self.sched == crate::schedule::Phase::Idle
            && self.manual_ready().is_ok()
            && (self.daily_open || !self.modal_open())
            && !(self.jobs.armed && !self.jobs.jobs.is_empty())
    }

    /// Run full maintenance: the offer is the confirmation.
    pub fn daily_run(&mut self) {
        self.daily_open = false;
        self.confirm_full_maint();
    }

    pub fn daily_not_today(&mut self) {
        self.daily_open = false;
    }

    pub fn daily_never(&mut self) {
        self.daily_open = false;
        self.set_prefs(|p| p.daily_offer = false);
        self.message =
            Some("OpenDTF won't offer Full maintenance again (Settings › Maintenance).".into());
    }

    /// "Yesterday, 4:12 PM": the last good maintenance (a check, a cleaning,
    /// a scheduled run or Full maintenance).
    pub fn last_maintenance(&self) -> Option<String> {
        let h = self
            .prefs
            .prefs
            .maint_history
            .iter()
            .find(|h| h.outcome.good())?;
        let now = crate::queue::now_ms();
        Some(format!(
            "{}, {}",
            crate::queue::day_label(h.at * 1000, now),
            crate::queue::clock(h.at * 1000)
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready(s: &mut State) {
        s.usb = Some("M1630 Pro".into());
        s.link = Link::Ready;
    }

    fn fresh() -> State {
        let mut s = State::new();
        s.prefs.prefs.printer_tools = true;
        s.prefs.prefs.daily_offer = true;
        s.prefs.prefs.daily_offered = 0;
        s.prefs.prefs.last_printer_activity = 0;
        s
    }

    #[test]
    fn offers_once_on_the_first_connect_of_an_unused_day() {
        let mut s = fresh();
        assert!(!s.tick_daily(), "no printer yet");
        ready(&mut s);
        assert!(s.tick_daily());
        assert!(s.daily_open);
        s.daily_not_today();
        // Unplugged and back: not again today.
        s.link = Link::Absent;
        s.tick_daily();
        ready(&mut s);
        assert!(!s.tick_daily());
        assert!(!s.daily_open);
    }

    #[test]
    fn no_offer_after_a_print_or_check_today_or_when_turned_off() {
        let mut s = fresh();
        s.prefs.prefs.last_printer_activity = now_s() - 60;
        ready(&mut s);
        assert!(!s.tick_daily());
        let mut s = fresh();
        s.prefs.prefs.daily_offer = false;
        ready(&mut s);
        assert!(!s.tick_daily());
        // Yesterday's use doesn't count.
        let mut s = fresh();
        s.prefs.prefs.last_printer_activity = now_s() - 2 * 86_400;
        ready(&mut s);
        assert!(s.tick_daily());
    }

    #[test]
    fn days_follow_local_midnight() {
        let a = 1_798_000_000;
        assert_eq!(local_day(a), local_day(a + 1));
        assert_ne!(local_day(a), local_day(a + 86_400));
        assert_eq!(local_day(0), i64::MIN);
    }
}
