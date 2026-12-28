//! Support: a small rotating log, the support bundle and the "Report a
//! problem" link.
//!
//! The log lives in `<settings>/logs/opendtf.log` and rotates at
//! [`MAX_BYTES`], keeping [`KEEP`] files. It records start-up timings,
//! printer and print events, errors and panics. Every line goes through
//! [`Redactor::redact`] before it is written: no user or home folder names,
//! no paths outside the app's own folder, no file or job names (quoted
//! names become `<name>`), no e-mail addresses. Image contents are never
//! logged.
//!
//! Nothing is ever sent anywhere: Help → Export support bundle… writes a ZIP
//! the user chooses to attach, and Help → Report a problem… only opens the
//! GitHub new-issue page in the browser with the version filled in.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use crate::State;

/// The current log file's name (older ones: `opendtf.1.log`, …).
pub const LOG_FILE: &str = "opendtf.log";
/// A log file rotates when it grows past this.
pub const MAX_BYTES: u64 = 512 * 1024;
/// Log files kept: the current one and `KEEP - 1` older ones.
pub const KEEP: usize = 4;
/// Documentation, release notes and support live on the website
/// (opendtf.dev); GitHub is for downloads and contributing.
///
/// How to report a problem, for shop owners: what to attach and what to
/// check, then on to GitHub issues (the project's tracker).
pub const SUPPORT_URL: &str = "https://opendtf.dev/support";
/// No warranty, no liability (AGPL v3 sections 15 and 16).
pub const DISCLAIMER_URL: &str = "https://opendtf.dev/docs/disclaimer";
/// All release notes.
pub const RELEASES_URL: &str = "https://opendtf.dev/releases";

/// One release's notes on the website (`tag` like "v1.9.0").
pub fn release_notes_url(tag: &str) -> String {
    format!("{RELEASES_URL}/{tag}")
}

/// The tag in a GitHub release page link (".../releases/tag/v1.9.0"), or
/// "v" + `version` when the link isn't one.
pub fn release_tag(html_url: &str, version: &str) -> String {
    match html_url.rsplit_once("/releases/tag/") {
        Some((_, t)) if !t.is_empty() && !t.contains('/') => t.to_string(),
        _ => format!("v{}", version.trim_start_matches('v')),
    }
}

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// `<settings>/logs`.
pub fn log_dir(settings: &Path) -> PathBuf {
    settings.join("logs")
}

/// The `n`-th log file (0 = the current one).
pub fn log_path(dir: &Path, n: usize) -> PathBuf {
    if n == 0 {
        dir.join(LOG_FILE)
    } else {
        dir.join(format!("opendtf.{n}.log"))
    }
}

// ── redaction ──────────────────────────────────────────────────────────

/// Takes personal details out of a log line.
#[derive(Debug, Clone, Default)]
pub struct Redactor {
    /// The app's settings folder: paths inside it are kept as `<app>/…`.
    pub app: Option<String>,
    /// The home folder and the user's login name.
    pub home: Option<String>,
    pub user: Option<String>,
}

impl Redactor {
    /// For this machine: the settings folder, `$HOME` and the login name.
    pub fn for_app(app: Option<&Path>) -> Self {
        let var = |k: &str| std::env::var(k).ok().filter(|v| v.len() >= 2);
        Self {
            app: app.map(|p| p.display().to_string()),
            home: var("HOME").or_else(|| var("USERPROFILE")),
            user: var("USER").or_else(|| var("USERNAME")),
        }
    }

    pub fn redact(&self, line: &str) -> String {
        let mut s = line.to_string();
        if let Some(app) = &self.app {
            s = s.replace(app.as_str(), "<app>");
        }
        let s = quoted_names(&s);
        let s = s
            .split_inclusive(char::is_whitespace)
            .map(redact_token)
            .collect::<String>();
        let mut s = s;
        if let Some(h) = &self.home {
            s = s.replace(h.as_str(), "<home>");
        }
        if let Some(u) = &self.user {
            s = replace_word(&s, u, "<user>");
        }
        s
    }
}

