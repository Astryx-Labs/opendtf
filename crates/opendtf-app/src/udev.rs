//! Linux: USB access for the printers without sudo (a udev rule tagging
//! them `uaccess`, so logind gives the signed-in user the device).
//!
//! [`missing`] reads OpenDTF's own rule files (never anyone else's): the
//! app's `/etc/udev/rules.d/60-opendtf.rules` and the packages'
//! `70-opendtf.rules`, and names the USB ids of the built-in printer
//! profiles (the M1630 board, 04b4:00f1; the Epsons' ids) no rule covers.
//! Settings › Printers and the setup's Connect step then offer "Set up USB
//! access…": [`install`] writes the rule for every id through `pkexec`
//! (polkit asks for the password in its own window; no sudo, no terminal),
//! reloads udev and re-applies it to the printers plugged in now. Without
//! pkexec, [`command`] is the one line to run instead.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The rule file the app writes.
pub const RULE_PATH: &str = "/etc/udev/rules.d/60-opendtf.rules";

/// OpenDTF's rule files, the app's and the packages' (the .deb and
/// install.sh put 70-opendtf.rules in one of these).
pub const RULE_FILES: [&str; 5] = [
    RULE_PATH,
    "/etc/udev/rules.d/70-opendtf.rules",
    "/usr/lib/udev/rules.d/70-opendtf.rules",
    "/lib/udev/rules.d/70-opendtf.rules",
    "/usr/local/lib/udev/rules.d/70-opendtf.rules",
];

/// The USB ids of the built-in printer profiles (M1630 board, Epsons).
pub fn required_ids() -> Vec<(u16, u16)> {
    let mut ids: Vec<(u16, u16)> = opendtf_protocol::printers::built_in()
        .iter()
        .map(|p| p.usb)
        .collect();
    if let Ok(p) = opendtf_protocol::escp::check_profile(opendtf_protocol::escp::ET2800) {
        ids.push(p.usb);
    }
    ids.retain(|&(v, _)| v != 0);
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// One rule line for `vid:pid`.
pub fn rule_line((v, p): (u16, u16)) -> String {
    format!(
        "SUBSYSTEM==\"usb\", ATTR{{idVendor}}==\"{v:04x}\", ATTR{{idProduct}}==\"{p:04x}\", \
         TAG+=\"uaccess\", MODE=\"0660\", GROUP=\"plugdev\""
    )
}

/// The whole rule file for `ids`.
pub fn rule_text(ids: &[(u16, u16)]) -> String {
    let mut s = String::from(
        "# OpenDTF: USB access to these printers for the signed-in user, without sudo\n\
         # (written by OpenDTF's \"Set up USB access...\"). The number stays below 73:\n\
         # uaccess tags are applied by 73-seat-late.rules.\n",
    );
    for &id in ids {
        s.push_str(&rule_line(id));
        s.push('\n');
    }
    s
}

/// The `vid:pid` pairs a rule file covers (`ATTR{idVendor}` and
/// `ATTR{idProduct}` on one line with `uaccess` or a `MODE`).
pub fn covered(text: &str) -> Vec<(u16, u16)> {
    let attr = |l: &str, key: &str| -> Option<u16> {
        let at = l.find(&format!("ATTR{{{key}}}==\""))? + key.len() + 9;
        u16::from_str_radix(l.get(at..at + 4)?, 16).ok()
    };
    text.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with('#') && (l.contains("uaccess") || l.contains("MODE=")))
        .filter_map(|l| Some((attr(l, "idVendor")?, attr(l, "idProduct")?)))
        .collect()
}

/// The ids no rule in `files` covers.
pub fn missing_in(files: &[PathBuf], ids: &[(u16, u16)]) -> Vec<(u16, u16)> {
    let mut have = Vec::new();
    for f in files {
        if let Ok(t) = std::fs::read_to_string(f) {
            have.extend(covered(&t));
        }
    }
    ids.iter()
        .copied()
        .filter(|id| !have.contains(id))
        .collect()
}

/// What the Linux rows show: the ids without a rule (checked every few
/// seconds, read only), and how the last setup went.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    pub missing: Vec<(u16, u16)>,
    pub running: bool,
    /// The last setup's outcome, for the row.
    pub note: Option<String>,
}

static STATE: Mutex<Option<(std::time::Instant, Status)>> = Mutex::new(None);

/// The ids without a rule (Linux; always empty elsewhere).
pub fn missing() -> Vec<(u16, u16)> {
    status().missing
}

