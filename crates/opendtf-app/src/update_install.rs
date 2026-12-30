//! Installing a downloaded, verified update: how this copy of OpenDTF was
//! installed ([`Kind`]), which release files it needs, and the small helper
//! that replaces it after the app has quit.
//!
//! The helper runs detached from the app, waits for the app's process to
//! end (it never touches a running app), then
//!
//! - macOS: copies the verified, unpacked `OpenDTF.app` next to the
//!   installed one, checks its bundle identifier, version and executable,
//!   renames the old app to a backup, renames the new one into place,
//!   checks it again and removes the backup; any failure puts the backup
//!   back. A read-only or unwritable location (the disk image, a translocated
//!   app, an `/Applications` the user can't write to) is notice-only.
//! - Windows, installed with the setup .exe: re-checks the installer's
//!   SHA-256, runs it silently (Windows asks for administrator permission:
//!   the installer is per machine) with the printer driver task off, so an
//!   update never changes the printer's driver. Installed with install.ps1
//!   (per user): the verified zip is unpacked next to the install and a copy
//!   of the new OpenDTF.exe swaps it in (`--update-apply`, see
//!   [`crate::win_install`]; no PowerShell, no permission prompt). A
//!   portable zip is notice-only.
//! - Linux AppImage (`$APPIMAGE`): copies the new AppImage beside the old,
//!   makes it executable, keeps a backup, renames it into place and removes
//!   the backup; any failure puts the backup back. A .deb or tarball install
//!   is notice-only (the package manager or the new download updates it).
//!
//! With Restart to install the helper opens OpenDTF again afterwards (the
//! old one if the update failed). It writes `ok` or `failed <why>` to
//! [`RESULT_FILE`] for the next launch.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::update::{Asset, Release, Version};

/// The macOS bundle identifier (packaging/macos/Info.plist.in).
pub const BUNDLE_ID: &str = "org.opendtf.app";
/// The bundle's executable (`CFBundleExecutable`).
pub const BUNDLE_EXE: &str = "opendtf-app";
/// The helper's outcome, in the staging folder.
pub const RESULT_FILE: &str = "install-result.txt";
/// The helper's log, in the staging folder.
pub const LOG_FILE: &str = "install.log";

/// How this OpenDTF was installed, and so how it updates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// macOS: the running `.app` bundle, in a folder the user can write.
    MacApp { app: PathBuf },
    /// Windows: installed by the setup .exe (Inno Setup; `unins000.exe`
    /// beside `OpenDTF.exe`).
    WindowsSetup { exe: PathBuf },
    /// Windows: installed by install.ps1 (its marker, or the older
    /// `uninstall.ps1`, beside it).
    WindowsScript { exe: PathBuf },
    /// Linux: the AppImage file (`$APPIMAGE`).
    AppImage { path: PathBuf },
    /// Can't update itself: the reason, shown with the "is out" notice.
    NoticeOnly(&'static str),
}

impl Kind {
    pub fn installs(&self) -> bool {
        !matches!(self, Kind::NoticeOnly(_))
    }
}

pub const NOTICE_DEV: &str = "This is a development build.";
pub const NOTICE_READ_ONLY: &str = "OpenDTF is running from a read-only place (the disk image?) or a folder you can't \
     change. Move it to Applications to update automatically.";
pub const NOTICE_PORTABLE: &str = "This is the portable zip: update it with the new download.";
pub const NOTICE_PACKAGE: &str = "Installed with a .deb or the tarball: update it with your package manager or the \
     new download.";
pub const NOTICE_OS: &str = "Automatic updates aren't available on this system.";

/// The `.app` an executable runs from (`…/OpenDTF.app/Contents/MacOS/x`).
pub fn bundle_of(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let app = contents.parent()?;
    (macos.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && app.extension().is_some_and(|e| e == "app"))
    .then(|| app.to_path_buf())
}