/// Text between curly quotes (“…”, ‘…’) and straight double quotes is a
/// file, job or design name: `<name>`.
fn quoted_names(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some((i, open)) = rest
        .char_indices()
        .find(|(_, c)| matches!(c, '“' | '‘' | '"'))
    {
        let close = match open {
            '“' => '”',
            '‘' => '’',
            _ => '"',
        };
        let after = &rest[i + open.len_utf8()..];
        match after.find(close) {
            Some(j) => {
                out.push_str(&rest[..i]);
                out.push(open);
                out.push_str("<name>");
                out.push(close);
                rest = &after[j + close.len_utf8()..];
            }
            None => break,
        }
    }
    out.push_str(rest);
    out
}

/// One whitespace-separated token: a path becomes `<path>` (its extension
/// kept), an e-mail address `<email>`. `<app>/…` paths stay.
fn redact_token(tok: &str) -> String {
    let core_start = tok
        .find(|c: char| !matches!(c, '(' | '[' | '{' | '\'' | '`' | '='))
        .unwrap_or(tok.len());
    let trail = tok
        .trim_end()
        .trim_end_matches([',', ';', ')', ']', '}', '.', ':', '\'', '`', '!', '?'])
        .len()
        .max(core_start);
    let (lead, core, tail) = (&tok[..core_start], &tok[core_start..trail], &tok[trail..]);
    let core = match core.find('=') {
        // key=/some/path
        Some(eq) if looks_like_path(&core[eq + 1..]) => {
            format!("{}={}", &core[..eq], path_mark(&core[eq + 1..]))
        }
        _ if looks_like_path(core) => path_mark(core),
        _ if looks_like_email(core) => "<email>".to_string(),
        _ => core.to_string(),
    };
    format!("{lead}{core}{tail}")
}

fn looks_like_path(t: &str) -> bool {
    if t.starts_with("<app>") || t.len() < 2 {
        return false;
    }
    let b = t.as_bytes();
    let unix = t.starts_with('/') && t[1..].contains('/');
    let tilde = t.starts_with("~/");
    let drive =
        b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/');
    let unc = t.starts_with("\\\\");
    let file_url = t.starts_with("file:");
    unix || tilde || drive || unc || file_url
}

fn looks_like_email(t: &str) -> bool {
    match t.split_once('@') {
        Some((a, b)) => {
            !a.is_empty() && b.contains('.') && !b.starts_with('.') && !b.ends_with('.')
        }
        None => false,
    }
}

/// `<path>` with the file's extension, when it has a short one.
fn path_mark(p: &str) -> String {
    let name = p.rsplit(['/', '\\']).next().unwrap_or("");
    match name.rsplit_once('.') {
        Some((stem, ext))
            if !stem.is_empty()
                && (1..=5).contains(&ext.len())
                && ext.chars().all(|c| c.is_ascii_alphanumeric()) =>
        {
            format!("<path>.{}", ext.to_ascii_lowercase())
        }
        _ => "<path>".to_string(),
    }
}

/// Replace `word` where it stands alone (not inside a longer word).
fn replace_word(s: &str, word: &str, with: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find(word) {
        let before = rest[..i].chars().next_back();
        let after = rest[i + word.len()..].chars().next();
        let alone = before.is_none_or(|c| !c.is_alphanumeric())
            && after.is_none_or(|c| !c.is_alphanumeric());
        out.push_str(&rest[..i]);
        out.push_str(if alone { with } else { word });
        rest = &rest[i + word.len()..];
    }
    out.push_str(rest);
    out
}

// ── the log ────────────────────────────────────────────────────────────

struct Logger {
    dir: PathBuf,
    redactor: Redactor,
}

static LOG: Mutex<Option<Logger>> = Mutex::new(None);
static STARTED: OnceLock<Instant> = OnceLock::new();

/// When the app started (for the start-up timings).
pub fn started() -> Instant {
    *STARTED.get_or_init(Instant::now)
}

/// Rotate `dir`'s log when the current file is past `max` bytes: the
/// current one becomes `.1`, `.1` becomes `.2`, …; at most `keep` files.
pub fn rotate(dir: &Path, max: u64, keep: usize) {
    let cur = log_path(dir, 0);
    if fs::metadata(&cur).map_or(true, |m| m.len() < max) {
        return;
    }
    let keep = keep.max(1);
    let _ = fs::remove_file(log_path(dir, keep - 1));
    for n in (0..keep - 1).rev() {
        let _ = fs::rename(log_path(dir, n), log_path(dir, n + 1));
    }
}