/// The current status, re-read when older than 5 s.
pub fn status() -> Status {
    if !cfg!(target_os = "linux") {
        return Status::default();
    }
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let stale = g
        .as_ref()
        .is_none_or(|(t, _)| t.elapsed() > std::time::Duration::from_secs(5));
    if stale {
        let files: Vec<PathBuf> = RULE_FILES.iter().map(PathBuf::from).collect();
        let prev = g.take().map(|(_, s)| s).unwrap_or_default();
        *g = Some((
            std::time::Instant::now(),
            Status {
                missing: missing_in(&files, &required_ids()),
                ..prev
            },
        ));
    }
    g.as_ref().map(|(_, s)| s.clone()).unwrap_or_default()
}

fn set(f: impl FnOnce(&mut Status)) {
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = g.take().map(|(_, s)| s).unwrap_or_default();
    f(&mut s);
    // Stale, so the next look reads the files again.
    let now = std::time::Instant::now();
    let then = now
        .checked_sub(std::time::Duration::from_secs(10))
        .unwrap_or(now);
    *g = Some((then, s));
}

/// pkexec's path, when polkit is there.
pub fn pkexec() -> Option<PathBuf> {
    ["/usr/bin/pkexec", "/bin/pkexec", "/usr/local/bin/pkexec"]
        .iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
}

/// The root part, run by pkexec as `sh -c SCRIPT opendtf-udev <rule file>
/// <vendor ids…>` with the rule text on stdin: write it (atomically),
/// reload udev, re-apply the rules to those vendors' plugged-in devices.
pub const SCRIPT: &str = r#"set -e
f="$1"; shift
umask 022
cat > "$f.tmp"
mv -f "$f.tmp" "$f"
udevadm control --reload
for v in "$@"; do udevadm trigger --action=add --subsystem-match=usb --attr-match=idVendor="$v"; done
"#;

/// The arguments after `pkexec` for `ids`.
pub fn pkexec_args(ids: &[(u16, u16)]) -> Vec<String> {
    let mut vendors: Vec<String> = ids.iter().map(|(v, _)| format!("{v:04x}")).collect();
    vendors.dedup();
    let mut a = vec![
        "/bin/sh".to_string(),
        "-c".into(),
        SCRIPT.into(),
        "opendtf-udev".into(),
        RULE_PATH.into(),
    ];
    a.extend(vendors);
    a
}

/// The one command to run without pkexec (it asks for the password).
pub fn command(ids: &[(u16, u16)]) -> String {
    let lines: Vec<String> = ids.iter().map(|&id| rule_line(id)).collect();
    let mut vendors: Vec<String> = ids.iter().map(|(v, _)| format!("{v:04x}")).collect();
    vendors.dedup();
    format!(
        "printf '%s\\n' {} | sudo tee {RULE_PATH} >/dev/null && sudo udevadm control --reload && {}",
        lines
            .iter()
            .map(|l| format!("'{l}'"))
            .collect::<Vec<_>>()
            .join(" "),
        vendors
            .iter()
            .map(|v| format!(
                "sudo udevadm trigger --action=add --subsystem-match=usb --attr-match=idVendor={v}"
            ))
            .collect::<Vec<_>>()
            .join(" && ")
    )
}

/// What pkexec's exit code means.
pub fn pkexec_outcome(code: Option<i32>) -> Result<(), String> {
    match code {
        Some(0) => Ok(()),
        Some(126) => Err("The password prompt was closed; nothing changed.".into()),
        Some(127) => Err("Your system didn't allow it; nothing changed.".into()),
        Some(c) => Err(format!("Setting up USB access stopped (code {c}).")),
        None => Err("Setting up USB access stopped.".into()),
    }
}

/// Write the rule for every built-in printer through pkexec, on a thread;
/// `done` runs after (to redraw). `false` when one already runs or there's
/// no pkexec.
pub fn install(done: impl FnOnce() + Send + 'static) -> bool {
    let Some(pk) = pkexec() else {
        return false;
    };
    let mut started = false;
    set(|s| {
        if !s.running {
            s.running = true;
            s.note = None;
            started = true;
        }
    });
    if !started {
        return false;
    }
    let ids = required_ids();
    let spawned = std::thread::Builder::new()
        .name("opendtf-udev".into())
        .spawn(move || {
            let r = run(&pk, &ids);
            crate::support::info(format!(
                "usb access: {}",
                match &r {
                    Ok(()) => format!("rule written to {RULE_PATH}"),
                    Err(e) => e.clone(),
                }
            ));
            set(|s| {
                s.running = false;
                s.note = Some(match r {
                    Ok(()) => "USB access is set up. If the printer doesn't show up, unplug it and plug it back in.".into(),
                    Err(e) => e,
                });
            });
            done();
        });
    if spawned.is_err() {
        set(|s| s.running = false);
        return false;
    }
    true
}

