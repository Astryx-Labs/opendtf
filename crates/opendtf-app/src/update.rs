//! Update check: asks GitHub at each launch, and once a day while the app
//! stays open, whether a newer OpenDTF is out, and says so quietly (status bar, Help → About). Downloading and
//! installing a release it found is [`crate::updater`]'s job (only with
//! automatic updates on, and only a release whose signature verifies).
//!
//! The request is a plain `GET` of the repository's release list with
//! `User-Agent: OpenDTF/<version>`; nothing else is sent. It runs on a
//! background thread over OpenDTF's own HTTPS (`https.rs`: rustls, the
//! bundled Mozilla root certificates), the same on every system, with no
//! other program needed. Any failure (offline, rate limit) is silent.
//!
//! Channels: a release candidate is offered newer release candidates and
//! stable releases; a stable release only stable ones. Development builds
//! (no release stamp) are never offered updates.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// The release list (newest first, drafts only for maintainers).
pub const RELEASES_URL: &str =
    "https://api.github.com/repos/Astryx-Labs/opendtf/releases?per_page=20";
/// The one-line Windows update (the same as the install).
pub const INSTALL_PS1: &str =
    "irm https://github.com/Astryx-Labs/opendtf/releases/latest/download/install.ps1 | iex";
/// How often the automatic check runs.
pub const CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// The whole request, seconds.
const TIMEOUT_SECS: u32 = 10;
/// The most of GitHub's reply we read.
const MAX_REPLY: usize = 4 << 20;

// ── versions ──────────────────────────────────────────────────────────

/// `X.Y.Z` or `X.Y.Z-rc.N`, ordered as semver: 1.0.0-rc.15 < 1.0.0 < 1.0.1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    /// The release-candidate number; `None` = a stable release.
    pub rc: Option<u64>,
}

impl Version {
    /// A tag or version: `v1.0.0`, `1.0.0-rc.15`, `1.0.0+build`. Other
    /// pre-release kinds (`-beta.1`) aren't ours and return `None`.
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim().trim_start_matches('v');
        let s = s.split('+').next()?;
        let (core, pre) = match s.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (s, None),
        };
        let mut n = core.split('.').map(|p| p.parse::<u64>().ok());
        let (major, minor, patch) = (n.next()??, n.next()??, n.next()??);
        if n.next().is_some() {
            return None;
        }
        let rc = match pre {
            None => None,
            Some(p) => Some(p.strip_prefix("rc.")?.parse::<u64>().ok()?),
        };
        Some(Self {
            major,
            minor,
            patch,
            rc,
        })
    }

    pub fn is_stable(&self) -> bool {
        self.rc.is_none()
    }
}

impl Ord for Version {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(o.major, o.minor, o.patch))
            .then_with(|| match (self.rc, o.rc) {
                (None, None) => std::cmp::Ordering::Equal,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (Some(_), None) => std::cmp::Ordering::Less,
                (Some(a), Some(b)) => a.cmp(&b),
            })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if let Some(n) = self.rc {
            write!(f, "-rc.{n}")?;
        }
        Ok(())
    }
}

/// The running release, `None` for a development build.
pub fn running() -> Option<Version> {
    opendtf_protocol::version::release().and_then(Version::parse)
}

// ── releases ──────────────────────────────────────────────────────────

/// A published release, as much as the update notice needs (also kept in
/// the preferences so the notice shows at launch without asking again).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Release {
    /// `v1.0.1`.
    pub tag: String,
    /// The release page ("What's new").
    pub html_url: String,
    /// The macOS disk image.
    pub dmg_url: Option<String>,
    /// The Windows installer.
    pub exe_url: Option<String>,
    /// Every file of the release (the automatic update picks its own).
    pub assets: Vec<Asset>,
    /// The release notes (GitHub's Markdown, shortened), for What's new.
    pub notes: String,
}