/// Append one line (redacted) to the log in `dir`, rotating first.
pub fn append(dir: &Path, redactor: &Redactor, level: &str, msg: &str) {
    if fs::create_dir_all(dir).is_err() {
        return;
    }
    rotate(dir, MAX_BYTES, KEEP);
    let line = redactor.redact(msg).replace(['\n', '\r'], " ⏎ ");
    if let Ok(mut f) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path(dir, 0))
    {
        let _ = writeln!(f, "{} {level:<5} {line}", timestamp(SystemTime::now()));
    }
}

/// Start logging into `<settings>/logs` and record panics there. Headless
/// renders and tests (no settings folder) log nothing.
pub fn init(settings: Option<&Path>) {
    started();
    let Some(dir) = settings else { return };
    let redactor = Redactor::for_app(Some(dir));
    if let Ok(mut l) = LOG.lock() {
        *l = Some(Logger {
            dir: log_dir(dir),
            redactor,
        });
    }
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "(no message)".into());
        let at = info
            .location()
            .map(|l| format!(" at {}:{}", l.file(), l.line()))
            .unwrap_or_default();
        let thread = std::thread::current()
            .name()
            .unwrap_or("unnamed")
            .to_string();
        error(format!("panic on thread {thread}: {msg}{at}"));
        prev(info);
    }));
    info(format!(
        "OpenDTF {VERSION} starting on {} ({})",
        os_version(),
        std::env::consts::ARCH
    ));
}

fn write(level: &str, msg: &str) {
    // Never panic here (this runs inside the panic hook too).
    if let Ok(l) = LOG.try_lock()
        && let Some(l) = l.as_ref()
    {
        append(&l.dir, &l.redactor, level, msg);
    }
}

pub fn info(msg: impl AsRef<str>) {
    write("INFO", msg.as_ref());
}

pub fn warn(msg: impl AsRef<str>) {
    write("WARN", msg.as_ref());
}

pub fn error(msg: impl AsRef<str>) {
    write("ERROR", msg.as_ref());
}

/// `2026-12-20 14:03:05Z` (UTC).
pub fn timestamp(t: SystemTime) -> String {
    let secs = t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
    let (y, m, d) = civil(secs.div_euclid(86_400));
    let s = secs.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}Z",
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}

/// The support bundle's file name with the date and time (UTC), so two
/// bundles from one day don't collide: "OpenDTF support 2026-12-27 14-05.zip".
pub fn bundle_file_name(stamp: &str) -> String {
    format!(
        "OpenDTF support {} {}-{}.zip",
        &stamp[..10],
        &stamp[11..13],
        &stamp[14..16]
    )
}

/// Days since 1970-01-01 → (year, month, day).
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

// ── what happens in the app ───────────────────────────────────────────

/// A short name for the printer's state, for the log and the bundle.
pub fn link_label(l: &crate::device::Link) -> String {
    use crate::device::Link;
    match l {
        Link::Absent => "not connected".into(),
        Link::Checking => "checking".into(),
        Link::Ready => "ready".into(),
        Link::NeedScript => "needs start-up".into(),
        Link::NeedModel => "waiting for the printer model to be chosen".into(),
        Link::Unverified(r) => format!("unverified status {r}"),
        Link::NotReady(r) => format!("not finished its own start-up after 120 s ({r})"),
        Link::InUse => "in use by another program".into(),
        Link::Busy => "busy (its own routine)".into(),
        Link::Starting { .. } => "starting".into(),
        Link::Failed(e) => format!("start-up failed: {e}"),
    }
}

/// What [`observe`] saw last.
#[derive(Default, PartialEq, Clone)]
struct Seen {
    link: String,
    model: Option<String>,
    phase: Option<String>,
    banner: Option<String>,
    message: Option<String>,
    stop: Option<String>,
    queue_running: bool,
    first_poll: bool,
}

thread_local! {
    static SEEN: std::cell::RefCell<Seen> = std::cell::RefCell::new(Seen::default());
}