/// A folder this user can create (and remove) a file in: a real check,
/// not the permission bits (a read-only disk image has write bits set).
pub fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".opendtf-write-test-{}", std::process::id()));
    match std::fs::File::create(&probe) {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// macOS: the running bundle, if it can be replaced.
pub fn detect_mac(exe: &Path) -> Kind {
    let Some(app) = bundle_of(exe) else {
        return Kind::NoticeOnly(NOTICE_DEV);
    };
    let s = app.to_string_lossy();
    let parent = app.parent().unwrap_or(Path::new("/"));
    if s.contains("/AppTranslocation/") || !writable(parent) || !writable(&app.join("Contents")) {
        return Kind::NoticeOnly(NOTICE_READ_ONLY);
    }
    Kind::MacApp { app }
}

/// Windows: the installer that put `exe` there.
pub fn detect_windows(exe: &Path) -> Kind {
    let Some(dir) = exe.parent() else {
        return Kind::NoticeOnly(NOTICE_DEV);
    };
    if dir.join("unins000.exe").is_file() {
        Kind::WindowsSetup {
            exe: exe.to_path_buf(),
        }
    } else if dir.join(crate::win_install::MARKER).is_file() || dir.join("uninstall.ps1").is_file()
    {
        Kind::WindowsScript {
            exe: exe.to_path_buf(),
        }
    } else {
        Kind::NoticeOnly(NOTICE_PORTABLE)
    }
}

/// Linux: the AppImage (`$APPIMAGE`), if it can be replaced.
pub fn detect_linux(appimage: Option<PathBuf>) -> Kind {
    match appimage {
        Some(p) if p.is_file() => {
            if p.parent().is_some_and(writable) {
                Kind::AppImage { path: p }
            } else {
                Kind::NoticeOnly(NOTICE_READ_ONLY)
            }
        }
        _ => Kind::NoticeOnly(NOTICE_PACKAGE),
    }
}

/// This copy of OpenDTF. Development builds (no release stamp) never
/// update themselves.
pub fn detect() -> Kind {
    if crate::update::running().is_none() {
        return Kind::NoticeOnly(NOTICE_DEV);
    }
    let Ok(exe) = std::env::current_exe() else {
        return Kind::NoticeOnly(NOTICE_OS);
    };
    if cfg!(target_os = "macos") {
        detect_mac(&exe)
    } else if cfg!(windows) {
        detect_windows(&exe)
    } else if cfg!(target_os = "linux") {
        detect_linux(std::env::var_os("APPIMAGE").map(PathBuf::from))
    } else {
        Kind::NoticeOnly(NOTICE_OS)
    }
}

/// The release files `kind` installs from, in download order: exactly one
/// match per suffix, or `None` (the release lacks them).
pub fn assets_for(kind: &Kind, release: &Release) -> Option<Vec<Asset>> {
    let one = |suffix: &str| {
        let mut m = release.assets.iter().filter(|a| a.name.ends_with(suffix));
        let a = m.next()?;
        m.next().is_none().then(|| a.clone())
    };
    match kind {
        Kind::MacApp { .. } => Some(vec![one("-macos-universal.zip")?]),
        Kind::WindowsSetup { .. } => Some(vec![one("-windows-x86_64-setup.exe")?]),
        Kind::WindowsScript { .. } => Some(vec![one("-windows-x86_64.zip")?]),
        Kind::AppImage { .. } => {
            let arch = if cfg!(target_arch = "aarch64") {
                "-aarch64.AppImage"
            } else {
                "-x86_64.AppImage"
            };
            Some(vec![one(arch)?])
        }
        Kind::NoticeOnly(_) => None,
    }
}

/// `CFBundleShortVersionString` of a release: the Cargo version
/// (`1.4.0` also for `v1.4.0-rc.2`).
pub fn bundle_version(v: &Version) -> String {
    format!("{}.{}.{}", v.major, v.minor, v.patch)
}

/// A `<key>k</key><string>v</string>` value of an XML Info.plist.
fn plist_string(plist: &str, key: &str) -> Option<String> {
    let at = plist.find(&format!("<key>{key}</key>"))?;
    let rest = &plist[at..];
    let open = rest.find("<string>")? + "<string>".len();
    let close = rest[open..].find("</string>")?;
    Some(rest[open..open + close].trim().to_string())
}

/// An unpacked `.app` is OpenDTF at `version`, with its executable.
pub fn check_bundle(app: &Path, version: &str) -> Result<(), String> {
    let plist = std::fs::read_to_string(app.join("Contents/Info.plist"))
        .map_err(|_| "the update has no Info.plist".to_string())?;
    if plist_string(&plist, "CFBundleIdentifier").as_deref() != Some(BUNDLE_ID) {
        return Err("the update isn't OpenDTF (bundle identifier)".into());
    }
    if plist_string(&plist, "CFBundleShortVersionString").as_deref() != Some(version) {
        return Err(format!("the update isn't OpenDTF {version}"));
    }
    if !app.join("Contents/MacOS").join(BUNDLE_EXE).is_file() {
        return Err("the update has no app executable".into());
    }
    Ok(())
}

// ── the helper ────────────────────────────────────────────────────────

/// What to run after the app quits: a program and its arguments, and a
/// script file to write first (Windows).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub script_file: Option<(PathBuf, &'static str)>,
    /// A file to copy first (`from`, `to`): Windows, the new OpenDTF.exe
    /// that applies a per-user update, run from outside the install.
    pub copy_first: Option<(PathBuf, PathBuf)>,
}

/// The verified files the helper installs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Staged {
    /// macOS: the unpacked `.app`; otherwise the downloaded file(s) in
    /// [`assets_for`] order, with their SHA-256 (hex).
    pub files: Vec<(PathBuf, String)>,
    /// The staging folder (result and log files).
    pub dir: PathBuf,
    pub version: Version,
}

/// macOS and AppImage helper: POSIX sh, run as `sh -c SCRIPT opendtf-update
/// ARGS…`.
pub const MAC_SCRIPT: &str = r#"set -u
pid="$1"; new="$2"; app="$3"; ver="$4"; relaunch="$5"; result="$6"; log="$7"
exec >>"$log" 2>&1
echo "OpenDTF update to $ver, $(date)"
fail() {
  echo "failed: $1"; printf 'failed %s\n' "$1" > "$result"
  if [ "$relaunch" = 1 ] && [ -d "$app" ]; then /usr/bin/open "$app"; fi
  exit 1
}
check() {
  [ -x "$1/Contents/MacOS/opendtf-app" ] || return 1
  grep -q "<string>org.opendtf.app</string>" "$1/Contents/Info.plist" || return 1
  grep -q "<string>$ver</string>" "$1/Contents/Info.plist" || return 1
}
i=0
while kill -0 "$pid" 2>/dev/null; do
  i=$((i + 1)); [ "$i" -gt 600 ] && fail "OpenDTF didn't quit"
  sleep 0.1
done
dir=$(dirname "$app"); base=$(basename "$app" .app)
tmp="$dir/.$base-update-$$.app"; bak="$dir/.$base-previous-$$.app"
rm -rf "$tmp" "$bak"
/usr/bin/ditto "$new" "$tmp" || { rm -rf "$tmp"; fail "couldn't copy the new version"; }
check "$tmp" || { rm -rf "$tmp"; fail "the new version didn't check out"; }
mv "$app" "$bak" || { rm -rf "$tmp"; fail "couldn't move the old version aside"; }
if mv "$tmp" "$app" && check "$app"; then
  rm -rf "$bak"
  echo "installed $ver"; printf 'ok %s\n' "$ver" > "$result"
  [ "$relaunch" = 1 ] && /usr/bin/open "$app"
  exit 0