fn run(pk: &Path, ids: &[(u16, u16)]) -> Result<(), String> {
    use std::io::Write;
    let mut child = std::process::Command::new(pk)
        .args(pkexec_args(ids))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("pkexec didn't start ({e})"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(rule_text(ids).as_bytes())
            .map_err(|e| format!("couldn't hand the rule over ({e})"))?;
    }
    let st = child.wait().map_err(|e| e.to_string())?;
    pkexec_outcome(st.code())
}

/// CI (`--udev print-rules|print-script|print-vendors|check`): the rule
/// text, the root script and its vendor arguments exactly as "Set up USB
/// access…" hands them to pkexec, and the read-only check (exit 0 when
/// every built-in printer is covered, else the missing ids and 1).
pub fn cli(args: &[String]) -> i32 {
    let ids = required_ids();
    match args.first().map(String::as_str) {
        Some("print-rules") => print!("{}", rule_text(&ids)),
        Some("print-script") => print!("{SCRIPT}"),
        Some("print-vendors") => println!("{}", pkexec_args(&ids)[5..].join(" ")),
        Some("check") => {
            let files: Vec<PathBuf> = RULE_FILES.iter().map(PathBuf::from).collect();
            let missing = missing_in(&files, &ids);
            if missing.is_empty() {
                println!("usb access: every built-in printer is covered");
                return 0;
            }
            for (v, p) in missing {
                println!("usb access: no rule for {v:04x}:{p:04x}");
            }
            return 1;
        }
        _ => {
            println!("usage: --udev print-rules|print-script|print-vendors|check");
            return 2;
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_built_in_printer_gets_a_rule() {
        let ids = required_ids();
        assert!(ids.contains(&(0x04b4, 0x00f1)), "{ids:?}");
        assert!(ids.contains(&(0x04b8, 0x1187)), "{ids:?}");
        let text = rule_text(&ids);
        assert_eq!(covered(&text), ids);
        assert!(text.contains(
            "SUBSYSTEM==\"usb\", ATTR{idVendor}==\"04b4\", ATTR{idProduct}==\"00f1\", \
             TAG+=\"uaccess\", MODE=\"0660\", GROUP=\"plugdev\""
        ));
    }

    #[test]
    fn the_packaged_rule_counts_and_comments_dont() {
        let pkg = include_str!("../../../packaging/linux/70-opendtf.rules");
        assert_eq!(covered(pkg), vec![(0x04b4, 0x00f1)]);
        assert!(
            covered("# ATTR{idVendor}==\"04b4\", ATTR{idProduct}==\"00f1\", MODE=\"0660\"")
                .is_empty()
        );
        assert!(covered("SUBSYSTEM==\"usb\", ATTR{idVendor}==\"zz\"").is_empty());
    }

    #[test]
    fn only_the_uncovered_ids_are_missing() {
        let d = std::env::temp_dir().join(format!("opendtf-udev-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let pkg = d.join("70-opendtf.rules");
        std::fs::write(
            &pkg,
            include_str!("../../../packaging/linux/70-opendtf.rules"),
        )
        .unwrap();
        let ids = [(0x04b4, 0x00f1), (0x04b8, 0x1187)];
        let files = [d.join("60-opendtf.rules"), pkg];
        assert_eq!(missing_in(&files, &ids), vec![(0x04b8, 0x1187)]);
        std::fs::write(&files[0], rule_text(&ids)).unwrap();
        assert!(missing_in(&files, &ids).is_empty());
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn pkexec_runs_one_fixed_script() {
        let a = pkexec_args(&[(0x04b4, 0x00f1), (0x04b8, 0x1187)]);
        assert_eq!(&a[..2], ["/bin/sh", "-c"]);
        assert_eq!(a[2], SCRIPT);
        assert_eq!(a[4], RULE_PATH);
        assert_eq!(&a[5..], ["04b4", "04b8"]);
        // Only our file, then udev.
        assert!(SCRIPT.contains("mv -f \"$f.tmp\" \"$f\""));
        assert!(SCRIPT.contains("udevadm control --reload"));
        assert!(!SCRIPT.contains("rm "));
        assert_eq!(pkexec_outcome(Some(0)), Ok(()));
        assert!(
            pkexec_outcome(Some(126))
                .unwrap_err()
                .contains("nothing changed")
        );
        let c = command(&[(0x04b4, 0x00f1)]);
        assert!(c.contains("sudo tee /etc/udev/rules.d/60-opendtf.rules"));
        assert!(c.contains("--attr-match=idVendor=04b4"));
    }

    #[test]
    fn elsewhere_nothing_is_missing() {
        if !cfg!(target_os = "linux") {
            assert!(missing().is_empty());
            assert_eq!(status(), Status::default());
        }
    }
}