/// A file of a release.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Asset {
    pub name: String,
    /// `https://github.com/<repo>/releases/download/<tag>/<name>`.
    pub url: String,
    /// Bytes, as GitHub reports it.
    pub size: u64,
}

/// The longest release notes kept.
pub const MAX_NOTES: usize = 20_000;

impl Release {
    pub fn version(&self) -> Option<Version> {
        Version::parse(&self.tag)
    }

    /// `1.0.1` (the tag without the `v`).
    pub fn shown(&self) -> &str {
        self.tag.trim_start_matches('v')
    }
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<GhAsset>,
    #[serde(default)]
    body: Option<String>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

/// GitHub's release list (`GET /repos/…/releases`), drafts left out.
pub fn parse_releases(json: &str) -> Result<Vec<Release>, String> {
    let list: Vec<GhRelease> = serde_json::from_str(json).map_err(|e| e.to_string())?;
    Ok(list
        .into_iter()
        .filter(|r| !r.draft)
        .map(|r| {
            let asset = |suffix: &str| {
                r.assets
                    .iter()
                    .find(|a| a.name.ends_with(suffix))
                    .map(|a| a.browser_download_url.clone())
            };
            Release {
                dmg_url: asset(".dmg"),
                exe_url: asset("-setup.exe"),
                assets: r
                    .assets
                    .iter()
                    .map(|a| Asset {
                        name: a.name.clone(),
                        url: a.browser_download_url.clone(),
                        size: a.size,
                    })
                    .collect(),
                notes: r.body.unwrap_or_default().chars().take(MAX_NOTES).collect(),
                tag: r.tag_name,
                html_url: r.html_url,
            }
        })
        .collect())
}

/// The newest release worth offering to `running`: strictly newer, and
/// stable unless `running` is itself a release candidate. The channel goes by
/// the tag, not GitHub's pre-release flag (release candidates are marked as
/// full releases while no stable release exists).
pub fn pick(releases: &[Release], running: &Version) -> Option<Release> {
    releases
        .iter()
        .filter_map(|r| r.version().map(|v| (v, r)))
        .filter(|(v, _)| v > running && (v.is_stable() || !running.is_stable()))
        .max_by_key(|(v, _)| *v)
        .map(|(_, r)| r.clone())
}

/// The automatic check is due again while the app stays open: never
/// checked, a day has passed, or the clock went back. (Every launch checks.)
pub fn due(last_secs: u64, now_secs: u64) -> bool {
    last_secs == 0 || now_secs < last_secs || now_secs - last_secs >= CHECK_EVERY.as_secs()
}

/// What the open app does about the automatic check ([`while_open`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    /// Automatic checks are off, or the launch check hasn't run.
    Never,
    CheckNow,
    /// Look again then.
    In(Duration),
}

/// While the app stays open: check again a day after the last automatic
/// check (`tried_at`, 0 = the launch hasn't checked yet), not while
/// printing (a minute later instead).
pub fn while_open(on: bool, tried_at: u64, now: u64, printing: bool) -> Next {
    if !on || tried_at == 0 {
        return Next::Never;
    }
    if due(tried_at, now) {
        return if printing {
            Next::In(Duration::from_secs(60))
        } else {
            Next::CheckNow
        };
    }
    Next::In(Duration::from_secs(
        (tried_at + CHECK_EVERY.as_secs())
            .saturating_sub(now)
            .max(1),
    ))
}

/// Seconds since 1970.
pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

// ── the check ─────────────────────────────────────────────────────────

/// The last check's outcome.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Status {
    /// Not checked in this session.
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    /// Couldn't reach GitHub (or read its answer); the reason, for the
    /// manual check.
    Failed(String),
}

#[derive(Debug, Clone, Default)]
pub struct Shared {
    pub status: Status,
    /// Bumped when a check finishes, so the app persists it once.
    pub generation: u64,
}