fi
rm -rf "$app" "$tmp"
mv "$bak" "$app" || { echo "couldn't put the old version back: it is $bak"; }
fail "couldn't install the new version; the old one was put back"
"#;

/// The Linux AppImage helper (same arguments, `new` = the AppImage).
pub const APPIMAGE_SCRIPT: &str = r#"set -u
pid="$1"; new="$2"; app="$3"; ver="$4"; relaunch="$5"; result="$6"; log="$7"
exec >>"$log" 2>&1
echo "OpenDTF update to $ver, $(date)"
fail() {
  echo "failed: $1"; printf 'failed %s\n' "$1" > "$result"
  if [ "$relaunch" = 1 ] && [ -x "$app" ]; then (setsid "$app" >/dev/null 2>&1 &) ; fi
  exit 1
}
i=0
while kill -0 "$pid" 2>/dev/null; do
  i=$((i + 1)); [ "$i" -gt 600 ] && fail "OpenDTF didn't quit"
  sleep 0.1
done
dir=$(dirname "$app"); base=$(basename "$app")
tmp="$dir/.$base.update-$$"; bak="$dir/.$base.previous-$$"
rm -f "$tmp" "$bak"
cp "$new" "$tmp" && chmod 755 "$tmp" || { rm -f "$tmp"; fail "couldn't copy the new version"; }
cp -p "$app" "$bak" || { rm -f "$tmp" "$bak"; fail "couldn't back up the old version"; }
if mv -f "$tmp" "$app" && [ -x "$app" ]; then
  rm -f "$bak"
  echo "installed $ver"; printf 'ok %s\n' "$ver" > "$result"
  [ "$relaunch" = 1 ] && (setsid "$app" >/dev/null 2>&1 &)
  exit 0
fi
rm -f "$tmp"
mv -f "$bak" "$app" || { echo "couldn't put the old version back: it is $bak"; }
fail "couldn't install the new version; the old one was put back"
"#;

/// The Windows helper (PowerShell 5.1), written to the staging folder.
pub const WINDOWS_SCRIPT: &str = r#"param(
    [int]$ProcessId,
    [string]$Kind,
    [string]$File1, [string]$Hash1,
    [string]$File2, [string]$Hash2,
    [string]$InstallDir,
    [string]$App,
    [string]$Relaunch,
    [string]$Result,
    [string]$Log
)
$ErrorActionPreference = 'Stop'
function Say($m) { if ($Log) { try { Add-Content -LiteralPath $Log -Value ((Get-Date -Format o) + ' ' + $m) } catch {} } }
function Done($m) { Say "result: $m"; [IO.File]::WriteAllText($Result, $m + "`n") }
Say "helper started (kind $Kind, waiting for OpenDTF pid $ProcessId)"
function Check($p, $h) {
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $p).Hash -ne $h) { throw "the download changed after it was verified ($p)" }
}
try {
    $p = Get-Process -Id $ProcessId -ErrorAction SilentlyContinue
    if ($p) { $p.WaitForExit(60000) | Out-Null }
    if (Get-Process -Id $ProcessId -ErrorAction SilentlyContinue) { throw "OpenDTF didn't quit" }
    Say 'OpenDTF has quit; installing'
    if ($Kind -eq 'setup') {
        Check $File1 $Hash1
        # Silent, and the printer driver task off: an update never changes the driver.
        $flags = '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/CLOSEAPPLICATIONS', '/MERGETASKS=!usbdriver'
        $run = Start-Process -FilePath $File1 -ArgumentList $flags -Verb RunAs -Wait -PassThru
        if ($run.ExitCode -ne 0) { throw "the installer stopped (exit code $($run.ExitCode))" }
    } else { throw "unknown update kind $Kind" }
    Done 'ok'
} catch {
    Done ('failed ' + $_.Exception.Message)
}
if ($Relaunch -eq '1' -and (Test-Path -LiteralPath $App)) { Say "relaunching $App"; Start-Process -FilePath $App -WorkingDirectory $env:USERPROFILE }
"#;

fn os<S: Into<OsString>>(s: S) -> OsString {
    s.into()
}

/// The helper for `kind`, installing `staged`, waiting for process `pid`.
pub fn plan(kind: &Kind, staged: &Staged, pid: u32, relaunch: bool) -> Option<Plan> {
    let result = staged.dir.join(RESULT_FILE);
    let log = staged.dir.join(LOG_FILE);
    let relaunch = if relaunch { "1" } else { "0" };
    let posix = |script: &'static str, new: &Path, target: &Path, ver: String| Plan {
        program: "/bin/sh".into(),
        args: vec![
            os("-c"),
            os(script),
            os("opendtf-update"),
            os(pid.to_string()),
            new.into(),
            target.into(),
            os(ver),
            os(relaunch),
            result.clone().into(),
            log.clone().into(),
        ],
        script_file: None,
        copy_first: None,
    };
    match kind {
        Kind::MacApp { app } => {
            let (new, _) = staged.files.first()?;
            Some(posix(MAC_SCRIPT, new, app, bundle_version(&staged.version)))
        }
        Kind::AppImage { path } => {
            let (new, _) = staged.files.first()?;
            Some(posix(
                APPIMAGE_SCRIPT,
                new,
                path,
                staged.version.to_string(),
            ))
        }
        Kind::WindowsScript { exe } => {
            // The unpacked update (its folder next to the install).
            let (staging, _) = staged.files.first()?;
            let helper = staged.dir.join("opendtf-update-apply.exe");
            let a = crate::win_install::ApplyArgs {
                staging: staging.clone(),
                install: exe.parent()?.to_path_buf(),
                pid,
                version: staged.version.to_string(),
                relaunch: relaunch == "1",
                result,
                log,
            };
            Some(Plan {
                program: helper.clone(),
                args: a.to_args(),
                script_file: None,
                copy_first: Some((staging.join("OpenDTF.exe"), helper)),
            })
        }
        Kind::WindowsSetup { exe } => {
            let script = staged.dir.join("install-update.ps1");
            let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
            let ps = PathBuf::from(root).join("System32\\WindowsPowerShell\\v1.0\\powershell.exe");
            let (f1, h1) = staged.files.first()?;
            let mut args = vec![
                os("-NoProfile"),
                os("-NonInteractive"),
                os("-ExecutionPolicy"),
                os("Bypass"),
                os("-WindowStyle"),
                os("Hidden"),
                os("-File"),
                script.clone().into(),
                os("-ProcessId"),
                os(pid.to_string()),
                os("-Kind"),
                os(if matches!(kind, Kind::WindowsSetup { .. }) {
                    "setup"
                } else {
                    "script"
                }),
                os("-File1"),
                f1.into(),
                os("-Hash1"),
                os(h1.as_str()),
            ];
            args.extend([
                os("-App"),
                exe.into(),
                os("-Relaunch"),
                os(relaunch),
                os("-Result"),
                result.into(),
                os("-Log"),
                log.into(),
            ]);
            Some(Plan {
                program: ps,
                args,
                script_file: Some((script, WINDOWS_SCRIPT)),
                copy_first: None,
            })
        }
        Kind::NoticeOnly(_) => None,
    }
}