/// Called from the app's poll: log printer, print and queue changes,
/// errors and status messages (each once, when it changes).
pub fn observe(s: &State) {
    SEEN.with(|seen| {
        let mut seen = seen.borrow_mut();
        if !seen.first_poll {
            seen.first_poll = true;
            info(format!(
                "start-up: first update {} ms after launch",
                started().elapsed().as_millis()
            ));
        }
        let link = link_label(&s.link);
        if link != seen.link {
            info(format!("printer: {link}"));
            seen.link = link;
        }
        if s.usb != seen.model {
            match &s.usb {
                Some(_) => info(format!("printer on USB: {}", s.printer_name())),
                None => info("printer left USB"),
            }
            seen.model = s.usb.clone();
        }
        let phase = s.print_flow.phase().map(|p| p.label().to_string());
        if phase != seen.phase {
            match &phase {
                Some(p) => info(format!("print: {p}")),
                None => info("print: idle"),
            }
            seen.phase = phase;
        }
        if s.banner != seen.banner {
            if let Some(b) = &s.banner {
                error(format!("{}: {b}", s.banner_title));
            }
            seen.banner = s.banner.clone();
        }
        let stop = s.jobs.stop.as_ref().map(|st| st.reason.clone());
        if stop != seen.stop {
            if let Some(r) = &stop {
                warn(format!("queue stopped: {r}"));
            }
            seen.stop = stop;
        }
        let running = s.jobs.armed;
        if running != seen.queue_running {
            info(format!(
                "queue {} ({} waiting)",
                if running { "started" } else { "not running" },
                s.jobs.waiting_count()
            ));
            seen.queue_running = running;
        }
        if s.message != seen.message {
            if let Some(m) = &s.message {
                info(format!("status: {m}"));
            }
            seen.message = s.message.clone();
        }
    });
}

// ── the OS ─────────────────────────────────────────────────────────────

/// "macOS 15.2", "Windows 10.0.26100", "Ubuntu 24.04.1 LTS" (once).
pub fn os_version() -> String {
    static V: OnceLock<String> = OnceLock::new();
    V.get_or_init(|| {
        let run = |cmd: &str, args: &[&str]| {
            std::process::Command::new(cmd)
                .args(args)
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .filter(|s| !s.is_empty())
        };
        let v = match std::env::consts::OS {
            "macos" => run("sw_vers", &["-productVersion"]).map(|v| format!("macOS {v}")),
            "windows" => run("cmd", &["/C", "ver"]).map(|v| {
                v.trim_start_matches("Microsoft Windows")
                    .trim()
                    .trim_matches(['[', ']'])
                    .replace("Version", "Windows")
                    .trim()
                    .to_string()
            }),
            "linux" => fs::read_to_string("/etc/os-release").ok().and_then(|t| {
                t.lines()
                    .find_map(|l| l.strip_prefix("PRETTY_NAME="))
                    .map(|v| v.trim_matches('"').to_string())
            }),
            _ => None,
        };
        v.unwrap_or_else(|| std::env::consts::OS.to_string())
    })
    .clone()
}

// ── Report a problem ───────────────────────────────────────────────────

impl State {
    /// Help → Report a problem…: the website's support page, which explains
    /// the support bundle and leads on to GitHub issues (the tracker).
    /// Nothing about this computer goes into the link: the bundle carries it.
    pub fn report_problem(&mut self, tx: &mut rune::Tx) {
        info("help: report a problem opened");
        if tx.open_url(SUPPORT_URL).is_err() {
            self.message = Some(format!(
                "Couldn't open the browser. Report problems at {SUPPORT_URL}"
            ));
        }
    }

    /// Help → Printable care checklist: a one-page checklist in the browser,
    /// ready to print (from the temp folder, rewritten each time).
    pub fn open_care_checklist(&mut self, tx: &mut rune::Tx) {
        let p = std::env::temp_dir().join("OpenDTF care checklist.html");
        if let Err(e) = std::fs::write(&p, CHECKLIST_HTML) {
            self.message = Some(format!("Couldn't write the checklist: {e}"));
            return;
        }
        info("help: care checklist opened");
        if tx.open_url(&file_url(&p)).is_err() {
            self.message = Some(format!("Couldn't open the checklist: {}", p.display()));
        }
    }

