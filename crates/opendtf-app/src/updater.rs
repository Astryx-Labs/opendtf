//! Automatic updates: download a newer release in the background, verify
//! it (see [`crate::update_verify`]), and install it when OpenDTF quits or
//! restarts, never while the printer is busy (see [`crate::update_install`]).
//!
//! Only with Settings › Updates' "Check for updates" and "Install updates
//! automatically" both on, a real signing key in this build and an install
//! that can replace itself; otherwise the newer release is only announced,
//! as before. Releases go by the update check's channel rule (stable for
//! stable users, release candidates too for release-candidate users), never
//! older than the running one, never one the user skipped.
//!
//! Downloads run over OpenDTF's own HTTPS (rustls, certificates checked
//! against the bundled Mozilla roots), one hop at a time: the first URL
//! must be this repository's release download, and redirects may only go to
//! GitHub's download hosts over HTTPS. Each file has a size limit. Nothing
//! downloaded is run, opened or unpacked before its signature and checksum
//! verify; a file that fails is deleted.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use minisign_verify::PublicKey;
use serde::{Deserialize, Serialize};

use crate::State;
use crate::update::{self, Asset, Release, Version};
use crate::update_install::{self as install, Kind, Staged};
use crate::update_verify::{self as verify, MAX_SIG, MAX_SUMS, Rejected, SIG_NAME, SUMS_NAME};

/// The largest release file downloaded (the app packages are well under).
pub const MAX_ASSET: u64 = 600 << 20;
/// The release downloads this app takes its updates from.
pub const DOWNLOAD_PREFIX: &str = "https://github.com/Astryx-Labs/opendtf/releases/download/";
/// Where GitHub may redirect a release download.
pub const REDIRECT_HOSTS: [&str; 3] = [
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];
/// The staging folder's name.
pub const DIR: &str = "updates";

/// Where downloads wait to install: `<settings>/updates` on macOS and
/// Linux; on Windows the local (not roaming) app data,
/// `%LOCALAPPDATA%\OpenDTF\updates`, so downloads never roam with the
/// profile (the settings folder if it isn't set).
pub fn updates_dir(settings: &Path, windows: bool, local_appdata: Option<PathBuf>) -> PathBuf {
    match local_appdata.filter(|p| windows && p.is_absolute()) {
        Some(local) => local.join("OpenDTF").join(DIR),
        None => settings.join(DIR),
    }
}

// ── URLs ──────────────────────────────────────────────────────────────

/// An `https://` URL's host: no user info, no port, lowercase letters,
/// digits, dots and dashes only.
pub fn https_host(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("https://")?;
    let host = rest.split(['/', '?', '#']).next()?;
    (!host.is_empty()
        && host
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-'))
    .then_some(host)
}

/// A release file of this repository (the first request).
pub fn allowed_start(url: &str) -> bool {
    url.strip_prefix(DOWNLOAD_PREFIX).is_some_and(|rest| {
        let mut parts = rest.split('/');
        let (tag, name) = (parts.next(), parts.next());
        parts.next().is_none()
            && tag.is_some_and(|t| !t.is_empty() && t != "." && t != "..")
            && name.is_some_and(|n| !n.is_empty() && n != "." && n != "..")
            && !rest.contains(['?', '#', '\\', '%'])
    })
}

/// A redirect GitHub may send a download to.
pub fn allowed_redirect(url: &str) -> bool {
    https_host(url).is_some_and(|h| REDIRECT_HOSTS.contains(&h))
}

// ── fetching ──────────────────────────────────────────────────────────

/// Downloads one URL to a file, at most `limit` bytes, reporting the bytes
/// so far. The real one is [`HttpsFetch`]; tests serve files from a folder.
pub trait Fetch: Send + Sync {
    fn fetch(
        &self,
        url: &str,
        dest: &Path,
        limit: u64,
        progress: &mut dyn FnMut(u64),
    ) -> Result<(), String>;
}

/// OpenDTF's own HTTPS (certificates checked against the bundled Mozilla
/// roots), one redirect hop at a time (each checked). Stops when `cancel`
/// is set (updates turned off).
pub struct HttpsFetch {
    pub cancel: Arc<AtomicBool>,
}

impl Fetch for HttpsFetch {
    fn fetch(
        &self,
        url: &str,
        dest: &Path,
        limit: u64,
        progress: &mut dyn FnMut(u64),
    ) -> Result<(), String> {
        if !update::network_allowed() {
            return Err("network access is off here".into());
        }
        fetch_hops(
            crate::https::verified(),
            url,
            dest,
            limit,
            &self.cancel,
            progress,
            &|u| allowed_start(u),
        )
    }
}

/// Download `url` to `dest` one hop at a time: the first URL must pass
/// `start_ok`, each redirect [`allowed_redirect`], at most 6 hops, at most
/// `limit` bytes; a failure deletes the file.
pub fn fetch_hops(
    config: Arc<rustls::ClientConfig>,
    url: &str,
    dest: &Path,
    limit: u64,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64),
    start_ok: &dyn Fn(&str) -> bool,
) -> Result<(), String> {
    if !start_ok(url) {
        return Err("not an OpenDTF release download".into());
    }
    let agent = format!("OpenDTF/{}", opendtf_protocol::version::display());
    let lim = crate::https::Limits {
        connect: Duration::from_secs(10),
        total: Duration::from_secs(1800),
        max_body: limit,
        cancel: Some(cancel),
    };
    let mut url = url.to_string();
    for _ in 0..6 {
        let r = (|| {
            use std::io::Write as _;
            let mut f = std::fs::File::create(dest).map_err(|e| e.to_string())?;
            let mut done = 0u64;
            let reply = crate::https::get_with(
                config.clone(),
                &url,
                &[("User-Agent", &agent)],
                &lim,
                &mut |b| {
                    f.write_all(b).map_err(|e| e.to_string())?;
                    done += b.len() as u64;
                    progress(done);
                    Ok(())
                },
            )?;
            f.flush().map_err(|e| e.to_string())?;
            Ok::<_, String>(reply)
        })();
        let reply = match r {
            Ok(r) => r,
            Err(e) => {
                let _ = std::fs::remove_file(dest);
                return Err(e);
            }
        };
        match reply.status {
            200 => return check_size(dest, limit),
            301 | 302 | 303 | 307 | 308 => {
                let next = reply.header("location").unwrap_or("").to_string();
                if !allowed_redirect(&next) {
                    let _ = std::fs::remove_file(dest);
                    return Err("GitHub redirected the download somewhere else".into());
                }
                url = next;
            }
            code => {
                let _ = std::fs::remove_file(dest);
                return Err(format!("GitHub answered {code}"));
            }
        }
    }
    let _ = std::fs::remove_file(dest);
    Err("too many redirects".into())
}

/// The file isn't bigger than `limit` (else it is deleted).
pub fn check_size(dest: &Path, limit: u64) -> Result<(), String> {
    let len = std::fs::metadata(dest).map_err(|e| e.to_string())?.len();
    if len > limit {
        let _ = std::fs::remove_file(dest);
        return Err(format!(
            "the download is larger than expected ({len} bytes)"
        ));
    }
    Ok(())
}

// ── the release pipeline's self-test ──────────────────────────────