/// The Windows creation flags for the update helper: a hidden console and
/// its own process group. Never DETACHED_PROCESS (see `spawn`).
#[cfg_attr(not(windows), allow(dead_code))]
pub const fn windows_helper_flags() -> u32 {
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW
}

/// Start the helper, detached: it outlives the app, which is quitting.
pub fn spawn(plan: &Plan) -> Result<(), String> {
    if let Some((from, to)) = &plan.copy_first {
        std::fs::copy(from, to).map_err(|e| format!("couldn't copy the update helper: {e}"))?;
    }
    if let Some((path, text)) = &plan.script_file {
        std::fs::write(path, text)
            .map_err(|e| format!("couldn't write the installer helper: {e}"))?;
    }
    let mut c = std::process::Command::new(&plan.program);
    // Not in the install folder (OpenDTF's own working directory when the
    // Start menu shortcut started it): the helper's current directory
    // would keep the installer from replacing that folder.
    if let Some(dir) = plan
        .script_file
        .as_ref()
        .and_then(|(p, _)| p.parent())
        .or_else(|| plan.copy_first.as_ref().and_then(|(_, p)| p.parent()))
        .filter(|d| d.is_dir())
    {
        c.current_dir(dir);
    } else {
        c.current_dir(std::env::temp_dir());
    }
    c.args(&plan.args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Its own process group: not ended with the app.
        c.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // A hidden console of its own, not DETACHED_PROCESS: Windows
        // PowerShell 5.1's console host can't start without a console and
        // dies before running a line (seen on Windows 11: "console is
        // starting up", then nothing). The helper still outlives the app:
        // Windows doesn't end a child when its parent exits.
        c.creation_flags(windows_helper_flags());
    }
    c.spawn()
        .map(|_| ())
        .map_err(|e| format!("couldn't start the installer helper: {e}"))
}