    /// Help → Export support bundle…: choose where, then write the ZIP.
    pub fn export_support_bundle(&mut self, tx: &mut rune::Tx) {
        let day = timestamp(SystemTime::now());
        let options = rune::FileDialogOptions {
            title: "Export support bundle".into(),
            file_name: Some(bundle_file_name(&day)),
            filters: vec![("ZIP archive".into(), vec!["zip".into()])],
            ..Default::default()
        };
        tx.save_file(options, |s: &mut State, result, _| match result {
            Ok(Some(p)) => {
                let p = if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) {
                    p
                } else {
                    p.with_extension("zip")
                };
                let zip = s.support_bundle();
                match crate::project::write_atomic(&p, &zip) {
                    Ok(()) => {
                        info("help: support bundle exported");
                        s.message = Some(
                            "Saved the support bundle. Attach it to your report: nothing is sent \
                             automatically."
                                .into(),
                        );
                    }
                    Err(e) => s.message = Some(e),
                }
            }
            Ok(None) => {}
            Err(e) => s.message = Some(format!("Save dialog failed: {e}")),
        });
    }

    /// The support bundle: the logs, the app and OS version, the printer's
    /// state and the preferences, all without personal details.
    pub fn support_bundle(&self) -> Vec<u8> {
        let settings = crate::project::settings_dir();
        let r = Redactor::for_app(settings.as_deref());
        let mut files: Vec<(String, Vec<u8>)> =
            vec![("system.txt".into(), self.system_report().into_bytes())];
        if let Some(dir) = &settings {
            let logs = log_dir(dir);
            for n in (0..KEEP).rev() {
                if let Ok(t) = fs::read_to_string(log_path(&logs, n)) {
                    let t: String = t.lines().map(|l| r.redact(l) + "\n").collect();
                    files.push((
                        format!(
                            "logs/{}",
                            log_path(&logs, n).file_name().unwrap().to_string_lossy()
                        ),
                        t.into_bytes(),
                    ));
                }
            }
            if let Ok(t) = fs::read_to_string(crate::prefs::Prefs::path(dir))
                && let Ok(v) = serde_json::from_str::<serde_json::Value>(&t)
            {
                let v = redact_json(v, &r);
                if let Ok(t) = serde_json::to_string_pretty(&v) {
                    files.push(("settings/preferences.json".into(), t.into_bytes()));
                }
            }
        }
        // The printer profile (the measured carriage travel).
        if let Some(path) = opendtf_protocol::profile::PrinterProfile::default_path()
            && let Ok(t) = fs::read_to_string(path)
        {
            let t: String = t.lines().map(|l| r.redact(l) + "\n").collect();
            files.push(("settings/printer.toml".into(), t.into_bytes()));
        }
        zip_stored(&files)
    }

    /// `system.txt`: versions, the printer, the queue, a few settings.
    pub fn system_report(&self) -> String {
        let p = &self.prefs.prefs;
        let mut t = String::new();
        let mut line = |k: &str, v: String| t.push_str(&format!("{k}: {v}\n"));
        line("OpenDTF", VERSION.into());
        line("OS", os_version());
        line("Architecture", std::env::consts::ARCH.into());
        line("Written", timestamp(SystemTime::now()));
        line(
            "Running for",
            format!("{} s", started().elapsed().as_secs()),
        );
        line(
            "Printer",
            if self.usb.is_some() {
                self.printer_name()
            } else {
                "none on USB".into()
            },
        );
        line(
            "Printer profile",
            match p.printer_model {
                Some(m) => {
                    let pr = m.printer();
                    format!(
                        "{} ({}, {} {}, {}{})",
                        pr.name,
                        pr.status.label(),
                        m.key(),
                        pr.version,
                        if pr.source.is_some() {
                            "from a file"
                        } else {
                            "built in"
                        },
                        if self.needs_confirm(m) {
                            ", not confirmed yet"
                        } else {
                            ""
                        }
                    )
                }
                None => "not chosen".into(),
            },
        );
        {
            let (profile, _) = opendtf_protocol::profile::PrinterProfile::load();
            line(
                "Carriage travel",
                format!(
                    "{} counts ({})",
                    profile.effective_max_travel(),
                    if profile.max_travel != opendtf_protocol::motion::DEFAULT_MAX_TRAVEL {
                        "measured"
                    } else {
                        "not measured"
                    }
                ),
            );
        }
        line(
            "Printer state",
            Redactor::for_app(None).redact(&link_label(&self.link)),
        );
        line(
            "Print",
            self.print_flow
                .phase()
                .map_or("idle".into(), |p| p.label().to_string()),
        );
        line(
            "Queue",
            format!(
                "{} waiting, {} {}, {} in the history",
                self.jobs.waiting_count(),
                if self.jobs.armed {
                    "running"
                } else {
                    "not running"
                },
                if self.jobs.stop.is_some() {
                    "stopped"
                } else {
                    "no stop"
                },
                self.jobs.history.len()
            ),
        );
        line("Theme", p.theme.name().into());
        line(
            "Hot folder",
            if p.hot_folder.on { "on" } else { "off" }.into(),
        );
        line(
            "Sheet",
            format!("{:.0} mm roll, {} items", self.roll_mm, self.items.len()),
        );
        t
    }
}