/// `opendtf-app --self-test-update [report]`: this build's own updater,
/// end to end except installing. Asks GitHub for the releases (verified
/// TLS), takes the newest published stable release with a signed checksum
/// list, and downloads and verifies this system's update package for it
/// exactly as an automatic update would (the redirect chain one checked hop
/// at a time, the minisign signature with this build's key, the checksum;
/// on macOS the unpacked bundle too). Nothing is installed; the files are
/// deleted. Returns what it verified, or why not.
pub fn self_test() -> Result<String, String> {
    update::allow_network();
    let key = verify::embedded_key().ok_or("this build has no update key")?;
    let list = update::parse_releases(&update::fetch()?)?;
    let kind = if cfg!(target_os = "macos") {
        Kind::MacApp {
            app: PathBuf::from("/Applications/OpenDTF.app"),
        }
    } else if cfg!(windows) {
        Kind::WindowsSetup {
            exe: PathBuf::from("OpenDTF.exe"),
        }
    } else {
        Kind::AppImage {
            path: PathBuf::from("OpenDTF.AppImage"),
        }
    };
    let release = list
        .into_iter()
        .filter(|r| r.version().is_some_and(|v| v.is_stable()))
        .find(|r| {
            r.assets.iter().any(|a| a.name == SUMS_NAME)
                && r.assets.iter().any(|a| a.name == SIG_NAME)
                && install::assets_for(&kind, r).is_some()
        })
        .ok_or("no published stable release with a signed package for this system")?;
    let assets = install::assets_for(&kind, &release).ok_or("no package for this system")?;
    let dir = std::env::temp_dir().join(format!("opendtf-update-self-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let job = Job {
        release: release.clone(),
        assets: assets.clone(),
        kind,
        dir: dir.clone(),
        running: Version::parse("0.0.0").ok_or("version")?,
    };
    let net = HttpsFetch {
        cancel: Arc::new(AtomicBool::new(false)),
    };
    let stage = run(&job, &net, Some(&key), &mut |_| {});
    let _ = std::fs::remove_dir_all(&dir);
    match stage {
        Stage::Ready(_) => Ok(format!(
            "verified {}: {} ({} bytes), signed checksum list OK",
            release.tag,
            assets
                .iter()
                .map(|a| a.name.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            assets.iter().map(|a| a.size).sum::<u64>()
        )),
        Stage::Failed { why, .. } => Err(format!("{}: {why}", release.tag)),
        other => Err(format!("{}: ended at {other:?}", release.tag)),
    }
}

/// The command line form: prints (and writes `report`, for Windows' GUI
/// build without a console) one line; the exit code is 0 when it verified.
pub fn self_test_cli(report: Option<&str>) -> i32 {
    let (code, line) = match self_test() {
        Ok(m) => (0, format!("update self-test OK: {m}")),
        Err(e) => (1, format!("update self-test FAILED: {e}")),
    };
    println!("{line}");
    if let Some(p) = report {
        let _ = std::fs::write(p, format!("{line}\n"));
    }
    code
}

// ── the download ──────────────────────────────────────────────────────

/// Where the automatic update is.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Stage {
    #[default]
    Idle,
    Downloading {
        version: String,
        done: u64,
        total: u64,
    },
    Verifying {
        version: String,
    },
    /// Downloaded and verified: installs on quit or Restart to install.
    Ready(Box<Ready>),
    Failed {
        version: String,
        why: String,
        /// The signature or checksum didn't verify (else the download
        /// itself failed).
        unverified: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ready {
    pub release: Release,
    pub staged: Staged,
    /// When it was verified, seconds since 1970.
    pub at: u64,
}

impl Stage {
    pub fn ready(&self) -> Option<&Ready> {
        match self {
            Stage::Ready(r) => Some(r),
            _ => None,
        }
    }

    pub fn busy(&self) -> bool {
        matches!(self, Stage::Downloading { .. } | Stage::Verifying { .. })
    }
}

/// What to download and for which install.
#[derive(Debug, Clone)]
pub struct Job {
    pub release: Release,
    pub assets: Vec<Asset>,
    pub kind: Kind,
    /// The staging folder (`<settings>/updates`).
    pub dir: PathBuf,
    pub running: Version,
}

fn failed(version: &str, why: impl std::fmt::Display, unverified: bool) -> Stage {
    Stage::Failed {
        version: version.into(),
        why: why.to_string(),
        unverified,
    }
}

/// A tag as a folder name.
fn folder_name(tag: &str) -> String {
    tag.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Download, verify and stage `job`: the signed list first, then the
/// files against it. Any failure deletes what was downloaded.
pub fn run(
    job: &Job,
    fetch: &dyn Fetch,
    key: Option<&PublicKey>,
    report: &mut dyn FnMut(Stage),
) -> Stage {
    let shown = job.release.shown().to_string();
    let Some(v) = job.release.version() else {
        return failed(&shown, "the release has no version", false);
    };
    if v <= job.running {
        return failed(&shown, "it isn't newer than this version", false);
    }
    if key.is_none() {
        return failed(&shown, Rejected::NoKey, true);
    }
    let folder = job.dir.join(folder_name(&job.release.tag));
    // Earlier downloads (other releases) go; this release's may be reused
    // once they verify again.
    if let Ok(rd) = std::fs::read_dir(&job.dir) {
        for e in rd.flatten() {
            if e.path() != folder && e.path().is_dir() {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    if let Err(e) = std::fs::create_dir_all(&folder) {
        return failed(
            &shown,
            format!("couldn't make the download folder ({e})"),
            false,
        );
    }
    let out = stage_files(job, &v, &folder, fetch, key, report);
    if matches!(out, Stage::Failed { .. }) {
        let _ = std::fs::remove_dir_all(&folder);
    }
    out
}

fn stage_files(
    job: &Job,
    v: &Version,
    folder: &Path,
    fetch: &dyn Fetch,
    key: Option<&PublicKey>,
    report: &mut dyn FnMut(Stage),
) -> Stage {
    let shown = job.release.shown().to_string();
    let find = |name: &str| job.release.assets.iter().find(|a| a.name == name);
    let (Some(sums_a), Some(sig_a)) = (find(SUMS_NAME), find(SIG_NAME)) else {
        return failed(&shown, Rejected::NoSignature, true);
    };
    let total: u64 = job.assets.iter().map(|a| a.size).sum();
    report(Stage::Downloading {
        version: shown.clone(),
        done: 0,
        total,
    });
    // 1. The signed list.
    let read = |a: &Asset, limit: u64| -> Result<Vec<u8>, String> {
        let p = folder.join(&a.name);
        let _ = std::fs::remove_file(&p);
        fetch.fetch(&a.url, &p, limit, &mut |_| {})?;
        check_size(&p, limit)?;
        std::fs::read(&p).map_err(|e| e.to_string())
    };
    let sums = match read(sums_a, MAX_SUMS) {
        Ok(b) => b,
        Err(e) => return failed(&shown, e, false),
    };
    let sig = match read(sig_a, MAX_SIG) {
        Ok(b) => b,
        Err(_) => return failed(&shown, Rejected::NoSignature, true),
    };
    let list = match verify::verify_sums(&sums, &sig, key, &job.release.tag) {
        Ok(l) => l,
        Err(e) => return failed(&shown, e, true),
    };
    // 2. The files, each against the list.
    let mut files = Vec::new();
    let mut before = 0;
    for a in &job.assets {
        if list.get(&a.name).is_none() {
            return failed(&shown, Rejected::NotListed(a.name.clone()), true);
        }
        if a.size > MAX_ASSET {
            return failed(&shown, "the download is larger than expected", false);
        }
        let limit = if a.size > 0 { a.size } else { MAX_ASSET };
        let p = folder.join(&a.name);
        if verify::check_file(&p, &a.name, &list).is_err() {
            let _ = std::fs::remove_file(&p);
            let mut last = 0;
            let r = fetch.fetch(&a.url, &p, limit, &mut |n| {
                if n / (256 << 10) != last / (256 << 10) {
                    report(Stage::Downloading {
                        version: shown.clone(),
                        done: before + n.min(a.size.max(n)),
                        total,
                    });
                }
                last = n;
            });
            if let Err(e) = r.and_then(|_| check_size(&p, limit)) {
                return failed(&shown, e, false);
            }
        }
        report(Stage::Verifying {
            version: shown.clone(),
        });
        if let Err(e) = verify::check_file(&p, &a.name, &list) {
            return failed(&shown, e, true);
        }
        let hash = list.get(&a.name).map(verify::to_hex).unwrap_or_default();
        files.push((p, hash.to_ascii_uppercase()));
        before += a.size;
    }
    // 3. macOS: unpack the verified zip and check the bundle.
    if matches!(job.kind, Kind::MacApp { .. }) {
        let Some((zip, _)) = files.first().cloned() else {
            return failed(&shown, "nothing to install", false);
        };
        let out = folder.join("unpacked");
        let _ = std::fs::remove_dir_all(&out);
        if let Err(e) = unzip(&zip, &out) {
            return failed(&shown, e, false);
        }
        let app = out.join("OpenDTF.app");
        if let Err(e) = install::check_bundle(&app, &install::bundle_version(v)) {
            return failed(&shown, e, true);
        }
        files = vec![(app, String::new())];
    }
    // 4. Windows, the per-user install: unpack the verified zip next to the
    //    install (the same drive: the swap is two renames).
    if let Kind::WindowsScript { exe } = &job.kind {
        let Some((zip, _)) = files.first().cloned() else {
            return failed(&shown, "nothing to install", false);
        };
        let Some(parent) = exe.parent().and_then(Path::parent) else {
            return failed(&shown, "the install folder has no parent folder", false);
        };
        let unpacked = parent.join(format!("{}-unpack", crate::win_install::STAGING));
        let staging = parent.join(crate::win_install::STAGING);
        let unpack = || -> Result<(), String> {
            let root = crate::win_install::unzip_package(&zip, &unpacked)?;
            let _ = std::fs::remove_dir_all(&staging);
            std::fs::rename(&root, &staging)
                .map_err(|e| format!("couldn't stage the update ({e})"))?;
            let _ = std::fs::remove_dir_all(&unpacked);
            Ok(())
        };
        if let Err(e) = unpack() {
            let _ = std::fs::remove_dir_all(&unpacked);
            return failed(&shown, e, true);
        }
        files = vec![(staging, String::new())];
    }
    Stage::Ready(Box::new(Ready {
        release: job.release.clone(),
        staged: Staged {
            files,
            dir: job.dir.clone(),
            version: *v,
        },
        at: update::now_secs(),
    }))
}

/// macOS: unpack a verified zip with the system's ditto.
fn unzip(zip: &Path, out: &Path) -> Result<(), String> {
    let st = std::process::Command::new("/usr/bin/ditto")
        .args(["-x", "-k"])
        .arg(zip)
        .arg(out)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|e| format!("couldn't unpack the update ({e})"))?;
    if st.success() {
        Ok(())
    } else {
        Err("couldn't unpack the update".into())
    }
}

// ── the background job ────────────────────────────────────────────────

/// The automatic update's state, shared with its download thread.
#[derive(Clone, Default)]
pub struct Updater {
    shared: Arc<Mutex<(Stage, u64)>>,
    /// The running download's stop flag.
    cancel: Arc<Mutex<Arc<AtomicBool>>>,
}

impl std::fmt::Debug for Updater {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Updater").field(&self.stage()).finish()
    }
}

impl Updater {
    pub fn stage(&self) -> Stage {
        self.shared.lock().map(|s| s.0.clone()).unwrap_or_default()
    }

    /// Bumped by every change from the download thread.
    pub fn generation(&self) -> u64 {
        self.shared.lock().map(|s| s.1).unwrap_or_default()
    }

    pub fn set(&self, stage: Stage) {
        if let Ok(mut s) = self.shared.lock() {
            s.0 = stage;
            s.1 += 1;
        }
    }

    /// Stop a running download and forget a ready one (updates turned
    /// off). Its thread ends at its next check and changes nothing more.
    pub fn cancel(&self) {
        if let Ok(c) = self.cancel.lock() {
            c.store(true, Ordering::Relaxed);
        }
        self.set(Stage::Idle);
    }

    /// Run `job` on a background thread (the real HTTPS and key).
    pub fn start(&self, job: Job, waker: Option<rune::Waker>) {
        let stop = Arc::new(AtomicBool::new(false));
        if let Ok(mut c) = self.cancel.lock() {
            c.store(true, Ordering::Relaxed);
            *c = stop.clone();
        }
        let me = self.clone();
        let wake = move || {
            if let Some(w) = &waker {
                w();
            }
        };
        me.set(Stage::Downloading {
            version: job.release.shown().into(),
            done: 0,
            total: job.assets.iter().map(|a| a.size).sum(),
        });
        let spawned = std::thread::Builder::new()
            .name("opendtf-update-download".into())
            .spawn({
                let me = me.clone();
                let wake = wake.clone();
                move || {
                    let key = verify::embedded_key();
                    let net = HttpsFetch {
                        cancel: stop.clone(),
                    };
                    let end = run(&job, &net, key.as_ref(), &mut |s| {
                        if !stop.load(Ordering::Relaxed) {
                            me.set(s);
                            wake();
                        }
                    });
                    if !stop.load(Ordering::Relaxed) {
                        me.set(end);
                        wake();
                    }
                }
            });
        if spawned.is_err() {
            me.set(failed("", "couldn't start the download", false));
        }
    }
}

// ── after an update ───────────────────────────────────────────────────

/// An update being installed: remembered in the preferences when OpenDTF
/// quits to install it, for "What's new" on the next launch.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Installing {
    /// The version updated from (shown).
    pub from: String,
    /// The release installed (its tag).
    pub tag: String,
    pub notes: String,
    pub html_url: String,
}

/// The "What's new in OpenDTF X" dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhatsNew {
    pub version: String,
    pub from: String,
    pub notes: String,
    pub html_url: String,
    /// Opened from an update notice, before installing (else once after an
    /// update).
    pub ahead: bool,
}

/// One block of release notes, as plain text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Heading(String),
    Bullet(String),
    Para(String),
}

/// Markdown release notes as plain headings, bullets and paragraphs: no
/// HTML, images or scripts, links reduced to their text, emphasis and code
/// marks removed.
pub fn notes_blocks(md: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut in_code = false;
    for raw in md.lines() {
        let line = raw.trim();
        if line.starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if line.is_empty() || line.starts_with("<!--") || line == "---" {
            continue;
        }
        let (kind, body) = if let Some(h) = line.strip_prefix('#') {
            (0, h.trim_start_matches('#'))
        } else if let Some(b) = line
            .strip_prefix("- ")
            .or_else(|| line.strip_prefix("* "))
            .or_else(|| line.strip_prefix("+ "))
        {
            (1, b)
        } else {
            (2, line)
        };
        let t = plain(body);
        if t.is_empty() {
            continue;
        }
        out.push(match kind {
            _ if in_code => Block::Para(t),
            0 => Block::Heading(t),
            1 => Block::Bullet(t),
            _ => Block::Para(t),
        });
    }
    out
}

/// One line of Markdown as plain text.
fn plain(s: &str) -> String {
    // Tags out (`<b>`, `<script>…`): only text stays.
    let mut no_tags = String::new();
    let mut depth = 0;
    for c in s.chars() {
        match c {
            '<' => depth += 1,
            '>' if depth > 0 => depth -= 1,
            _ if depth == 0 => no_tags.push(c),
            _ => {}
        }
    }
    // Images out, links to their text: `![a](u)` → ``, `[t](u)` → `t`.
    let mut out = String::new();
    let b = no_tags.as_str();
    let mut i = 0;
    while i < b.len() {
        let rest = &b[i..];
        let image = rest.starts_with("![");
        if (image || rest.starts_with('['))
            && let Some(close) = rest.find("](")
            && let Some(end) = rest[close..].find(')')
        {
            let text_start = if image { 2 } else { 1 };
            if !image {
                out.push_str(&rest[text_start..close]);
            }
            i += close + end + 1;
            continue;
        }
        let c = rest.chars().next().unwrap_or(' ');
        out.push(c);
        i += c.len_utf8();
    }
    let out = out.replace("**", "").replace("__", "").replace('`', "");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

// ── the app ───────────────────────────────────────────────────────────

/// Says the queue or the printer is busy: an update waits.
pub const WAIT_PRINTING: &str =
    "OpenDTF installs the update when the printer is idle and the queue is empty.";

impl State {
    /// The staging folder, outside tests and headless renders.
    pub fn update_dir(&self) -> Option<PathBuf> {
        let settings = self.project.dir.as_ref()?;
        Some(updates_dir(
            settings,
            cfg!(windows),
            std::env::var_os("LOCALAPPDATA").map(PathBuf::from),
        ))
    }

    /// The running version as the update UI shows it (a scene shows a
    /// clean sample release instead of a development build's).
    pub fn version_shown(&self) -> String {
        match self.scene_version {
            Some(v) => v.to_string(),
            None => opendtf_protocol::version::display().to_string(),
        }
    }

    /// This build can verify updates (a real key in `update-key.pub`).
    pub fn has_update_key(&self) -> bool {
        #[cfg(test)]
        if let Some(has) = self.update_test_key {
            return has;
        }
        verify::embedded_key().is_some()
    }

    /// Why `r` is only announced instead of installed automatically, or
    /// `None` when it installs itself.
    pub fn update_notice_reason(&self, r: &Release) -> Option<&'static str> {
        let p = &self.prefs.prefs;
        if !p.check_updates {
            return Some("Update checks are off.");
        }
        if !p.auto_install {
            return Some("Automatic updates are off.");
        }
        if !self.has_update_key() {
            return Some("This build can't verify updates, so it doesn't install them.");
        }
        if let Kind::NoticeOnly(why) = &self.install_kind {
            return Some(why);
        }
        if install::assets_for(&self.install_kind, r).is_none() {
            return Some("This release has no package for this system.");
        }
        None
    }

    /// A newer release is known: download it in the background if it
    /// installs automatically (and it isn't already, or didn't just fail).
    pub fn maybe_download_update(&mut self) {
        let update::Status::Available(r) = update::snapshot().status else {
            return;
        };
        let Some(job) = self.update_job(&r) else {
            return;
        };
        match self.updater.stage() {
            Stage::Idle => {}
            Stage::Failed { version, .. } if version != r.shown() => {}
            Stage::Ready(ready) if ready.release.tag != r.tag => {}
            _ => return,
        }
        if update::network_allowed() && !crate::headless() {
            self.updater.start(job, self.waker.clone());
        }
    }

    /// What to download for `r`, if it installs automatically.
    pub fn update_job(&self, r: &Release) -> Option<Job> {
        self.update_job_for(r, update::running()?)
    }

    /// [`State::update_job`] for a given running version.
    pub fn update_job_for(&self, r: &Release, running: Version) -> Option<Job> {
        let v = r.version()?;
        let channel_ok = v.is_stable() || !running.is_stable();
        if v <= running || !channel_ok || r.tag == self.prefs.prefs.update_skip {
            return None;
        }
        if self.update_notice_reason(r).is_some() {
            return None;
        }
        Some(Job {
            release: r.clone(),
            assets: install::assets_for(&self.install_kind, r)?,
            kind: self.install_kind.clone(),
            dir: self.update_dir()?,
            running,
        })
    }

    /// A downloaded, verified update that may still install (the
    /// settings could have changed since).
    /// What's new from an update notice: the release's notes in the app,
    /// before installing. Without notes, its release page in the browser.
    pub fn preview_whats_new(&mut self, r: &Release, tx: &mut rune::Tx) {
        self.update_open = false;
        self.notices_open = false;
        if r.notes.trim().is_empty() {
            let url = crate::support::release_notes_url(&r.tag);
            if tx.open_url(&url).is_err() {
                self.message = Some(format!("Couldn't open {url}"));
            }
            return;
        }
        self.whats_new = Some(WhatsNew {
            version: r.shown().to_string(),
            from: env!("CARGO_PKG_VERSION").to_string(),
            notes: r.notes.clone(),
            html_url: r.html_url.clone(),
            ahead: true,
        });
    }

    pub fn update_ready(&self) -> Option<Ready> {
        let r = self.updater.stage().ready()?.clone();
        let p = &self.prefs.prefs;
        (p.check_updates && p.auto_install && r.release.tag != p.update_skip).then_some(r)
    }

    /// The printer or the queue is busy: an update waits ("Update after
    /// printing"). The same check as turning the printer tools off, plus
    /// the queue and the printer's panels.
    pub fn update_waits(&self) -> bool {
        self.printer_off_blocker().is_some()
            || !self.jobs.is_empty()
            || self.maint_open
            || self.jog_open
            || self.cancel_confirm
    }

    /// The update chip's Restart to install: quit (asking about unsaved
    /// changes as on any quit), install and open the new version.
    pub fn restart_to_update(&mut self, tx: &mut rune::Tx) {
        self.update_open = false;
        if self.update_ready().is_none() {
            return;
        }
        if self.update_waits() {
            self.message = Some(WAIT_PRINTING.into());
            return;
        }
        crate::project::guard(self, tx, crate::project::After::RestartToUpdate);
    }

    /// OpenDTF is quitting: install a ready update now (the helper waits
    /// for the app to end). Never while the printer or the queue is busy.
    /// True if the helper was started.
    pub fn install_update_on_quit(&mut self) -> bool {
        let relaunch = std::mem::take(&mut self.update_restart);
        let Some(ready) = self.update_ready() else {
            return false;
        };
        if self.update_waits() {
            return false;
        }
        let Some(plan) = install::plan(
            &self.install_kind,
            &ready.staged,
            std::process::id(),
            relaunch,
        ) else {
            return false;
        };
        // Remembered first (for What's new), and the preferences file then
        // exists: the Windows installer never writes its first-run answer
        // over it.
        let from = opendtf_protocol::version::display().to_string();
        let r = &ready.release;
        self.set_prefs(|p| {
            p.update_installing = Some(Installing {
                from,
                tag: r.tag.clone(),
                notes: r.notes.clone(),
                html_url: r.html_url.clone(),
            })
        });
        match self.spawn_update_helper(&plan) {
            Ok(()) => true,
            Err(e) => {
                crate::support::info(format!("update: {e}"));
                self.set_prefs(|p| p.update_installing = None);
                false
            }
        }
    }

    #[cfg(not(test))]
    fn spawn_update_helper(&mut self, plan: &install::Plan) -> Result<(), String> {
        let r = install::spawn(plan);
        match &r {
            Ok(()) => crate::support::info(format!(
                "update: started the installer helper ({})",
                plan.program.display()
            )),
            Err(e) => crate::support::warn(format!("update: {e}")),
        }
        r
    }

    /// Tests record the helper and never run it.
    #[cfg(test)]
    fn spawn_update_helper(&mut self, plan: &install::Plan) -> Result<(), String> {
        let _real: fn(&install::Plan) -> Result<(), String> = install::spawn;
        self.update_helpers.push(plan.clone());
        Ok(())
    }

    /// Launch: an update was installed when OpenDTF last quit. Running the
    /// new version shows What's new (once); still the old one, the reason.
    pub fn finish_previous_update(&mut self) {
        self.finish_previous_update_as(update::running());
    }

    /// [`State::finish_previous_update`], running `now`.
    pub fn finish_previous_update_as(&mut self, now: Option<Version>) {
        let result = self.update_dir().and_then(|d| install::take_result(&d));
        let Some(i) = self.prefs.prefs.update_installing.clone() else {
            return;
        };
        self.set_prefs(|p| p.update_installing = None);
        let to = Version::parse(&i.tag);
        if now.is_some() && now == to {
            self.whats_new = Some(WhatsNew {
                version: i.tag.trim_start_matches('v').to_string(),
                from: i.from,
                notes: i.notes,
                html_url: i.html_url,
                ahead: false,
            });
            if let Some(d) = self.update_dir() {
                let _ = std::fs::remove_dir_all(d);
            }
        } else {
            let why = match result {
                Some(Err(why)) if !why.is_empty() => why,
                _ => "it didn't finish".into(),
            };
            // The helper's own log (every platform), for the support bundle.
            let helper_log = self
                .update_dir()
                .and_then(|d| std::fs::read_to_string(d.join(install::LOG_FILE)).ok())
                .map(|t| {
                    t.lines()
                        .rev()
                        .take(12)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                        .collect::<Vec<_>>()
                        .join(" | ")
                })
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_else(|| "no helper log (the helper never started)".into());
            crate::support::warn(format!(
                "update: {} wasn't installed: {why}; helper: {helper_log}",
                i.tag
            ));
            self.message = Some(format!(
                "OpenDTF {} couldn't be installed: {why}. It will try again.",
                i.tag.trim_start_matches('v')
            ));
        }
    }

    /// Poll: the download thread moved on.
    pub fn poll_updater(&mut self) -> bool {
        let g = self.updater.generation();
        if g == self.updater_seen {
            return false;
        }
        self.updater_seen = g;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update_verify::tests::{TestKey, sums_for};

    #[test]
    fn windows_downloads_go_to_local_app_data() {
        let settings = PathBuf::from("/Users/u/Library/Application Support/OpenDTF");
        let local = PathBuf::from("/C/Users/u/AppData/Local");
        assert_eq!(
            updates_dir(&settings, true, Some(local.clone())),
            local.join("OpenDTF").join("updates")
        );
        // macOS and Linux: the settings folder, whatever is set.
        assert_eq!(
            updates_dir(&settings, false, Some(local)),
            settings.join("updates")
        );
        // Windows without (or with a relative) LOCALAPPDATA.
        assert_eq!(updates_dir(&settings, true, None), settings.join("updates"));
        assert_eq!(
            updates_dir(&settings, true, Some("rel".into())),
            settings.join("updates")
        );
    }

    #[test]
    fn downloads_only_come_from_github() {
        let ok = "https://github.com/Astryx-Labs/opendtf/releases/download/v1.4.1/OpenDTF-1.4.1-x86_64.AppImage";
        assert!(allowed_start(ok));
        for bad in [
            "http://github.com/Astryx-Labs/opendtf/releases/download/v1.4.1/a.zip",
            "https://github.com/evil/opendtf/releases/download/v1.4.1/a.zip",
            "https://github.com.evil.io/Astryx-Labs/opendtf/releases/download/v1.4.1/a.zip",
            "https://github.com/Astryx-Labs/opendtf/releases/download/v1.4.1/../../x",
            "https://github.com/Astryx-Labs/opendtf/releases/download/v1.4.1/a/b",
            "https://github.com/Astryx-Labs/opendtf/releases/download/v1.4.1/a.zip?x=1",
            "https://github.com/Astryx-Labs/opendtf/releases/download/v1.4.1/a%2e.zip",
            "https://github.com/Astryx-Labs/opendtf/releases/download//a.zip",
        ] {
            assert!(!allowed_start(bad), "{bad}");
        }
        for good in [
            "https://objects.githubusercontent.com/github-production-release-asset/1?X=y",
            "https://release-assets.githubusercontent.com/x/y",
            "https://github.com/Astryx-Labs/opendtf/releases/download/v1/x",
        ] {
            assert!(allowed_redirect(good), "{good}");
        }
        for bad in [
            "",
            "http://objects.githubusercontent.com/x",
            "https://evil.com/x",
            "https://objects.githubusercontent.com.evil.com/x",
            "https://user@objects.githubusercontent.com/x",
            "https://objects.githubusercontent.com:8443/x",
            "https://OBJECTS.githubusercontent.com/x",
            "ftp://github.com/x",
        ] {
            assert!(!allowed_redirect(bad), "{bad}");
        }
    }

    /// Serves release files from memory, like GitHub would.
    struct Fake {
        files: Vec<(String, Vec<u8>)>,
        /// Requests made.
        asked: Mutex<Vec<String>>,
    }

    impl Fake {
        fn new(files: Vec<(String, Vec<u8>)>) -> Self {
            Self {
                files,
                asked: Mutex::default(),
            }
        }

        fn count(&self, name: &str) -> usize {
            self.asked
                .lock()
                .unwrap()
                .iter()
                .filter(|u| u.ends_with(name))
                .count()
        }
    }

    impl Fetch for Fake {
        fn fetch(
            &self,
            url: &str,
            dest: &Path,
            limit: u64,
            progress: &mut dyn FnMut(u64),
        ) -> Result<(), String> {
            assert!(allowed_start(url), "{url}");
            self.asked.lock().unwrap().push(url.to_string());
            let name = url.rsplit('/').next().unwrap();
            let data = &self
                .files
                .iter()
                .find(|(n, _)| n == name)
                .ok_or("GitHub answered 404")?
                .1;
            // Like the real download: stop at the limit.
            let n = data.len().min(limit as usize + 1);
            std::fs::write(dest, &data[..n]).unwrap();
            progress(n as u64);
            Ok(())
        }
    }

    const TAG: &str = "v1.4.1";
    /// This machine's AppImage (the one an AppImage install takes).
    const AI: &str = if cfg!(target_arch = "aarch64") {
        "OpenDTF-1.4.1-aarch64.AppImage"
    } else {
        "OpenDTF-1.4.1-x86_64.AppImage"
    };

    fn url(name: &str) -> String {
        format!("{DOWNLOAD_PREFIX}{TAG}/{name}")
    }

    fn rel(files: &[(&str, usize)]) -> Release {
        Release {
            tag: TAG.into(),
            html_url: format!("https://github.com/Astryx-Labs/opendtf/releases/tag/{TAG}"),
            assets: files
                .iter()
                .map(|(n, size)| Asset {
                    name: n.to_string(),
                    url: url(n),
                    size: *size as u64,
                })
                .collect(),
            ..Default::default()
        }
    }

    struct Setup {
        key: TestKey,
        job: Job,
        fake: Fake,
        dir: PathBuf,
    }

    /// A signed release with one AppImage, for an AppImage install.
    fn setup(tag: &str) -> Setup {
        let key = TestKey::new();
        let app = b"the new AppImage".to_vec();
        let sums = sums_for(&[(AI, &app), ("install.ps1", b"x")]);
        let sig = key.sign(sums.as_bytes(), TAG);
        let release = rel(&[
            (AI, app.len()),
            (SUMS_NAME, sums.len()),
            (SIG_NAME, sig.len()),
        ]);
        let dir = crate::project::tests::temp_dir(tag).join(DIR);
        let kind = Kind::AppImage {
            path: "/nowhere/OpenDTF.AppImage".into(),
        };
        let job = Job {
            assets: install::assets_for(&kind, &release).unwrap(),
            release,
            kind,
            dir: dir.clone(),
            running: Version::parse("1.4.0").unwrap(),
        };
        let fake = Fake::new(vec![
            (AI.into(), app),
            (SUMS_NAME.into(), sums.into_bytes()),
            (SIG_NAME.into(), sig),
        ]);
        Setup {
            key,
            job,
            fake,
            dir,
        }
    }

    fn go(s: &Setup) -> (Stage, Vec<Stage>) {
        let mut seen = Vec::new();
        let end = run(&s.job, &s.fake, Some(&s.key.public()), &mut |st| {
            seen.push(st)
        });
        (end, seen)
    }

    fn unverified(st: &Stage) -> bool {
        matches!(
            st,
            Stage::Failed {
                unverified: true,
                ..
            }
        )
    }

    fn left(dir: &Path) -> usize {
        walk(dir)
    }

    fn walk(d: &Path) -> usize {
        std::fs::read_dir(d).map_or(0, |rd| {
            rd.flatten()
                .map(|e| {
                    if e.path().is_dir() {
                        walk(&e.path())
                    } else {
                        1
                    }
                })
                .sum()
        })
    }

    #[test]
    fn a_signed_release_downloads_verifies_and_is_ready() {
        let s = setup("dl-ok");
        let (end, seen) = go(&s);
        let r = end.ready().expect("ready");
        assert_eq!(r.staged.files.len(), 1);
        let (path, hash) = &r.staged.files[0];
        assert_eq!(std::fs::read(path).unwrap(), b"the new AppImage");
        assert_eq!(hash.len(), 64);
        assert_eq!(
            hash,
            &hash.to_ascii_uppercase(),
            "as Get-FileHash prints it"
        );
        assert!(seen.iter().any(|s| matches!(s, Stage::Downloading { .. })));
        assert!(seen.iter().any(|s| matches!(s, Stage::Verifying { .. })));
        // The signed list is read before the file.
        let asked = s.fake.asked.lock().unwrap().clone();
        assert!(asked[0].ends_with(SUMS_NAME) && asked[1].ends_with(SIG_NAME));
        assert!(asked[2].ends_with(AI));
        drop(asked);
        // Again (a later launch): the list is checked again, the verified
        // file is kept.
        let (end, _) = go(&s);
        assert!(end.ready().is_some());
        assert_eq!(s.fake.count(AI), 1, "not downloaded twice");
        assert_eq!(s.fake.count(SIG_NAME), 2);
    }

    #[test]
    fn a_release_that_doesnt_verify_is_deleted_and_never_ready() {
        // A tampered file.
        let mut s = setup("dl-tampered");
        s.fake.files[0].1[0] ^= 1;
        let (end, _) = go(&s);
        assert!(unverified(&end), "{end:?}");
        assert_eq!(left(&s.dir), 0, "the download is deleted");
        // A tampered list.
        let mut s = setup("dl-sums");
        s.fake.files[1].1.extend_from_slice(b"\n");
        assert!(unverified(&go(&s).0));
        assert_eq!(left(&s.dir), 0);
        // No signature on the release, or none served.
        let mut s = setup("dl-nosig");
        s.job.release.assets.retain(|a| a.name != SIG_NAME);
        assert!(unverified(&go(&s).0));
        let mut s = setup("dl-nosig2");
        s.fake.files.retain(|f| f.0 != SIG_NAME);
        assert!(unverified(&go(&s).0));
        assert_eq!(
            s.fake.count(AI),
            0,
            "nothing downloaded before the list verifies"
        );
        // Signed with another key.
        let mut s = setup("dl-wrongkey");
        s.key = TestKey::new();
        let (end, _) = go(&s);
        assert!(unverified(&end));
        assert_eq!(s.fake.count(AI), 0);
        // No key at all: refused before any request.
        let s = setup("dl-nokey");
        let end = run(&s.job, &s.fake, None, &mut |_| {});
        assert!(unverified(&end));
        assert!(s.fake.asked.lock().unwrap().is_empty());
        // The file isn't in the signed list.
        let mut s = setup("dl-unlisted");
        let sums = sums_for(&[("install.ps1", b"x")]);
        let sig = s.key.sign(sums.as_bytes(), TAG);
        s.fake.files[1].1 = sums.into_bytes();
        s.fake.files[2].1 = sig;
        assert!(unverified(&go(&s).0));
        assert_eq!(s.fake.count(AI), 0);
    }

    #[test]
    fn downloads_are_size_limited() {
        // Bigger than GitHub said: cut at the limit and refused.
        let mut s = setup("dl-big");
        s.fake.files[0].1.extend(std::iter::repeat_n(0u8, 1000));
        let (end, _) = go(&s);
        assert!(
            matches!(&end, Stage::Failed { why, unverified: false, .. } if why.contains("larger")),
            "{end:?}"
        );
        assert_eq!(left(&s.dir), 0);
        // A release file said to be huge: never requested.
        let mut s = setup("dl-huge");
        s.job.assets[0].size = MAX_ASSET + 1;
        assert!(matches!(go(&s).0, Stage::Failed { .. }));
        assert_eq!(s.fake.count(AI), 0);
        // An oversized checksum list or signature.
        let mut s = setup("dl-bigsums");
        s.fake.files[1].1 = vec![b'a'; MAX_SUMS as usize + 10];
        assert!(matches!(go(&s).0, Stage::Failed { .. }));
        let mut s = setup("dl-bigsig");
        s.fake.files[2].1 = vec![b'a'; MAX_SIG as usize + 10];
        assert!(unverified(&go(&s).0));
        // check_size itself.
        let d = crate::project::tests::temp_dir("dl-size");
        let p = d.join("f");
        std::fs::write(&p, [0u8; 11]).unwrap();
        assert!(check_size(&p, 11).is_ok());
        assert!(check_size(&p, 10).is_err());
        assert!(!p.exists(), "deleted");
    }

    #[test]
    fn never_a_downgrade_or_the_same_version() {
        let mut s = setup("dl-down");
        s.job.running = Version::parse("1.4.1").unwrap();
        assert!(matches!(go(&s).0, Stage::Failed { .. }));
        s.job.running = Version::parse("1.5.0").unwrap();
        assert!(matches!(go(&s).0, Stage::Failed { .. }));
        assert!(s.fake.asked.lock().unwrap().is_empty());
    }

    #[test]
    fn older_downloads_are_removed() {
        let s = setup("dl-old");
        let old = s.dir.join("v1.3.9");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("x"), "x").unwrap();
        assert!(go(&s).0.ready().is_some());
        assert!(!old.exists());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_mac_zip_is_unpacked_and_its_bundle_checked() {
        let build = crate::project::tests::temp_dir("dl-mac-build");
        let zip_for = |version: &str, id_ok: bool| {
            let app = build.join(format!("{version}{id_ok}")).join("OpenDTF.app");
            crate::update_install::tests::fake_app(&app, version, "new");
            if !id_ok {
                let p = app.join("Contents/Info.plist");
                let t = std::fs::read_to_string(&p).unwrap();
                std::fs::write(&p, t.replace(install::BUNDLE_ID, "com.other.app")).unwrap();
            }
            let zip = build.join(format!("{version}{id_ok}.zip"));
            let st = std::process::Command::new("/usr/bin/ditto")
                .args(["-c", "-k", "--keepParent"])
                .arg(&app)
                .arg(&zip)
                .status()
                .unwrap();
            assert!(st.success());
            std::fs::read(zip).unwrap()
        };
        const ZIP: &str = "OpenDTF-1.4.1-macos-universal.zip";
        let make = |data: Vec<u8>, tag: &str| {
            let key = TestKey::new();
            let sums = sums_for(&[(ZIP, &data)]);
            let sig = key.sign(sums.as_bytes(), TAG);
            let release = rel(&[(ZIP, data.len()), (SUMS_NAME, 1), (SIG_NAME, 1)]);
            let kind = Kind::MacApp {
                app: "/nowhere/OpenDTF.app".into(),
            };
            let dir = crate::project::tests::temp_dir(tag).join(DIR);
            let job = Job {
                assets: install::assets_for(&kind, &release).unwrap(),
                release,
                kind,
                dir: dir.clone(),
                running: Version::parse("1.4.0").unwrap(),
            };
            let fake = Fake::new(vec![
                (ZIP.into(), data),
                (SUMS_NAME.into(), sums.into_bytes()),
                (SIG_NAME.into(), sig),
            ]);
            (run(&job, &fake, Some(&key.public()), &mut |_| {}), dir)
        };
        let (end, _) = make(zip_for("1.4.1", true), "dl-mac-ok");
        let r = end.ready().expect("ready");
        assert!(r.staged.files[0].0.ends_with("unpacked/OpenDTF.app"));
        assert!(install::check_bundle(&r.staged.files[0].0, "1.4.1").is_ok());
        // Signed but not the version the release says, or not OpenDTF.
        let (end, dir) = make(zip_for("1.4.2", true), "dl-mac-ver");
        assert!(unverified(&end));
        assert_eq!(left(&dir), 0);
        let (end, _) = make(zip_for("1.4.1", false), "dl-mac-id");
        assert!(unverified(&end));
    }

    #[test]
    fn release_notes_are_plain_text() {
        let md = "## What's new\n\n- **Faster** export ([#12](https://github.com/x/pull/12))\n\
                  * Fix `crash`\n<script>alert(1)</script>\n![logo](https://x/y.png)\n\
                  Plain <b>bold</b> line.\n```\n<html>code</html>\n```\n<!-- hidden -->\n\
                  **Full Changelog**: https://github.com/x/compare/a...b";
        let b = notes_blocks(md);
        assert_eq!(
            b,
            [
                Block::Heading("What's new".into()),
                Block::Bullet("Faster export (#12)".into()),
                Block::Bullet("Fix crash".into()),
                Block::Para("alert(1)".into()),
                Block::Para("Plain bold line.".into()),
                Block::Para("code".into()),
                Block::Para("Full Changelog: https://github.com/x/compare/a...b".into()),
            ]
        );
        assert!(notes_blocks("").is_empty());
        // Unclosed brackets and multibyte text don't panic.
        notes_blocks("[unclosed](x ![ é ✓ [a]( ");
    }
}

/// The automatic update in the app: who gets it, when it installs, and
/// what the user sees.
#[cfg(test)]
mod flow_tests {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use rune::{Env, Runtime};

    use super::*;
    use crate::{Item, PrintFlow, device};

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    fn rel(tag: &str) -> Release {
        let shown = tag.trim_start_matches('v');
        let core = shown.split('-').next().unwrap();
        let names = [
            format!("OpenDTF-{core}-macos-universal.zip"),
            format!("OpenDTF-{core}-windows-x86_64-setup.exe"),
            format!("OpenDTF-{core}-x86_64.AppImage"),
            format!("OpenDTF-{core}-aarch64.AppImage"),
            SUMS_NAME.into(),
            SIG_NAME.into(),
        ];
        Release {
            tag: tag.into(),
            html_url: format!("https://github.com/Astryx-Labs/opendtf/releases/tag/{tag}"),
            assets: names
                .into_iter()
                .map(|n| Asset {
                    url: format!("{DOWNLOAD_PREFIX}{tag}/{n}"),
                    name: n,
                    size: 1000,
                })
                .collect(),
            notes: "## Fixes\n- Faster export".into(),
            ..Default::default()
        }
    }

    /// An AppImage install (in a temp folder) with its settings folder.
    fn state(tag: &str) -> (State, PathBuf) {
        let dir = crate::project::tests::temp_dir(tag);
        let mut s = State::default();
        s.project.dir = Some(dir.clone());
        let ai = dir.join("OpenDTF.AppImage");
        std::fs::write(&ai, "old").unwrap();
        s.install_kind = Kind::AppImage { path: ai };
        s.update_test_key = Some(true);
        (s, dir)
    }

    fn ready(s: &State, tag: &str) -> Stage {
        let dir = s.update_dir().unwrap();
        let r = rel(tag);
        Stage::Ready(Box::new(Ready {
            staged: Staged {
                files: vec![(dir.join("new.AppImage"), "AB12".into())],
                dir,
                version: r.version().unwrap(),
            },
            release: r,
            at: 0,
        }))
    }

    #[test]
    fn without_the_real_key_updates_are_only_announced() {
        let (mut s, _) = state("flow-key");
        s.update_test_key = Some(false);
        let r = rel("v1.4.1");
        assert_eq!(
            s.update_notice_reason(&r),
            Some("This build can't verify updates, so it doesn't install them.")
        );
        assert!(s.update_job_for(&r, v("1.4.0")).is_none());
        // The real build carries the project's key.
        s.update_test_key = None;
        assert!(s.has_update_key());
        // With a key it installs itself.
        s.update_test_key = Some(true);
        assert_eq!(s.update_notice_reason(&r), None);
        let job = s.update_job_for(&r, v("1.4.0")).unwrap();
        assert_eq!(job.assets.len(), 1);
        assert!(job.assets[0].name.ends_with(".AppImage"));
        assert_eq!(job.dir, s.update_dir().unwrap());
    }

    #[test]
    fn stable_users_get_stable_releases_rc_users_both_never_older() {
        let (mut s, _) = state("flow-channel");
        let job = |s: &State, tag: &str, run: &str| s.update_job_for(&rel(tag), v(run)).is_some();
        assert!(job(&s, "v1.4.1", "1.4.0"));
        assert!(!job(&s, "v1.4.1-rc.1", "1.4.0"), "stable users: no rc");
        assert!(job(&s, "v1.4.1-rc.2", "1.4.1-rc.1"), "rc users: newer rc");
        assert!(
            job(&s, "v1.4.1", "1.4.1-rc.3"),
            "rc users: the stable release"
        );
        assert!(!job(&s, "v1.4.0", "1.4.0"), "not the same version");
        assert!(!job(&s, "v1.3.9", "1.4.0"), "never a downgrade");
        s.prefs.prefs.update_skip = "v1.4.1".into();
        assert!(!job(&s, "v1.4.1", "1.4.0"), "skipped");
        assert!(job(&s, "v1.4.2", "1.4.0"), "the next one is offered again");
        // Notice-only installs (a .deb, a disk image) never download.
        s.install_kind = Kind::NoticeOnly(crate::update_install::NOTICE_PACKAGE);
        assert!(!job(&s, "v1.4.2", "1.4.0"));
        assert_eq!(
            s.update_notice_reason(&rel("v1.4.2")),
            Some(crate::update_install::NOTICE_PACKAGE)
        );
    }

    #[test]
    fn checks_off_or_automatic_updates_off_never_download_or_install() {
        let (mut s, _) = state("flow-off");
        let r = rel("v1.4.1");
        s.updater.set(ready(&s, "v1.4.1"));
        assert!(s.update_ready().is_some());
        // Checks off: everything is off.
        s.prefs.prefs.check_updates = false;
        assert!(s.prefs.prefs.auto_install, "on by default, but…");
        assert!(s.update_job_for(&r, v("1.4.0")).is_none());
        assert_eq!(s.update_notice_reason(&r), Some("Update checks are off."));
        assert!(s.update_ready().is_none());
        assert!(!s.install_update_on_quit());
        assert!(s.update_helpers.is_empty());
        s.set_check_updates(false);
        assert_eq!(s.updater.stage(), Stage::Idle, "a download is stopped");
        // Automatic updates off: announced only.
        let (mut s, _) = state("flow-auto-off");
        s.updater.set(ready(&s, "v1.4.1"));
        s.set_auto_install(false);
        assert!(s.update_job_for(&r, v("1.4.0")).is_none());
        assert_eq!(
            s.update_notice_reason(&r),
            Some("Automatic updates are off.")
        );
        assert_eq!(s.updater.stage(), Stage::Idle);
        s.updater.set(ready(&s, "v1.4.1"));
        assert!(!s.install_update_on_quit());
        assert!(s.update_helpers.is_empty());
        // Skipped after it was downloaded: not installed.
        let (mut s, _) = state("flow-skip");
        s.updater.set(ready(&s, "v1.4.1"));
        s.skip_update("v1.4.1".into());
        assert!(!s.install_update_on_quit());
        // Nothing ever downloads in tests (no network).
        assert!(!update::network_allowed());
    }

    #[test]
    fn preferences_from_1_3_get_automatic_updates_unless_checks_are_off() {
        let dir = crate::project::tests::temp_dir("flow-prefs13");
        let path = crate::prefs::Prefs::path(&dir);
        std::fs::write(
            &path,
            r#"{"version":1,"check_updates":true,"update_checked_at":5,"update_skip":"v1.3.1"}"#,
        )
        .unwrap();
        let p = crate::prefs::Prefs::load(&dir);
        assert!(p.auto_install, "on by default for 1.3 users");
        assert_eq!(p.update_installing, None);
        assert_eq!(p.update_skip, "v1.3.1", "kept");
        std::fs::write(&path, r#"{"version":1,"check_updates":false}"#).unwrap();
        let p = crate::prefs::Prefs::load(&dir);
        let (mut s, _) = state("flow-prefs13-off");
        s.prefs.prefs = p;
        assert!(!s.prefs.prefs.check_updates);
        assert!(s.update_job_for(&rel("v1.4.1"), v("1.4.0")).is_none());
        s.updater.set(ready(&s, "v1.4.1"));
        assert!(s.update_ready().is_none(), "checks off: fully off");
        // Saved and read back.
        let p = crate::prefs::Prefs {
            auto_install: false,
            ..Default::default()
        };
        p.save(&dir).unwrap();
        assert!(!crate::prefs::Prefs::load(&dir).auto_install);
    }

    /// A sheet with one design, printer tools on.
    fn sheet(tag: &str) -> (State, PathBuf) {
        let (mut s, dir) = state(tag);
        let img = image::RgbaImage::from_fn(120, 80, |x, y| {
            image::Rgba([(x * 2) as u8, (y * 3) as u8, 90, 255])
        });
        let mut it = Item::new("badge.png", img, 40.0);
        it.x_mm = 5.0;
        it.y_mm = 5.0;
        s.items.push(it);
        crate::scenes::render_all_now(&mut s);
        s.prefs.prefs.printer_tools = true;
        (s, dir)
    }

    #[test]
    fn an_update_never_installs_while_printing_or_with_jobs_queued() {
        use opendtf_usb::sim_wire::{SimHandle, sim_printer};
        let (mut s, dir) = sheet("flow-idle");
        s.jobs.dir = Some(dir.join("queue"));
        s.start_printer_service();
        s.link = device::Link::Ready;
        s.device.lock().unwrap().link = device::Link::Ready;
        let sims: Arc<Mutex<Vec<SimHandle>>> = Default::default();
        {
            let sims = sims.clone();
            s.sim_printer = Some(Box::new(move || {
                let (p, sim) = sim_printer(13_000);
                sims.lock().unwrap().push(sim);
                p
            }));
        }
        s.updater.set(ready(&s, "v1.4.1"));
        assert!(!s.update_waits(), "idle");
        // Queued, not started: waits.
        s.sim_pause_at_start = true;
        s.add_to_queue();
        assert!(s.update_waits(), "the queue has a job");
        assert!(!s.install_update_on_quit());
        s.queue_toggle();
        let t = Instant::now();
        while s.print_flow.printing().is_none() {
            s.poll_print();
            s.pump_queue();
            assert!(t.elapsed() < Duration::from_secs(60), "never started");
            std::thread::sleep(Duration::from_millis(2));
        }
        // Printing: refused, on quit and with Restart to install.
        assert!(s.update_waits());
        assert!(!s.install_update_on_quit());
        assert!(s.update_helpers.is_empty());
        assert_eq!(s.prefs.prefs.update_installing, None);
        s.toggle_pause();
        let t = Instant::now();
        while s.jobs.active.is_some() || !matches!(s.print_flow, PrintFlow::Idle) {
            s.poll_print();
            s.pump_queue();
            if s.jobs.active.is_some() {
                assert!(s.update_waits());
            }
            assert!(t.elapsed() < Duration::from_secs(120), "never finished");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(s.jobs.history[0].outcome.ok(), "{:?}", s.jobs.history[0]);
        // Maintenance panels open: waits too.
        s.maint_open = true;
        assert!(s.update_waits());
        s.maint_open = false;
        s.print_flow = PrintFlow::MaintConfirm(crate::print::MaintOp::Clean);
        assert!(s.update_waits(), "a maintenance dialog");
        s.print_flow = PrintFlow::Idle;
        // Idle and the queue empty: installs on quit, with What's new noted.
        assert!(!s.update_waits());
        s.update_restart = true;
        assert!(s.install_update_on_quit());
        assert_eq!(s.update_helpers.len(), 1);
        let args: Vec<String> = s.update_helpers[0]
            .args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args[1], crate::update_install::APPIMAGE_SCRIPT);
        assert_eq!(args[3], std::process::id().to_string());
        assert_eq!(args[7], "1", "Restart to install opens it again");
        assert!(!s.update_restart);
        let i = s.prefs.prefs.update_installing.clone().unwrap();
        assert_eq!(i.tag, "v1.4.1");
        assert!(i.notes.contains("Faster export"));
        assert!(
            crate::prefs::Prefs::load(&dir).update_installing.is_some(),
            "saved before the helper starts"
        );
        let sims = sims.lock().unwrap();
        let sim = sims[0].lock().unwrap();
        assert!(sim.violations.is_empty(), "{:?}", sim.violations);
    }

    #[test]
    fn whats_new_shows_once_after_an_update() {
        let (mut s, dir) = state("flow-whats-new");
        s.prefs.prefs.update_installing = Some(Installing {
            from: "1.4.0".into(),
            tag: "v1.4.1".into(),
            notes: "- Faster export".into(),
            html_url: "https://github.com/Astryx-Labs/opendtf/releases/tag/v1.4.1".into(),
        });
        s.prefs.prefs.save(&dir).unwrap();
        s.finish_previous_update_as(Some(v("1.4.1")));
        let w = s.whats_new.clone().unwrap();
        assert_eq!((w.version.as_str(), w.from.as_str()), ("1.4.1", "1.4.0"));
        assert!(s.modal_open());
        assert_eq!(crate::prefs::Prefs::load(&dir).update_installing, None);
        s.whats_new = None;
        s.finish_previous_update_as(Some(v("1.4.1")));
        assert_eq!(s.whats_new, None, "once");
        // Still the old version: no What's new, the helper's reason.
        let (mut s, dir) = state("flow-failed");
        s.prefs.prefs.update_installing = Some(Installing {
            tag: "v1.4.1".into(),
            ..Default::default()
        });
        let _ = dir;
        let up = s.update_dir().unwrap();
        std::fs::create_dir_all(&up).unwrap();
        std::fs::write(
            up.join(crate::update_install::RESULT_FILE),
            "failed the installer stopped (exit code 5)\n",
        )
        .unwrap();
        s.finish_previous_update_as(Some(v("1.4.0")));
        assert_eq!(s.whats_new, None);
        let m = s.message.clone().unwrap();
        assert!(m.contains("1.4.1") && m.contains("exit code 5"), "{m}");
        assert_eq!(s.prefs.prefs.update_installing, None);
    }

    // ── the UI ──

    fn app(s: State) -> Runtime<State> {
        let mut rt = Runtime::new(s, crate::view::view, (1440.0, 900.0), Env::new(true, 1.0));
        settle(&mut rt);
        rt
    }

    fn settle(rt: &mut Runtime<State>) {
        rt.invalidate();
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
    }

    fn words(rt: &Runtime<State>) -> Vec<String> {
        rt.elements()
            .into_iter()
            .filter(|e| !e.exiting)
            .flat_map(|e| [e.text, e.label, e.accessible_name, e.key])
            .flatten()
            .collect()
    }

    fn shows(rt: &Runtime<State>, t: &str) -> bool {
        words(rt).iter().any(|w| w.contains(t))
    }

    fn click(rt: &mut Runtime<State>, key: &str) {
        let r = rt
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("no {key}"))
            .rect;
        let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        settle(rt);
    }

    #[test]
    fn the_welcome_dialog_keeps_opendtf_up_to_date_unless_unchecked() {
        let (mut s, dir) = state("flow-welcome");
        s.welcome = Some(true);
        let mut rt = app(s);
        assert!(shows(&rt, "Keep OpenDTF up to date automatically"));
        assert!(shows(&rt, "You can change these anytime in Settings."));
        assert!(rt.state.welcome_updates, "checked by default");
        click(&mut rt, "welcome-continue");
        assert!(rt.state.prefs.prefs.auto_install);
        // Unchecked: saved off.
        let (mut s, _) = state("flow-welcome-off");
        s.project.dir = Some(dir.clone());
        s.welcome = Some(false);
        let mut rt = app(s);
        click(&mut rt, "welcome-updates");
        assert!(!rt.state.welcome_updates);
        click(&mut rt, "welcome-continue");
        assert_eq!(rt.state.welcome, None);
        assert!(!rt.state.prefs.prefs.auto_install);
        assert!(!crate::prefs::Prefs::load(&dir).auto_install, "saved");
        assert!(!crate::prefs::Prefs::load(&dir).printer_tools);
    }

    #[test]
    fn the_chip_says_ready_or_after_printing_and_restart_waits() {
        let (mut s, _) = sheet("flow-chip");
        s.updater.set(ready(&s, "v1.4.1"));
        s.update_open = true;
        let mut rt = app(s);
        assert!(shows(&rt, "Update ready"));
        assert!(shows(&rt, "OpenDTF 1.4.1 is ready to install"));
        click(&mut rt, "update-restart");
        assert_eq!(
            rt.state.project.prompt,
            Some(crate::project::After::RestartToUpdate),
            "unsaved changes are asked about first, as on quit"
        );
        // Printing: "Update after printing", Restart does nothing.
        let (mut s, _) = sheet("flow-chip-busy");
        s.updater.set(ready(&s, "v1.4.1"));
        crate::scenes::fake_printing(&mut s);
        s.update_open = true;
        let mut rt = app(s);
        assert!(shows(&rt, "Update after printing"));
        assert!(shows(&rt, "OpenDTF 1.4.1 will install after printing"));
        click(&mut rt, "update-restart");
        assert_eq!(rt.state.project.prompt, None);
        assert!(!rt.state.update_restart);
        // Settings › Updates.
        let (mut s, _) = sheet("flow-prefs");
        s.updater.set(ready(&s, "v1.4.1"));
        s.open_prefs();
        s.prefs_open_page(crate::prefs::Page::Updates);
        let rt = app(s);
        assert!(shows(&rt, "Install updates automatically"));
        assert!(shows(&rt, "OpenDTF 1.4.1 is downloaded and ready"));
        assert!(shows(&rt, "built and signed by the OpenDTF project"));
        assert!(shows(&rt, "All release notes"));
    }

    #[test]
    fn whats_new_is_plain_text_and_closes_with_got_it() {
        let (mut s, _) = state("flow-whats-new-ui");
        s.whats_new = Some(WhatsNew {
            version: "1.4.1".into(),
            from: "1.4.0".into(),
            notes: "## Fixes\n- **Faster** export\n<script>x()</script>".into(),
            html_url: "https://github.com/Astryx-Labs/opendtf/releases/tag/v1.4.1".into(),
            ahead: false,
        });
        let mut rt = app(s);
        assert!(shows(&rt, "What's new in OpenDTF 1.4.1"));
        assert!(shows(&rt, "Updated from 1.4.0"));
        assert!(shows(&rt, "Faster export"));
        assert!(
            !words(&rt)
                .iter()
                .any(|w| w.contains("<script>") || w.contains("**"))
        );
        click(&mut rt, "whats-new-ok");
        assert_eq!(rt.state.whats_new, None);
    }

    #[test]
    fn whats_new_before_installing_shows_the_notes_with_close() {
        let (mut s, _) = state("flow-whats-new-ahead");
        s.whats_new = Some(WhatsNew {
            version: "1.7.3".into(),
            from: "1.7.2".into(),
            notes: "## Fixes\n- The queue keeps its order".into(),
            html_url: "https://github.com/Astryx-Labs/opendtf/releases/tag/v1.7.3".into(),
            ahead: true,
        });
        let mut rt = app(s);
        assert!(shows(&rt, "What's new in OpenDTF 1.7.3"));
        assert!(shows(&rt, "Available · you have 1.7.2"));
        assert!(shows(&rt, "Release notes on opendtf.dev"));
        assert!(!shows(&rt, "Updated from 1.7.2"));
        assert!(shows(&rt, "The queue keeps its order"));
        click(&mut rt, "whats-new-ok");
        assert_eq!(rt.state.whats_new, None);
    }
}