/// The last helper's outcome (and remove it): `Ok(())`, `Err(why)`, or
/// `None` if none ran.
pub fn take_result(dir: &Path) -> Option<Result<(), String>> {
    let path = dir.join(RESULT_FILE);
    let text = std::fs::read_to_string(&path).ok()?;
    let _ = std::fs::remove_file(&path);
    let t = text.trim().trim_start_matches('\u{feff}');
    Some(if t == "ok" || t.starts_with("ok ") {
        Ok(())
    } else {
        Err(t
            .strip_prefix("failed")
            .unwrap_or(t)
            .trim()
            .chars()
            .take(200)
            .collect())
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[test]
    fn the_windows_helper_gets_a_hidden_console_not_a_detached_process() {
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let f = windows_helper_flags();
        assert_eq!(
            f & DETACHED_PROCESS,
            0,
            "PowerShell 5.1 dies without a console"
        );
        assert_ne!(f & CREATE_NO_WINDOW, 0);
    }

    #[test]
    fn the_windows_helper_logs_and_is_told_where() {
        assert!(WINDOWS_SCRIPT.contains("[string]$Log"));
        assert!(WINDOWS_SCRIPT.contains("helper started"));
        assert!(WINDOWS_SCRIPT.contains("function Done($m) { Say"));
    }

    /// The real thing, on Windows: the helper's PowerShell, started the way
    /// the app starts it, runs a script and writes its result.
    #[cfg(windows)]
    #[test]
    fn the_windows_installer_empties_a_folder_a_process_stands_in() {
        // OpenDTF 1.7.1 and earlier start the update helper inside the
        // install folder: deleting the folder fails ("in use"), emptying it
        // must not. The same code as install.ps1.
        let dir = temp("cwdlock");
        let inst = dir.join("OpenDTF");
        std::fs::create_dir_all(inst.join("driver")).unwrap();
        std::fs::write(inst.join("OpenDTF.exe"), b"old").unwrap();
        std::fs::write(inst.join("driver").join("x.ps1"), b"old").unwrap();
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        let ps = PathBuf::from(root).join("System32\\WindowsPowerShell\\v1.0\\powershell.exe");
        let mut holder = std::process::Command::new(&ps)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Start-Sleep -Seconds 30",
            ])
            .current_dir(&inst)
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_secs(2));
        let script = format!(
            "$ErrorActionPreference = 'Stop'; $InstallDir = '{}'; \
             for ($try = 1; ; $try++) {{ try {{ Get-ChildItem -LiteralPath $InstallDir -Force | \
             Remove-Item -Recurse -Force -ErrorAction Stop; break }} catch {{ if ($try -ge 10) {{ throw }}; \
             Start-Sleep -Milliseconds 500 }} }}; 'emptied'",
            inst.display()
        );
        let out = std::process::Command::new(&ps)
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output()
            .unwrap();
        let _ = holder.kill();
        let _ = holder.wait();
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "emptied",
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            std::fs::read_dir(&inst).unwrap().count(),
            0,
            "the folder is empty"
        );
    }

    #[cfg(windows)]
    #[test]
    fn the_windows_helper_really_runs() {
        let dir = temp("winhelper");
        let script = dir.join("probe.ps1");
        let out = dir.join("probe.txt");
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        let ps = PathBuf::from(root).join("System32\\WindowsPowerShell\\v1.0\\powershell.exe");
        let plan = Plan {
            program: ps,
            args: vec![
                os("-NoProfile"),
                os("-NonInteractive"),
                os("-ExecutionPolicy"),
                os("Bypass"),
                os("-WindowStyle"),
                os("Hidden"),
                os("-File"),
                script.clone().into(),
                os("-Out"),
                out.clone().into(),
            ],
            script_file: Some((
                script,
                "param([string]$Out)\n[IO.File]::WriteAllText($Out, 'ran')\n",
            )),
            copy_first: None,
        };
        spawn(&plan).unwrap();
        let t = std::time::Instant::now();
        while !out.exists() && t.elapsed() < std::time::Duration::from_secs(60) {
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        assert_eq!(std::fs::read_to_string(&out).unwrap_or_default(), "ran");
    }

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    fn temp(tag: &str) -> PathBuf {
        crate::project::tests::temp_dir(tag)
    }

    fn asset(name: &str) -> Asset {
        Asset {
            name: name.into(),
            url: format!("https://github.com/Astryx-Labs/opendtf/releases/download/v1.4.1/{name}"),
            size: 10,
        }
    }

    fn release() -> Release {
        Release {
            tag: "v1.4.1".into(),
            assets: [
                "OpenDTF-1.4.1-macos-universal.dmg",
                "OpenDTF-1.4.1-macos-universal.zip",
                "OpenDTF-1.4.1-windows-x86_64-setup.exe",
                "OpenDTF-1.4.1-windows-x86_64.zip",
                "OpenDTF-1.4.1-x86_64.AppImage",
                "OpenDTF-1.4.1-aarch64.AppImage",
                "opendtf_1.4.1-1_amd64.deb",
                "opendtf-1.4.1-linux-x86_64.tar.gz",
                "install.ps1",
                "SHA256SUMS.txt",
                "SHA256SUMS.txt.sig",
            ]
            .into_iter()
            .map(asset)
            .collect(),
            ..Default::default()
        }
    }

    /// A fake `.app` at `version` (an Info.plist and an "executable").
    pub fn fake_app(at: &Path, version: &str, marker: &str) {
        std::fs::create_dir_all(at.join("Contents/MacOS")).unwrap();
        std::fs::write(
            at.join("Contents/Info.plist"),
            format!(
                "<plist><dict>\n\t<key>CFBundleExecutable</key>\n\t<string>{BUNDLE_EXE}</string>\n\
                 \t<key>CFBundleIdentifier</key>\n\t<string>{BUNDLE_ID}</string>\n\
                 \t<key>CFBundleShortVersionString</key>\n\t<string>{version}</string>\n</dict></plist>\n"
            ),
        )
        .unwrap();
        let exe = at.join("Contents/MacOS").join(BUNDLE_EXE);
        std::fs::write(&exe, marker).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    #[test]
    fn each_install_kind_takes_its_own_files() {
        let r = release();
        let names =
            |k: &Kind| assets_for(k, &r).map(|a| a.into_iter().map(|a| a.name).collect::<Vec<_>>());
        let mac = Kind::MacApp {
            app: "/Applications/OpenDTF.app".into(),
        };
        assert_eq!(names(&mac).unwrap(), ["OpenDTF-1.4.1-macos-universal.zip"]);
        let setup = Kind::WindowsSetup {
            exe: "C:\\Program Files\\OpenDTF\\OpenDTF.exe".into(),
        };
        assert_eq!(
            names(&setup).unwrap(),
            ["OpenDTF-1.4.1-windows-x86_64-setup.exe"]
        );
        let script = Kind::WindowsScript { exe: "x".into() };
        assert_eq!(
            names(&script).unwrap(),
            ["OpenDTF-1.4.1-windows-x86_64.zip"]
        );
        let ai = names(&Kind::AppImage { path: "x".into() }).unwrap();
        assert_eq!(ai.len(), 1);
        assert!(ai[0].ends_with(".AppImage"));
        assert_eq!(names(&Kind::NoticeOnly(NOTICE_PACKAGE)), None);
        // A release without the file (or with two): nothing to install.
        let mut thin = release();
        thin.assets.retain(|a| !a.name.ends_with(".zip"));
        assert_eq!(assets_for(&mac, &thin), None);
        let mut twice = release();
        twice
            .assets
            .push(asset("OpenDTF-1.4.1-b-macos-universal.zip"));
        assert_eq!(assets_for(&mac, &twice), None);
    }

    #[test]
    fn the_install_kind_follows_how_opendtf_was_installed() {
        // macOS: in a bundle in a folder we can write; else notice-only.
        let dir = temp("kind-mac");
        let app = dir.join("OpenDTF.app");
        fake_app(&app, "1.4.0", "old");
        let exe = app.join("Contents/MacOS").join(BUNDLE_EXE);
        assert_eq!(bundle_of(&exe), Some(app.clone()));
        assert_eq!(detect_mac(&exe), Kind::MacApp { app: app.clone() });
        assert_eq!(
            detect_mac(Path::new("/x/target/debug/opendtf-app")),
            Kind::NoticeOnly(NOTICE_DEV)
        );
        let tl = Path::new(
            "/private/var/folders/x/AppTranslocation/ABC/d/OpenDTF.app/Contents/MacOS/opendtf-app",
        );
        assert_eq!(detect_mac(tl), Kind::NoticeOnly(NOTICE_READ_ONLY));
        assert!(!writable(Path::new("/nonexistent-opendtf-dir")));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let ro = temp("kind-ro");
            let app = ro.join("OpenDTF.app");
            fake_app(&app, "1.4.0", "old");
            std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o555)).unwrap();
            let k = detect_mac(&app.join("Contents/MacOS").join(BUNDLE_EXE));
            std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o755)).unwrap();
            // (root can write anywhere; CI and users aren't root.)
            if !writable(Path::new("/")) {
                assert_eq!(k, Kind::NoticeOnly(NOTICE_READ_ONLY), "a read-only folder");
            }
        }
        // Windows: Inno's uninstaller, install.ps1's, or the portable zip.
        let w = temp("kind-win");
        let exe = w.join("OpenDTF.exe");
        assert_eq!(detect_windows(&exe), Kind::NoticeOnly(NOTICE_PORTABLE));
        std::fs::write(w.join("uninstall.ps1"), "").unwrap();
        assert_eq!(
            detect_windows(&exe),
            Kind::WindowsScript { exe: exe.clone() }
        );
        std::fs::write(w.join("unins000.exe"), "").unwrap();
        assert_eq!(
            detect_windows(&exe),
            Kind::WindowsSetup { exe: exe.clone() }
        );
        // Linux: only an AppImage replaces itself.
        assert_eq!(detect_linux(None), Kind::NoticeOnly(NOTICE_PACKAGE));
        let l = temp("kind-linux");
        let ai = l.join("OpenDTF-1.4.0-x86_64.AppImage");
        assert_eq!(
            detect_linux(Some(ai.clone())),
            Kind::NoticeOnly(NOTICE_PACKAGE)
        );
        std::fs::write(&ai, "old").unwrap();
        assert_eq!(detect_linux(Some(ai.clone())), Kind::AppImage { path: ai });
    }

    #[test]
    fn bundles_are_checked_before_they_are_installed() {
        let d = temp("bundle");
        let app = d.join("OpenDTF.app");
        fake_app(&app, "1.4.1", "new");
        assert_eq!(check_bundle(&app, "1.4.1"), Ok(()));
        assert!(check_bundle(&app, "1.4.2").unwrap_err().contains("1.4.2"));
        std::fs::write(
            app.join("Contents/Info.plist"),
            "<key>CFBundleIdentifier</key><string>com.evil.app</string>\
             <key>CFBundleShortVersionString</key><string>1.4.1</string>",
        )
        .unwrap();
        assert!(
            check_bundle(&app, "1.4.1")
                .unwrap_err()
                .contains("identifier")
        );
        assert!(check_bundle(&d.join("none.app"), "1.4.1").is_err());
        assert_eq!(bundle_version(&v("1.4.0-rc.2")), "1.4.0");
    }

    fn staged(dir: &Path, files: Vec<(PathBuf, String)>, ver: &str) -> Staged {
        Staged {
            files,
            dir: dir.to_path_buf(),
            version: v(ver),
        }
    }

    fn strs(p: &Plan) -> Vec<String> {
        p.args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn the_helpers_get_the_right_commands() {
        let d = PathBuf::from("/stage");
        // macOS: sh -c with the bundle swap, the app and the Cargo version.
        let mac = Kind::MacApp {
            app: "/Applications/OpenDTF.app".into(),
        };
        let st = staged(
            &d,
            vec![("/stage/u/OpenDTF.app".into(), String::new())],
            "1.4.0-rc.2",
        );
        let p = plan(&mac, &st, 4242, true).unwrap();
        let a = strs(&p);
        assert_eq!(p.program, PathBuf::from("/bin/sh"));
        assert_eq!(a[0], "-c");
        assert_eq!(a[1], MAC_SCRIPT);
        assert_eq!(
            &a[2..],
            [
                "opendtf-update",
                "4242",
                "/stage/u/OpenDTF.app",
                "/Applications/OpenDTF.app",
                "1.4.0",
                "1",
                "/stage/install-result.txt",
                "/stage/install.log"
            ]
        );
        assert_eq!(
            strs(&plan(&mac, &st, 1, false).unwrap())[7],
            "0",
            "quit: no relaunch"
        );
        // It waits for the app, backs up, rolls back and never uses sudo.
        for must in [
            "kill -0 \"$pid\"",
            "mv \"$app\" \"$bak\"",
            "mv \"$bak\" \"$app\"",
            "/usr/bin/ditto",
        ] {
            assert!(MAC_SCRIPT.contains(must), "{must}");
        }
        assert!(!MAC_SCRIPT.contains("sudo") && !APPIMAGE_SCRIPT.contains("sudo"));
        // No test switches in what ships.
        for s in [MAC_SCRIPT, APPIMAGE_SCRIPT, WINDOWS_SCRIPT] {
            for switch in ["OPENDTF_", "TEST_", "_TEST", "$env:OPENDTF"] {
                assert!(!s.contains(switch), "a test switch in a helper: {switch}");
            }
        }
        assert!(MAC_SCRIPT.contains(MAC_AFTER_MOVE));
        assert!(APPIMAGE_SCRIPT.contains(APPIMAGE_AFTER_MOVE));
        // AppImage: the AppImage itself.
        let ai = Kind::AppImage {
            path: "/home/u/Apps/OpenDTF.AppImage".into(),
        };
        let st = staged(
            &d,
            vec![("/stage/new.AppImage".into(), String::new())],
            "1.4.1",
        );
        let a = strs(&plan(&ai, &st, 7, true).unwrap());
        assert_eq!(a[1], APPIMAGE_SCRIPT);
        assert_eq!(
            a[4..7],
            [
                "/stage/new.AppImage",
                "/home/u/Apps/OpenDTF.AppImage",
                "1.4.1"
            ]
        );
        // Windows setup: the helper script, the hash, the app to relaunch.
        let exe = PathBuf::from("C:\\Program Files\\OpenDTF").join("OpenDTF.exe");
        let w = Kind::WindowsSetup { exe: exe.clone() };
        let st = staged(
            &d,
            vec![("/stage/setup.exe".into(), "AB12".into())],
            "1.4.1",
        );
        let p = plan(&w, &st, 99, true).unwrap();
        let a = strs(&p);
        assert!(p.program.to_string_lossy().ends_with("powershell.exe"));
        let (script, text) = p.script_file.clone().unwrap();
        assert_eq!(script, d.join("install-update.ps1"));
        assert_eq!(text, WINDOWS_SCRIPT);
        let after = |flag: &str| a[a.iter().position(|x| x == flag).unwrap() + 1].clone();
        assert_eq!(after("-Kind"), "setup");
        assert_eq!(after("-ProcessId"), "99");
        assert_eq!(after("-Hash1"), "AB12");
        assert_eq!(after("-App"), exe.to_string_lossy());
        assert_eq!(after("-Relaunch"), "1");
        assert!(!a.iter().any(|x| x == "-File2"));
        // The installer: silent, and never the driver task.
        for must in [
            "'/VERYSILENT'",
            "'/SUPPRESSMSGBOXES'",
            "'/NORESTART'",
            "'/CLOSEAPPLICATIONS'",
            "'/MERGETASKS=!usbdriver'",
            "-Verb RunAs",
            "Check $File1 $Hash1",
        ] {
            assert!(WINDOWS_SCRIPT.contains(must), "{must}");
        }
        // The per-user install: a copy of the NEW OpenDTF.exe (from the
        // unpacked update) applies it; no PowerShell.
        let w = Kind::WindowsScript { exe: exe.clone() };
        let st = staged(
            &d,
            vec![("/x/OpenDTF.update".into(), String::new())],
            "1.4.1",
        );
        let p = plan(&w, &st, 99, false).unwrap();
        assert_eq!(p.program, d.join("opendtf-update-apply.exe"));
        assert_eq!(
            p.copy_first,
            Some((
                PathBuf::from("/x/OpenDTF.update").join("OpenDTF.exe"),
                d.join("opendtf-update-apply.exe")
            ))
        );
        assert_eq!(p.script_file, None);
        let a = strs(&p);
        assert_eq!(a[0], "--update-apply");
        let parsed = crate::win_install::ApplyArgs::parse(&a[1..]).unwrap();
        assert_eq!(parsed.install, PathBuf::from("C:\\Program Files\\OpenDTF"));
        assert_eq!(
            (parsed.pid, parsed.version.as_str(), parsed.relaunch),
            (99, "1.4.1", false)
        );
        assert!(!WINDOWS_SCRIPT.contains("install.ps1"));
        // Notice-only: no helper.
        assert_eq!(plan(&Kind::NoticeOnly(NOTICE_PACKAGE), &st, 1, true), None);
    }

    #[test]
    fn the_driver_task_name_matches_the_installer() {
        let iss = include_str!("../../../packaging/windows/opendtf.iss");
        assert!(iss.contains("Name: \"usbdriver\""));
        assert!(iss.contains("Tasks: usbdriver"));
        // The first-run file is never written over existing preferences.
        assert!(iss.contains("if FileExists(Dir + '\\preferences.json') then"));
    }

    #[test]
    fn helper_results_read_once() {
        let d = temp("result");
        assert_eq!(take_result(&d), None);
        std::fs::write(d.join(RESULT_FILE), "ok 1.4.1\n").unwrap();
        assert_eq!(take_result(&d), Some(Ok(())));
        assert_eq!(take_result(&d), None);
        std::fs::write(
            d.join(RESULT_FILE),
            "\u{feff}failed the installer stopped\r\n",
        )
        .unwrap();
        assert_eq!(take_result(&d), Some(Err("the installer stopped".into())));
    }

    /// The post-move checks of the shipped helpers.
    const MAC_AFTER_MOVE: &str = r#"if mv "$tmp" "$app" && check "$app"; then"#;
    const APPIMAGE_AFTER_MOVE: &str = r#"if mv -f "$tmp" "$app" && [ -x "$app" ]; then"#;

    /// Run a POSIX helper for real, on a temp folder only (the "app" is a
    /// fake bundle; `pid` is a process that has already ended). With
    /// `fail_after_move`, a copy of the script made here (never shipped)
    /// fails its post-move check, to prove the rollback.
    #[cfg(unix)]
    fn run_helper(plan: &Plan, fail_after_move: bool) -> std::process::ExitStatus {
        let mut args = plan.args.clone();
        if fail_after_move {
            let script = args[1].to_string_lossy().into_owned();
            let failing = [MAC_AFTER_MOVE, APPIMAGE_AFTER_MOVE]
                .iter()
                .find(|c| script.contains(**c))
                .map(|c| script.replace(c, &c.replace("; then", " && false; then")))
                .expect("the helper's post-move check");
            args[1] = failing.into();
        }
        std::process::Command::new(&plan.program)
            .args(&args)
            .status()
            .unwrap()
    }

    /// A process id that has ended (a child we waited for).
    #[cfg(unix)]
    fn gone_pid() -> u32 {
        let mut c = std::process::Command::new("/bin/sh")
            .args(["-c", "exit 0"])
            .spawn()
            .unwrap();
        let id = c.id();
        c.wait().unwrap();
        id
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_mac_helper_swaps_the_bundle_and_rolls_back_on_failure() {
        let read = |app: &Path| {
            std::fs::read_to_string(app.join("Contents/MacOS").join(BUNDLE_EXE)).unwrap()
        };
        let siblings = |d: &Path| {
            let mut v: Vec<String> = std::fs::read_dir(d)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            v.sort();
            v
        };
        // Installs: the new bundle in place, no backup left, "ok".
        let root = temp("mac-helper");
        let apps = root.join("Applications");
        let stage = root.join("stage");
        std::fs::create_dir_all(&apps).unwrap();
        std::fs::create_dir_all(&stage).unwrap();
        let app = apps.join("OpenDTF.app");
        fake_app(&app, "1.4.0", "old");
        let new = stage.join("unpacked/OpenDTF.app");
        fake_app(&new, "1.4.1", "new");
        let kind = Kind::MacApp { app: app.clone() };
        let st = staged(&stage, vec![(new.clone(), String::new())], "1.4.1");
        let p = plan(&kind, &st, gone_pid(), false).unwrap();
        assert!(run_helper(&p, false).success());
        assert_eq!(read(&app), "new");
        assert_eq!(siblings(&apps), ["OpenDTF.app"]);
        assert_eq!(take_result(&stage), Some(Ok(())));
        // Fails after the move: the old app is put back, intact.
        fake_app(&app, "1.4.0", "old");
        let p = plan(&kind, &st, gone_pid(), false).unwrap();
        assert!(!run_helper(&p, true).success());
        assert_eq!(read(&app), "old");
        assert!(check_bundle(&app, "1.4.0").is_ok());
        assert_eq!(siblings(&apps), ["OpenDTF.app"]);
        assert!(
            take_result(&stage)
                .unwrap()
                .unwrap_err()
                .contains("put back")
        );
        // A staged bundle that isn't the expected version: never moved in.
        let wrong = staged(&stage, vec![(new.clone(), String::new())], "1.4.2");
        let p = plan(&kind, &wrong, gone_pid(), false).unwrap();
        assert!(!run_helper(&p, false).success());
        assert_eq!(read(&app), "old");
        assert_eq!(siblings(&apps), ["OpenDTF.app"]);
        assert!(take_result(&stage).unwrap().is_err());
        // Nothing staged: the old app stays.
        let none = staged(
            &stage,
            vec![(stage.join("missing.app"), String::new())],
            "1.4.1",
        );
        let p = plan(&kind, &none, gone_pid(), false).unwrap();
        assert!(!run_helper(&p, false).success());
        assert_eq!(read(&app), "old");
        assert!(
            std::fs::read_to_string(stage.join(LOG_FILE))
                .unwrap()
                .contains("failed")
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_appimage_helper_replaces_the_file_and_rolls_back_on_failure() {
        let root = temp("appimage-helper");
        let apps = root.join("Apps");
        let stage = root.join("stage");
        std::fs::create_dir_all(&apps).unwrap();
        std::fs::create_dir_all(&stage).unwrap();
        let ai = apps.join("OpenDTF.AppImage");
        std::fs::write(&ai, "old").unwrap();
        let new = stage.join("OpenDTF-1.4.1-x86_64.AppImage");
        std::fs::write(&new, "new").unwrap();
        let kind = Kind::AppImage { path: ai.clone() };
        let st = staged(&stage, vec![(new.clone(), String::new())], "1.4.1");
        let count = || std::fs::read_dir(&apps).unwrap().count();
        // Fails after the move: the old file is back.
        let p = plan(&kind, &st, gone_pid(), false).unwrap();
        assert!(!run_helper(&p, true).success());
        assert_eq!(std::fs::read_to_string(&ai).unwrap(), "old");
        assert_eq!(count(), 1, "no temp or backup left");
        assert!(take_result(&stage).unwrap().is_err());
        // Installs, executable.
        let p = plan(&kind, &st, gone_pid(), false).unwrap();
        assert!(run_helper(&p, false).success());
        assert_eq!(std::fs::read_to_string(&ai).unwrap(), "new");
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&ai).unwrap().permissions().mode() & 0o111,
            0o111
        );
        assert_eq!(count(), 1);
        assert_eq!(take_result(&stage), Some(Ok(())));
    }

    #[cfg(unix)]
    #[test]
    fn the_helper_waits_for_the_app_to_quit() {
        let root = temp("helper-wait");
        let stage = root.join("stage");
        std::fs::create_dir_all(&stage).unwrap();
        let ai = root.join("OpenDTF.AppImage");
        std::fs::write(&ai, "old").unwrap();
        let new = stage.join("new.AppImage");
        std::fs::write(&new, "new").unwrap();
        let mut app = std::process::Command::new("/bin/sh")
            .args(["-c", "sleep 0.6"])
            .spawn()
            .unwrap();
        let st = staged(&stage, vec![(new, String::new())], "1.4.1");
        let p = plan(&Kind::AppImage { path: ai.clone() }, &st, app.id(), false).unwrap();
        let mut c = std::process::Command::new(&p.program);
        c.args(&p.args);
        let mut helper = c.spawn().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(250));
        assert_eq!(
            std::fs::read_to_string(&ai).unwrap(),
            "old",
            "untouched while the app runs"
        );
        app.wait().unwrap();
        assert!(helper.wait().unwrap().success());
        assert_eq!(std::fs::read_to_string(&ai).unwrap(), "new");
    }
}