/// Every string in the settings JSON goes through the redactor; the hot
/// folder and recent paths are left out entirely.
/// Settings that are a shop's business, left out of support bundles whole.
const BUSINESS_KEYS: [&str; 2] = ["pricing", "proof"];

fn redact_json(v: serde_json::Value, r: &Redactor) -> serde_json::Value {
    use serde_json::Value;
    match v {
        Value::String(s) => Value::String(r.redact(&s)),
        Value::Array(a) => Value::Array(a.into_iter().map(|v| redact_json(v, r)).collect()),
        Value::Object(o) => Value::Object(
            o.into_iter()
                .map(|(k, v)| {
                    let v = if k == "folder" || k.contains("path") || k.contains("recent_projects")
                    {
                        Value::String("<path>".into())
                    } else if BUSINESS_KEYS.contains(&k.as_str()) {
                        // Prices, the shop's name and proof notes are the
                        // shop's business, and a bundle may go into a
                        // public issue: they never leave this computer.
                        Value::String("<removed>".into())
                    } else if k == "name" {
                        // Names people typed (a maintenance schedule's).
                        Value::String("<name>".into())
                    } else {
                        redact_json(v, r)
                    };
                    (k, v)
                })
                .collect(),
        ),
        v => v,
    }
}

// ── a minimal ZIP writer (stored, no compression) ─────────────────────

fn crc32(data: &[u8]) -> u32 {
    static TABLE: OnceLock<[u32; 256]> = OnceLock::new();
    let t = TABLE.get_or_init(|| {
        let mut t = [0u32; 256];
        for (i, e) in t.iter_mut().enumerate() {
            let mut c = i as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    0xedb8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
            *e = c;
        }
        t
    });
    !data.iter().fold(!0u32, |c, &b| {
        t[((c ^ b as u32) & 0xff) as usize] ^ (c >> 8)
    })
}

