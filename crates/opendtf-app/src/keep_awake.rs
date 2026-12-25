//! Settings › Maintenance › "Keep this computer awake for schedules": from
//! [`AHEAD_SECS`] before a scheduled run until it's done, the computer doesn't
//! go to sleep (the screen still can). On battery power, a notice warns that
//! a run may not happen.
//!
//! macOS: `caffeinate -i -w <pid>`; Windows: a hidden PowerShell that holds
//! `SetThreadExecutionState` until OpenDTF ends (OpenDTF itself has no unsafe
//! code); Linux: `systemd-inhibit --what=sleep` around a sleeping child.

use std::time::{Duration, Instant};

use crate::State;

/// Stay awake from this long before a run.
pub const AHEAD_SECS: i64 = 30 * 60;
/// Warn about battery power when a run is due within this long.
pub const BATTERY_AHEAD_SECS: i64 = 12 * 3600;
/// How often the window and the power source are checked.
pub const CHECK_EVERY: Duration = Duration::from_secs(30);

/// Windows: keeps the system awake while it runs and ends with OpenDTF
/// (`{pid}`). ES_CONTINUOUS | ES_SYSTEM_REQUIRED = 2147483649.
pub const AWAKE_PS: &str = "$ErrorActionPreference='Stop'; \
Add-Type -Namespace OpenDtf -Name Power -MemberDefinition '[DllImport(\"kernel32.dll\")] public static extern uint SetThreadExecutionState(uint flags);'; \
[void][OpenDtf.Power]::SetThreadExecutionState([uint32]2147483649); \
while (Get-Process -Id {pid} -ErrorAction SilentlyContinue) { Start-Sleep -Seconds 20 }";

/// Windows: the first battery's status, or `none`.
pub const BATTERY_PS: &str = "$ErrorActionPreference='SilentlyContinue'; \
$b = Get-CimInstance Win32_Battery | Select-Object -First 1; \
if ($b) { $b.BatteryStatus } else { 'none' }";

/// `Win32_Battery.BatteryStatus`: 1 discharging, 4 low and 5 critical are
/// on battery power; 2 (AC) and the charging states are not.
pub fn parse_battery_status(out: &str) -> bool {
    matches!(out.trim(), "1" | "4" | "5")
}

/// The sleep block while it is held: a helper process, ended on drop.
pub struct Awake {
    child: Option<std::process::Child>,
}

fn quiet(mut c: std::process::Command) -> Option<std::process::Child> {
    c.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()
}

impl Awake {
    fn hold() -> Option<Awake> {
        let pid = std::process::id().to_string();
        let child = if cfg!(target_os = "macos") {
            let mut c = std::process::Command::new("/usr/bin/caffeinate");
            c.args(["-i", "-w", &pid]);
            quiet(c)
        } else if cfg!(windows) {
            let mut c = crate::driver::powershell();
            c.args([
                "-EncodedCommand",
                &crate::usb_ports::encoded(&AWAKE_PS.replace("{pid}", &pid)),
            ]);
            quiet(c)
        } else {
            let mut c = std::process::Command::new("systemd-inhibit");
            c.args([
                "--what=sleep",
                "--who=OpenDTF",
                "--why=Scheduled printer maintenance",
                "--mode=block",
                "sleep",
                "86400",
            ]);
            quiet(c)
        }?;
        Some(Awake { child: Some(child) })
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
        windows_on_battery()
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        linux_on_battery(std::path::Path::new("/sys/class/power_supply"))
    }
}

/// Windows (compiled everywhere, so every build type-checks it): the
/// battery's status by PowerShell, at most every 5 minutes.
#[cfg_attr(not(windows), allow(dead_code))]
fn windows_on_battery() -> bool {
    use std::sync::Mutex;
    static LAST: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, v)) = *last
        && at.elapsed() < Duration::from_secs(300)
    {
        return v;
    }
    let v = crate::driver::powershell()
        .args(["-EncodedCommand", &crate::usb_ports::encoded(BATTERY_PS)])
        .output()
        .ok()
        .is_some_and(|o| parse_battery_status(&String::from_utf8_lossy(&o.stdout)));
    *last = Some((Instant::now(), v));
    v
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
    fn windows_battery_status_reads_discharging_only() {
        assert!(parse_battery_status("1\r\n"));
        assert!(parse_battery_status("4"));
        assert!(!parse_battery_status("2"));
        assert!(!parse_battery_status("6"), "charging");
        assert!(!parse_battery_status("none"), "a desktop");
    }

    /// The Windows helpers parse, start and stop.
    #[cfg(windows)]
    #[test]
    fn the_windows_keep_awake_scripts_parse_and_run() {
        let scripts = [
            ("awake", AWAKE_PS.replace("{pid}", "1")),
            ("battery", BATTERY_PS.to_string()),
        ];
        for (name, script) in scripts {
            let check = format!(
                "$e = $null; [void][System.Management.Automation.Language.Parser]::ParseInput([Text.Encoding]::Unicode.GetString([Convert]::FromBase64String('{}')), [ref]$null, [ref]$e); $e.Count",
                crate::usb_ports::encoded(&script)
            );
            let out = crate::driver::powershell()
                .args(["-Command", &check])
                .output()
                .unwrap();
            assert_eq!(
                String::from_utf8_lossy(&out.stdout).trim(),
                "0",
                "{name} has parse errors"
            );
        }
        let _ = on_battery();
        let a = Awake::hold().expect("the keep-awake helper starts");
        std::thread::sleep(Duration::from_secs(3));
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