static STATE: Mutex<Shared> = Mutex::new(Shared {
    status: Status::Idle,
    generation: 0,
});
static WAKER: std::sync::OnceLock<rune::Waker> = std::sync::OnceLock::new();
/// Off unless the app allows it: headless renders, scenes and tests never
/// reach the network.
static NETWORK: AtomicBool = AtomicBool::new(false);

pub fn set_waker(w: rune::Waker) {
    let _ = WAKER.set(w);
}

/// The interactive app may ask GitHub (never called headless or in tests).
pub fn allow_network() {
    NETWORK.store(true, Ordering::Relaxed);
}

fn with<R>(f: impl FnOnce(&mut Shared) -> R) -> R {
    f(&mut STATE.lock().unwrap_or_else(|p| p.into_inner()))
}

pub fn snapshot() -> Shared {
    with(|s| s.clone())
}

/// Show a known result without asking (a release remembered from an earlier
/// check, or a scene). Doesn't bump the generation.
pub fn seed(status: Status) {
    with(|s| s.status = status);
}

/// The interactive app may reach the network (the check and, with
/// automatic updates, the download).
pub fn network_allowed() -> bool {
    NETWORK.load(Ordering::Relaxed)
}

/// Ask GitHub in the background, unless a check is already running or this
/// is a development build.
pub fn check() {
    let Some(running) = running() else {
        with(|s| {
            s.status = Status::Failed("this is a development build".into());
            s.generation += 1;
        });
        return;
    };
    if !with(|s| {
        let start = s.status != Status::Checking;
        if start {
            s.status = Status::Checking;
        }
        start
    }) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("opendtf-update".into())
        .spawn(move || {
            let status = match fetch().and_then(|j| parse_releases(&j)) {
                Ok(list) => pick(&list, &running).map_or(Status::UpToDate, Status::Available),
                Err(e) => Status::Failed(e),
            };
            finish(status);
        });
    if spawned.is_err() {
        finish(Status::Failed("couldn't start the check".into()));
    }
}

fn finish(status: Status) {
    with(|s| {
        s.status = status;
        s.generation += 1;
    });
    if let Some(w) = WAKER.get() {
        w();
    }
}