/// A ZIP archive of `(name, bytes)`, stored without compression.
pub fn zip_stored(files: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in files {
        let (crc, len, n) = (crc32(data), data.len() as u32, name.len() as u16);
        let offset = out.len() as u32;
        let mut local = Vec::new();
        local.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        local.extend_from_slice(&[20, 0, 0, 0x08, 0, 0, 0, 0, 0x21, 0]); // UTF-8 names
        local.extend_from_slice(&crc.to_le_bytes());
        local.extend_from_slice(&len.to_le_bytes());
        local.extend_from_slice(&len.to_le_bytes());
        local.extend_from_slice(&n.to_le_bytes());
        local.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&local);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&[20, 0, 20, 0, 0, 0x08, 0, 0, 0, 0, 0x21, 0]);
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&len.to_le_bytes());
        central.extend_from_slice(&len.to_le_bytes());
        central.extend_from_slice(&n.to_le_bytes());
        central.extend_from_slice(&[0; 8]); // extra, comment, disk, internal attrs
        central.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let (cd_off, cd_len, count) = (out.len() as u32, central.len() as u32, files.len() as u16);
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cd_len.to_le_bytes());
    out.extend_from_slice(&cd_off.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// The printable care checklist (Help menu).
pub const CHECKLIST_HTML: &str = include_str!("checklist.html");

/// `file:///…` for a local path (spaces and backslashes made URL-safe).
pub fn file_url(p: &std::path::Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let s = s
        .replace('%', "%25")
        .replace(' ', "%20")
        .replace('#', "%23");
    if s.starts_with('/') {
        format!("file://{s}")
    } else {
        format!("file:///{s}")
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn the_care_checklist_is_one_page_with_no_unbuilt_steps() {
        let h = CHECKLIST_HTML;
        assert!(h.contains("@page { size: letter"));
        for part in [
            "Every day",
            "Every week",
            "Holiday Mode",
            "After a break",
            "Full maintenance",
        ] {
            assert!(h.contains(part), "{part}");
        }
        assert!(h.contains("I emptied it…"), "the waste bottle step");
    }

    #[test]
    fn file_urls_are_safe_for_spaces_and_windows_paths() {
        assert_eq!(
            file_url(std::path::Path::new("/tmp/OpenDTF care checklist.html")),
            "file:///tmp/OpenDTF%20care%20checklist.html"
        );
        #[cfg(windows)]
        assert_eq!(
            file_url(std::path::Path::new(r"C:\Users\a b\x.html")),
            "file:///C:/Users/a%20b/x.html"
        );
    }

    use super::*;

    fn r() -> Redactor {
        Redactor {
            app: Some("/Users/dana/Library/Application Support/OpenDTF".into()),
            home: Some("/Users/dana".into()),
            user: Some("dana".into()),
        }
    }

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("opendtf-support-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn paths_outside_the_app_folder_are_removed() {
        let r = r();
        assert_eq!(
            r.redact("Couldn't open /Users/dana/Desktop/Smith/logo.png: bad header"),
            "Couldn't open <path>.png: bad header"
        );
        assert_eq!(
            r.redact("saved /Users/dana/Library/Application Support/OpenDTF/queue/3.json"),
            "saved <app>/queue/3.json"
        );
        assert_eq!(
            r.redact(r"read C:\Users\dana\Documents\order.pdf, D:/x/y.tif and \\nas\share\a.zip"),
            "read <path>.pdf, <path>.tif and <path>.zip"
        );
        assert_eq!(r.redact("file=~/Orders/a.svg"), "file=<path>.svg");
        assert_eq!(r.redact("(see /tmp/opendtf/x)"), "(see <path>)");
    }

    #[test]
    fn names_users_and_emails_are_removed() {
        let r = r();
        assert_eq!(
            r.redact("Added 3 items from ‘Smith wedding.zip’."),
            "Added 3 items from ‘<name>’."
        );
        assert_eq!(
            r.redact("Queue paused: “Dana's shirts” stopped at pass 3 of 9"),
            "Queue paused: “<name>” stopped at pass 3 of 9"
        );
        assert_eq!(
            r.redact(r#"job "Spring order" done"#),
            r#"job "<name>" done"#
        );
        assert_eq!(
            r.redact("mail dana.smith@example.com now"),
            "mail <email> now"
        );
        assert_eq!(
            r.redact("user dana logged; danalyst stays"),
            "user <user> logged; danalyst stays"
        );
        // Status words and numbers survive.
        assert_eq!(
            r.redact("printer: ready · status 41/00 · 12.5 ms"),
            "printer: ready · status 41/00 · 12.5 ms"
        );
    }

    #[test]
    fn lines_are_redacted_when_written() {
        let d = temp("write");
        append(
            &d,
            &r(),
            "INFO",
            "status: Opened /Users/dana/Prints/a.odtf.\nnext",
        );
        let t = fs::read_to_string(log_path(&d, 0)).unwrap();
        assert!(
            t.contains("INFO  status: Opened <path>.odtf. ⏎ next"),
            "{t}"
        );
        assert!(!t.contains("dana"));
        assert_eq!(t.lines().count(), 1);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn the_log_rotates_and_keeps_a_few_files() {
        let d = temp("rotate");
        let big = "x".repeat(100);
        // Write past the limit several times over.
        for round in 0..6 {
            fs::write(log_path(&d, 0), format!("round {round} {big}")).unwrap();
            rotate(&d, 50, 3);
        }
        assert!(!log_path(&d, 0).exists(), "rotated away");
        assert!(log_path(&d, 1).exists() && log_path(&d, 2).exists());
        assert!(!log_path(&d, 3).exists(), "only 3 files are kept");
        let newest = fs::read_to_string(log_path(&d, 1)).unwrap();
        assert!(newest.starts_with("round 5"));
        let older = fs::read_to_string(log_path(&d, 2)).unwrap();
        assert!(older.starts_with("round 4"));
        // A small file stays where it is.
        fs::write(log_path(&d, 0), "short").unwrap();
        rotate(&d, 50, 3);
        assert_eq!(fs::read_to_string(log_path(&d, 0)).unwrap(), "short");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn the_bundle_name_has_the_date_and_time() {
        let t = UNIX_EPOCH + std::time::Duration::from_secs(1_798_380_300);
        assert_eq!(timestamp(t), "2026-12-27 14:05:00Z");
        assert_eq!(
            bundle_file_name(&timestamp(t)),
            "OpenDTF support 2026-12-27 14-05.zip"
        );
    }

    #[test]
    fn timestamps_are_utc_dates() {
        assert_eq!(timestamp(UNIX_EPOCH), "1970-01-01 00:00:00Z");
        let t = UNIX_EPOCH + std::time::Duration::from_secs(1_797_768_185);
        assert_eq!(timestamp(t), "2026-12-20 12:03:05Z");
    }

    #[test]
    fn documentation_links_go_to_the_website() {
        for u in [SUPPORT_URL, DISCLAIMER_URL, RELEASES_URL] {
            assert!(
                u.starts_with("https://opendtf.dev/") && !u.ends_with('/'),
                "{u}"
            );
        }
        assert_eq!(
            release_notes_url("v1.9.0"),
            "https://opendtf.dev/releases/v1.9.0"
        );
        assert_eq!(
            release_tag(
                "https://github.com/Astryx-Labs/opendtf/releases/tag/v1.8.6",
                "1.8.6"
            ),
            "v1.8.6"
        );
        assert_eq!(release_tag("", "1.9.0"), "v1.9.0");
    }

    #[test]
    fn the_zip_lists_every_file() {
        let z = zip_stored(&[
            ("system.txt".into(), b"OpenDTF: 1.0.0\n".to_vec()),
            ("logs/opendtf.log".into(), b"line\n".to_vec()),
        ]);
        assert_eq!(&z[..4], b"PK\x03\x04");
        // The end record counts both entries.
        let end = &z[z.len() - 22..];
        assert_eq!(&end[..4], b"PK\x05\x06");
        assert_eq!(u16::from_le_bytes([end[10], end[11]]), 2);
        // The app's own reader opens it.
        let members = opendtf_rip::color::unzip(&z).expect("readable zip");
        assert_eq!(members.len(), 2);
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    }

    #[test]
    fn settings_in_the_bundle_hold_no_paths() {
        let v = serde_json::json!({
            "theme": "light",
            "hot_folder": {"on": true, "folder": "/Users/dana/Hot"},
            "note": "see /Users/dana/x.png",
        });
        let out = redact_json(v, &r()).to_string();
        assert!(!out.contains("dana"), "{out}");
        assert!(out.contains("\"theme\":\"light\""));
    }

    #[test]
    fn prices_shop_details_and_typed_names_never_leave_in_a_bundle() {
        let v = serde_json::json!({
            "pricing": {"per_sq_in": 0.06, "minimum": 3.0, "tiers": [[12, 0.1]]},
            "proof": {"shop": "Dana's Tees", "note": "Thanks, Sam!", "price": true},
            "maint_schedules": [{"name": "Night clean", "on": true}],
            "shirt_sizes": {"groups": [{"sizes": [{"name": "Adult L"}]}]},
            "print_speed": "high",
        });
        let out = redact_json(v, &r()).to_string();
        for private in ["0.06", "Dana", "Sam", "Night clean", "tiers"] {
            assert!(!out.contains(private), "{private} left in: {out}");
        }
        assert!(out.contains("\"pricing\":\"<removed>\""), "{out}");
        assert!(out.contains("\"proof\":\"<removed>\""), "{out}");
        assert!(
            out.contains("\"print_speed\":\"high\""),
            "the rest stays: {out}"
        );
    }
}
