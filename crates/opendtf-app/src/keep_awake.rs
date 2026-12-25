//! Settings › Maintenance › "Keep this computer awake for schedules": from
//! [`AHEAD_SECS`] before a scheduled run until it's done, the computer doesn't
//! go to sleep (the screen still can). On battery power, a notice warns that
//! a run may not happen.
//!
//! macOS: `caffeinate -i -w <pid>`; Windows: `SetThreadExecutionState` on the
//! UI thread; Linux: `systemd-inhibit --what=sleep` around a sleeping child.

use std::time::{Duration, Instant};

use crate::State;

/// Stay awake from this long before a run.
pub const AHEAD_SECS: i64 = 30 * 60;
/// Warn about battery power when a run is due within this long.
pub const BATTERY_AHEAD_SECS: i64 = 12 * 3600;
/// How often the window and the power source are checked.
pub const CHECK_EVERY: Duration = Duration::from_secs(30);

/// The sleep block while it is held.
pub struct Awake {
    #[cfg(not(windows))]
    child: Option<std::process::Child>,
}

impl Awake {
    fn hold() -> Option<Awake> {
        #[cfg(target_os = "macos")]
        {
            let pid = std::process::id().to_string();
            let child = std::process::Command::new("/usr/bin/caffeinate")
                .args(["-i", "-w", &pid])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .ok()?;
            Some(Awake { child: Some(child) })
        }
        #[cfg(windows)]
        {
            // SAFETY: a plain Win32 call with flag bits; no pointers.
            let ok = unsafe {
                win::SetThreadExecutionState(win::ES_CONTINUOUS | win::ES_SYSTEM_REQUIRED)
            };
            (ok != 0).then_some(Awake {})
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let child = std::process::Command::new("systemd-inhibit")
                .args([
                    "--what=sleep",
                    "--who=OpenDTF",
                    "--why=Scheduled printer maintenance",
                    "--mode=block",
                    "sleep",
                    "86400",
                ])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .ok()?;
            Some(Awake { child: Some(child) })
        }
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        #[cfg(not(windows))]
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        #[cfg(windows)]
        // SAFETY: as above; ES_CONTINUOUS alone clears the request.
        unsafe {
            win::SetThreadExecutionState(win::ES_CONTINUOUS);
        }
    }
}

#[cfg(windows)]
mod win {
    pub const ES_CONTINUOUS: u32 = 0x8000_0000;
    pub const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;

    #[repr(C)]
    #[derive(Default)]
    pub struct SystemPowerStatus {
        pub ac_line_status: u8,
        pub battery_flag: u8,
        pub battery_life_percent: u8,
        pub system_status_flag: u8,
        pub battery_life_time: u32,
        pub battery_full_life_time: u32,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn SetThreadExecutionState(flags: u32) -> u32;
        pub fn GetSystemPowerStatus(status: *mut SystemPowerStatus) -> i32;
    }
}

/// Whether the computer runs on battery power now (false when unknown or on
/// a desktop).
pub fn on_battery() -> bool {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("/usr/bin/pmset")
            .args(["-g", "batt"])
            .output()
            .ok()
            .is_some_and(|o| parse_pmset(&String::from_utf8_lossy(&o.stdout)))
    }
    #[cfg(windows)]
    {
        let mut s = win::SystemPowerStatus::default();
        // SAFETY: `s` is a valid, writable SYSTEM_POWER_STATUS.
        let ok = unsafe { win::GetSystemPowerStatus(&mut s) };
        // 0 = offline (on battery), 1 = online, 255 = unknown; 128 = no battery.
        ok != 0 && s.ac_line_status == 0 && s.battery_flag != 128
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        linux_on_battery(std::path::Path::new("/sys/class/power_supply"))
    }
}

/// `pmset -g batt`: "Now drawing from 'Battery Power'".
pub fn parse_pmset(out: &str) -> bool {
    out.lines()
        .next()
        .is_some_and(|l| l.contains("'Battery Power'"))
}

/// Some mains supply exists and none is online.
#[cfg(any(test, all(unix, not(target_os = "macos"))))]
pub fn linux_on_battery(dir: &std::path::Path) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return false;
    };
    let mut mains = 0;
    for e in rd.flatten() {
        let p = e.path();
        let kind = std::fs::read_to_string(p.join("type")).unwrap_or_default();
        if kind.trim() == "Mains" {
            mains += 1;
            if std::fs::read_to_string(p.join("online"))
                .unwrap_or_default()
                .trim()
                == "1"
            {
                return false;
            }
        }
    }
    mains > 0
}