/// GitHub's release list, over OpenDTF's own HTTPS (certificates checked
/// against the bundled Mozilla roots). A redirect is followed only to
/// another https URL on GitHub's API host.
pub(crate) fn fetch() -> Result<String, String> {
    if !NETWORK.load(Ordering::Relaxed) {
        return Err("network checks are off here".into());
    }
    let agent = format!("OpenDTF/{}", opendtf_protocol::version::display());
    let lim = crate::https::Limits {
        connect: Duration::from_secs(5),
        total: Duration::from_secs(u64::from(TIMEOUT_SECS)),
        max_body: MAX_REPLY as u64,
        cancel: None,
    };
    let mut url = RELEASES_URL.to_string();
    for _ in 0..3 {
        let mut body = Vec::new();
        let r = crate::https::get(
            &url,
            &[
                ("Accept", "application/vnd.github+json"),
                ("X-GitHub-Api-Version", "2022-11-28"),
                ("User-Agent", &agent),
            ],
            &lim,
            &mut |b| {
                body.extend_from_slice(b);
                Ok(())
            },
        )?;
        match r.status {
            200 => return String::from_utf8(body).map_err(|e| e.to_string()),
            301 | 302 | 303 | 307 | 308 => {
                let next = r.header("location").unwrap_or("").to_string();
                if crate::updater::https_host(&next) != Some("api.github.com") {
                    return Err("GitHub redirected the check somewhere else".into());
                }
                url = next;
            }
            c => return Err(format!("GitHub answered {c}")),
        }
    }
    Err("too many redirects".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The real check and a real release file over OpenDTF's HTTPS
    /// (certificates verified; GitHub's redirect to its asset host
    /// followed one checked hop at a time). Network: run by hand with
    /// `cargo test -- --ignored real_github`.
    #[test]
    #[ignore]
    fn real_github_check_and_download() {
        NETWORK.store(true, Ordering::Relaxed);
        let list = fetch().unwrap();
        assert!(
            list.contains("tag_name"),
            "{}",
            &list[..list.len().min(200)]
        );
        let tag = list
            .split("\"tag_name\":\"")
            .nth(1)
            .and_then(|t| t.split('"').next())
            .unwrap()
            .to_string();
        let url = format!("{}{tag}/SHA256SUMS.txt", crate::updater::DOWNLOAD_PREFIX);
        let dest = std::env::temp_dir().join(format!("opendtf-real-sums-{}", std::process::id()));
        let f = crate::updater::HttpsFetch {
            cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        };
        use crate::updater::Fetch;
        f.fetch(&url, &dest, 1 << 20, &mut |_| {}).unwrap();
        let t = std::fs::read_to_string(&dest).unwrap();
        std::fs::remove_file(&dest).ok();
        eprintln!("{tag}: {} bytes of sums", t.len());
        assert!(t.len() > 64);
    }

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    #[test]
    fn versions_parse_and_order_like_semver() {
        assert_eq!(
            v("v1.0.0-rc.15"),
            Version {
                major: 1,
                minor: 0,
                patch: 0,
                rc: Some(15)
            }
        );
        assert_eq!(v("1.2.3+abc").to_string(), "1.2.3");
        assert!(v("1.0.0-rc.2") < v("1.0.0-rc.10"), "numeric, not text");
        assert!(v("1.0.0-rc.15") < v("1.0.0"));
        assert!(v("1.0.0") < v("1.0.1"));
        assert!(v("1.0.9") < v("1.1.0"));
        assert!(v("1.9.0") < v("2.0.0-rc.1"));
        for bad in ["", "1.0", "1.0.0.0", "1.0.0-beta.1", "v1.x.0", "1.0.0-rc."] {
            assert!(Version::parse(bad).is_none(), "{bad}");
        }
    }

    fn rel(tag: &str) -> Release {
        Release {
            tag: tag.into(),
            html_url: format!("https://example.invalid/{tag}"),
            ..Default::default()
        }
    }

    #[test]
    fn release_candidates_see_candidates_and_stable_releases() {
        let list = [rel("v1.0.0-rc.14"), rel("v1.0.0-rc.16"), rel("v1.0.0")];
        assert_eq!(pick(&list, &v("1.0.0-rc.15")).unwrap().tag, "v1.0.0");
        let list = [rel("v1.0.0-rc.14"), rel("v1.0.0-rc.16")];
        assert_eq!(pick(&list, &v("1.0.0-rc.15")).unwrap().tag, "v1.0.0-rc.16");
        assert_eq!(pick(&list, &v("1.0.0-rc.16")), None, "not strictly newer");
    }

    #[test]
    fn stable_releases_see_only_stable_releases() {
        let list = [rel("v1.0.1-rc.1"), rel("v1.0.0"), rel("v0.9.0")];
        assert_eq!(pick(&list, &v("1.0.0")), None);
        let list = [rel("v1.0.1-rc.1"), rel("v1.0.1"), rel("v1.1.0-rc.2")];
        assert_eq!(pick(&list, &v("1.0.0")).unwrap().tag, "v1.0.1");
        // Unparseable tags are ignored, not offered.
        assert_eq!(pick(&[rel("nightly")], &v("1.0.0")), None);
    }

    /// A hand-written sample of GitHub's reply (not fetched).
    const SAMPLE: &str = r#"[
      {"tag_name": "v1.0.1", "html_url": "https://github.com/Astryx-Labs/opendtf/releases/tag/v1.0.1",
       "draft": false, "prerelease": false, "extra": {"ignored": true},
       "assets": [
         {"name": "OpenDTF-1.0.1-macos-universal.dmg", "browser_download_url": "https://x.invalid/a.dmg"},
         {"name": "OpenDTF-1.0.1-windows-x86_64-setup.exe", "browser_download_url": "https://x.invalid/b.exe"},
         {"name": "OpenDTF-1.0.1-windows-x86_64.zip", "browser_download_url": "https://x.invalid/c.zip"}
       ]},
      {"tag_name": "v1.0.2", "html_url": "https://x.invalid/draft", "draft": true, "assets": []},
      {"tag_name": "v1.0.0", "html_url": "https://x.invalid/v1.0.0"}
    ]"#;

    #[test]
    fn github_replies_parse_without_drafts() {
        let list = parse_releases(SAMPLE).unwrap();
        assert_eq!(
            list.iter().map(|r| r.tag.as_str()).collect::<Vec<_>>(),
            ["v1.0.1", "v1.0.0"]
        );
        assert_eq!(list[0].dmg_url.as_deref(), Some("https://x.invalid/a.dmg"));
        assert_eq!(list[0].exe_url.as_deref(), Some("https://x.invalid/b.exe"));
        assert_eq!(list[1].dmg_url, None);
        assert_eq!(pick(&list, &v("1.0.0-rc.15")).unwrap().shown(), "1.0.1");
        assert!(parse_releases("{\"message\": \"rate limited\"}").is_err());
    }

    #[test]
    fn the_automatic_check_runs_once_a_day() {
        let day = CHECK_EVERY.as_secs();
        assert!(due(0, 1_000), "never checked");
        assert!(!due(1_000, 1_000 + day - 1));
        assert!(due(1_000, 1_000 + day));
        assert!(due(5_000, 1_000), "the clock went back");
        // While open: a day after the last check, never while printing,
        // nothing when off or before the launch check.
        let t = 1_000_000;
        assert_eq!(while_open(false, t, t + day, false), Next::Never);
        assert_eq!(while_open(true, 0, t, false), Next::Never);
        assert_eq!(while_open(true, t, t + day, false), Next::CheckNow);
        assert_eq!(
            while_open(true, t, t + day, true),
            Next::In(Duration::from_secs(60))
        );
        assert_eq!(
            while_open(true, t, t + 10, false),
            Next::In(Duration::from_secs(day - 10))
        );
        assert_eq!(
            while_open(true, t, t - 5, false),
            Next::CheckNow,
            "clock went back"
        );
    }

    /// One test owns the shared status (tests run in parallel).
    #[test]
    fn the_notice_follows_the_check_skips_and_prints() {
        use crate::State;
        let mut s = State::default();
        let r = rel("v9.9.9");
        // A finished check is remembered once (daily limit, launch notice).
        finish(Status::Available(r.clone()));
        assert!(s.poll_update());
        assert!(!s.poll_update(), "only once per check");
        assert_eq!(s.prefs.prefs.update_latest.as_ref(), Some(&r));
        assert!(s.prefs.prefs.update_checked_at > 0);
        assert_eq!(s.update_notice(), Some(r.clone()));
        // Skipped: no automatic notice.
        s.skip_update(r.tag.clone());
        assert_eq!(s.update_notice(), None);
        s.prefs.prefs.update_skip.clear();
        // Checks off: none either.
        s.prefs.prefs.check_updates = false;
        assert_eq!(s.update_notice(), None);
        s.prefs.prefs.check_updates = true;
        assert_eq!(s.update_notice(), Some(r));
        // A failure keeps what a good check found.
        let at = s.prefs.prefs.update_checked_at;
        finish(Status::Failed("offline".into()));
        assert!(s.poll_update());
        assert_eq!(s.prefs.prefs.update_checked_at, at);
        assert!(s.prefs.prefs.update_latest.is_some());
        // Up to date clears it.
        finish(Status::UpToDate);
        assert!(s.poll_update());
        assert_eq!(s.prefs.prefs.update_latest, None);
        assert_eq!(s.update_notice(), None);
        seed(Status::Idle);
    }

    #[test]
    fn tests_never_reach_the_network() {
        assert!(!NETWORK.load(Ordering::Relaxed));
        assert!(fetch().unwrap_err().contains("off"));
    }
}
