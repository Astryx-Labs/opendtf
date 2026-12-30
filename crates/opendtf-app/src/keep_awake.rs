//! Settings › Maintenance › "Keep this computer awake for schedules": from
//! [`AHEAD_SECS`] before a scheduled run until it's done, the computer doesn't
//! go to sleep (the screen still can). On battery power, a notice warns that
//! a run may not happen.
//!
//! macOS: `caffeinate -i -w <pid>`; Windows: `SetThreadExecutionState` held
//! by a thread in [`opendtf_win`] (the crate that holds OpenDTF's few Windows
//! calls, so the app itself has no unsafe code); Linux: logind's own sleep
//! inhibitor, `org.freedesktop.login1.Manager.Inhibit("sleep", …,
//! "block")` over the system bus (rune's D-Bus client, already in the
//! build), which hands back a file descriptor: held while awake, closed on
//! drop. elogind offers the same call; without either, it says so once in
//! the log.

use std::time::{Duration, Instant};

use crate::State;

/// Stay awake from this long before a run.
pub const AHEAD_SECS: i64 = 30 * 60;
/// Warn about battery power when a run is due within this long.
pub const BATTERY_AHEAD_SECS: i64 = 12 * 3600;
/// How often the window and the power source are checked.
pub const CHECK_EVERY: Duration = Duration::from_secs(30);

/// The sleep block while it is held: a helper process (macOS, Linux), ended
/// on drop, or the Windows request, cleared on drop.
pub struct Awake {
    child: Option<std::process::Child>,
    _win: Option<opendtf_win::StayAwake>,
    /// Linux: logind's inhibitor lock (released when closed).
    #[cfg(target_os = "linux")]
    _lock: Option<std::os::fd::OwnedFd>,
}

/// Linux: the "keep awake not available" line is logged once.
#[cfg(target_os = "linux")]
static LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Linux: logind's (or elogind's) sleep inhibitor, as a file descriptor.
#[cfg(target_os = "linux")]
fn logind_inhibit() -> Result<std::os::fd::OwnedFd, String> {
    let bus = rune_dbus::Connection::system_timeout(Duration::from_secs(2))
        .map_err(|e| format!("no system bus ({e})"))?;
    if !bus.unix_fd_supported() {
        return Err("the system bus doesn't pass file descriptors".into());
    }
    bus.call::<_, std::os::fd::OwnedFd>(
        Some("org.freedesktop.login1"),
        "/org/freedesktop/login1",
        Some("org.freedesktop.login1.Manager"),
        "Inhibit",
        &INHIBIT,
        Duration::from_secs(5),
    )
    .map_err(|e| format!("logind refused ({e})"))
}

/// The inhibitor request: what, who, why, mode.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub const INHIBIT: (&str, &str, &str, &str) =
    ("sleep", "OpenDTF", "Scheduled printer maintenance", "block");

#[cfg_attr(target_os = "linux", allow(dead_code))]
fn quiet(mut c: std::process::Command) -> Option<std::process::Child> {
    c.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()
}

impl Awake {
    // On Linux the logind block is the function's tail once the other
    // platforms' code is compiled out, so its `return`s look needless there.
    #[allow(clippy::needless_return)]
    fn hold() -> Option<Awake> {
        if cfg!(windows) {
            return opendtf_win::StayAwake::hold().map(|w| Awake {
                child: None,
                _win: Some(w),
                #[cfg(target_os = "linux")]
                _lock: None,
            });
        }
        #[cfg(target_os = "linux")]
        {
            match logind_inhibit() {
                Ok(fd) => {
                    return Some(Awake {
                        child: None,
                        _win: None,
                        _lock: Some(fd),
                    });
                }
                Err(e) => {
                    if !LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                        crate::support::info(format!("keep awake not available: {e}"));
                    }
                    return None;
                }
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let pid = std::process::id().to_string();
            if !cfg!(target_os = "macos") {
                return None;
            }
            let mut c = std::process::Command::new("/usr/bin/caffeinate");
            c.args(["-i", "-w", &pid]);
            Some(Awake {
                child: Some(quiet(c)?),
                _win: None,
            })
        }
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// CI (`--self-test-keep-awake [seconds]`): hold the sleep block for a
/// few seconds (default 5) and let go, as a schedule window does. Prints
/// what happened; exit 0 when it held.
pub fn self_test_cli(args: &[String]) -> i32 {
    let secs: u64 = args.first().and_then(|a| a.parse().ok()).unwrap_or(5);
    match Awake::hold() {
        Some(a) => {
            println!("keep awake: held for {secs} s");
            std::thread::sleep(Duration::from_secs(secs));
            drop(a);
            println!("keep awake: released");
            0
        }
        None => {
            #[cfg(target_os = "linux")]
            if let Err(e) = logind_inhibit() {
                println!("keep awake: not available: {e}");
            }
            println!("keep awake: couldn't hold");
            1
        }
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
        opendtf_win::on_battery().unwrap_or(false)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        linux_on_battery(std::path::Path::new("/sys/class/power_supply"))
    }
}

/// `pmset -g batt`: "Now drawing from 'Battery Power'".
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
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

    /// logind's Inhibit: block sleep, as OpenDTF, with a reason a person
    /// reads in `systemd-inhibit --list`.
    #[test]
    fn the_inhibitor_asks_logind_to_block_sleep() {
        assert_eq!(INHIBIT.0, "sleep");
        assert_eq!(INHIBIT.1, "OpenDTF");
        assert_eq!(INHIBIT.3, "block");
        assert!(!INHIBIT.2.is_empty());
    }

    /// Windows: holding and releasing the request never hangs.
    #[cfg(windows)]
    #[test]
    fn the_windows_keep_awake_holds_and_releases() {
        let _ = on_battery();
        let a = Awake::hold().expect("Windows accepted the request");
        std::thread::sleep(Duration::from_millis(200));
        drop(a);
    }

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