impl State {
    /// The next scheduled run within `ahead` seconds (or one running or
    /// waiting now): its time, seconds since 1970.
    pub fn sched_due_within(&self, ahead: i64) -> Option<i64> {
        if !(self.prefs.prefs.maint_schedule_on && self.printer_tools()) {
            return None;
        }
        let now = chrono::Local::now();
        if self.sched != crate::schedule::Phase::Idle {
            return Some(now.timestamp());
        }
        // `due` looks back from the moment it's given, so step forward
        // through the window and take the first run that hasn't happened.
        let last = self.prefs.prefs.last_printer_activity;
        let now_s = now.timestamp();
        let mut off = 0;
        loop {
            let at = now + chrono::Duration::seconds(off);
            let first = self
                .prefs
                .prefs
                .maint_schedules
                .iter()
                .filter_map(|s| match s.due(&at, last) {
                    crate::schedule::Due::Run(slot) => Some(slot.max(now_s)),
                    crate::schedule::Due::Missed(slot) if slot >= now_s => Some(slot),
                    _ => None,
                })
                .min();
            if first.is_some() {
                return first;
            }
            if off >= ahead {
                return None;
            }
            off = (off + 1800).min(ahead);
        }
    }

    /// Holds or lets go of the sleep block, and checks the power source.
    /// True when the status bar changes.
    pub fn tick_awake(&mut self, tx: &mut rune::Tx) -> bool {
        if self.prefs.prefs.maint_schedule_on {
            tx.wake_after(CHECK_EVERY);
        }
        if self
            .awake_checked
            .is_some_and(|t| t.elapsed() < CHECK_EVERY)
        {
            return false;
        }
        self.awake_checked = Some(Instant::now());
        let want = self.prefs.prefs.keep_awake && self.sched_due_within(AHEAD_SECS).is_some();
        if want && self.awake.is_none() {
            self.awake = Awake::hold();
            crate::support::info(format!(
                "keep awake: {}",
                if self.awake.is_some() {
                    "on"
                } else {
                    "couldn't hold"
                }
            ));
        } else if !want && self.awake.take().is_some() {
            crate::support::info("keep awake: off");
        }
        let warn = self
            .sched_due_within(BATTERY_AHEAD_SECS)
            .filter(|_| on_battery());
        let changed = warn != self.battery_warn;
        self.battery_warn = warn;
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pmset_reads_the_power_source() {
        assert!(parse_pmset(
            "Now drawing from 'Battery Power'\n -InternalBattery-0 (id=1)\t80%; discharging"
        ));
        assert!(!parse_pmset(
            "Now drawing from 'AC Power'\n -InternalBattery-0 100%"
        ));
        assert!(!parse_pmset(""));
    }

    #[test]
    fn linux_battery_needs_an_offline_mains_supply() {
        let d = std::env::temp_dir().join(format!("opendtf-ps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("AC")).unwrap();
        std::fs::create_dir_all(d.join("BAT0")).unwrap();
        std::fs::write(d.join("AC/type"), "Mains\n").unwrap();
        std::fs::write(d.join("BAT0/type"), "Battery\n").unwrap();
        std::fs::write(d.join("AC/online"), "1\n").unwrap();
        assert!(!linux_on_battery(&d));
        std::fs::write(d.join("AC/online"), "0\n").unwrap();
        assert!(linux_on_battery(&d));
        assert!(!linux_on_battery(&d.join("none")), "no supplies: a desktop");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_run_half_an_hour_away_counts_but_not_one_hours_away() {
        let mut s = State::new();
        s.prefs.prefs.printer_tools = true;
        s.prefs.prefs.maint_schedule_on = true;
        let now = chrono::Local::now();
        let at = |mins: i64| {
            let t = now + chrono::Duration::minutes(mins);
            use chrono::Timelike;
            (t.hour() * 60 + t.minute()) as u16
        };
        let sched = |mins: i64| crate::schedule::Schedule {
            when: crate::schedule::When::Times {
                minutes: vec![at(mins)],
            },
            last_slot: now.timestamp(),
            ..Default::default()
        };
        s.prefs.prefs.maint_schedules = vec![sched(20)];
        assert!(s.sched_due_within(AHEAD_SECS).is_some(), "in 20 min");
        s.prefs.prefs.maint_schedules = vec![sched(90)];
        assert!(s.sched_due_within(AHEAD_SECS).is_none(), "in 90 min");
        assert!(s.sched_due_within(BATTERY_AHEAD_SECS).is_some());
        s.prefs.prefs.maint_schedule_on = false;
        assert!(s.sched_due_within(BATTERY_AHEAD_SECS).is_none());
    }
}
