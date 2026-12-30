//! Windows, the per-user install (install.ps1's kind, in
//! `%LOCALAPPDATA%\Programs\OpenDTF`): updating and uninstalling it in Rust,
//! without PowerShell.
//!
//! **Update.** After the signed download and its checksum are verified, the
//! release zip is unpacked ([`unzip_package`], OpenDTF's own small ZIP
//! reader on `miniz_oxide`, no new dependency) into a staging folder next to
//! the install (`OpenDTF.update`, the same drive, so the swap is two
//! renames). When the app quits, a copy of the NEW `OpenDTF.exe` runs as
//!
//! ```text
//! OpenDTF.exe --update-apply <staging> <install> <pid> <version> <relaunch 0|1> <result> <log>
//! ```
//!
//! and [`apply`]: waits for the old process to end, moves the install aside
//! (`OpenDTF.old`), moves the staging folder into its place, writes the
//! per-user marker (and the `uninstall.ps1` wrapper where an older install
//! had one, so old Start-menu shortcuts keep working), points the Settings ›
//! Apps entry at the new version and at `OpenDTF.exe --uninstall`, removes
//! the old copy and opens OpenDTF again. Any failure before the end puts the
//! old install back. User data lives outside the install
//! (`%APPDATA%\OpenDTF`, `%LOCALAPPDATA%\OpenDTF`): never touched.
//!
//! **Uninstall.** `OpenDTF.exe --uninstall [--quiet]` (the Settings › Apps
//! entry and the Start menu): offers to give the printer back to the
//! Lancelot driver (the driver helper's check and restore), closes other
//! OpenDTF windows from this install, removes the Start-menu folder, the
//! Desktop shortcut and the Settings › Apps entry, then a copy of itself in
//! the temp folder (`--uninstall-finish <install> <pid>`) removes the
//! install folder once this process has ended. Settings stay.
//!
//! The setup.exe kind (Inno Setup, `unins000.exe`) keeps its own installer
//! and uninstaller.

use std::path::{Path, PathBuf};

/// A per-user install made or updated by this version (detected without
/// the old `uninstall.ps1`).
pub const MARKER: &str = ".opendtf-script-install";
/// The staging folder's name, next to the install.
pub const STAGING: &str = "OpenDTF.update";
/// The old install while the new one is moved in.
pub const BACKUP: &str = "OpenDTF.old";
/// The Settings › Apps entry (HKCU).
pub const UNINSTALL_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\OpenDTF";
/// Biggest update package unpacked, all members together.
const UNPACK_MAX: u64 = 1 << 30;

/// Kept for Start-menu shortcuts and Settings › Apps entries made by older
/// versions: runs the new uninstaller.
pub const UNINSTALL_WRAPPER: &str = r#"# OpenDTF's uninstaller is now OpenDTF.exe --uninstall; this file stays for
# shortcuts made by older versions.
param([switch]$Quiet)
$exe = Join-Path $PSScriptRoot 'OpenDTF.exe'
$a = @('--uninstall')
if ($Quiet) { $a += '--quiet' }
$p = Start-Process -FilePath $exe -ArgumentList $a -Wait -PassThru
exit $p.ExitCode
"#;

/// Unpack a release zip into `out` (made fresh): every member with a safe
/// name, inside `out`. The package's one top folder (`OpenDTF\…`) is the
/// install's contents: returns it (or `out` without one). It must hold
/// `OpenDTF.exe`.
pub fn unzip_package(zip: &Path, out: &Path) -> Result<PathBuf, String> {
    let data = std::fs::read(zip).map_err(|e| format!("couldn't read the update ({e})"))?;
    let members = opendtf_rip::color::zip_members(&data)
        .map_err(|e| format!("couldn't unpack the update ({e})"))?;
    let _ = std::fs::remove_dir_all(out);
    std::fs::create_dir_all(out).map_err(|e| format!("couldn't unpack the update ({e})"))?;
    let mut total: u64 = 0;
    let mut tops = std::collections::BTreeSet::new();
    for m in &members {
        if m.name.ends_with('/') || m.name.ends_with('\\') {
            continue;
        }
        let rel = crate::import::safe_member_path(&m.name)
            .ok_or_else(|| format!("the update has an unsafe file name ({})", m.name))?;
        let path = out.join(&rel);
        if !path.starts_with(out) {
            return Err(format!("the update has an unsafe file name ({})", m.name));
        }
        let left = UNPACK_MAX.saturating_sub(total) as usize;
        let bytes = opendtf_rip::color::zip_read(&data, m, left)
            .map_err(|e| format!("couldn't unpack the update ({e})"))?;
        total += bytes.len() as u64;
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d).map_err(|e| format!("couldn't unpack the update ({e})"))?;
        }
        std::fs::write(&path, bytes).map_err(|e| format!("couldn't unpack the update ({e})"))?;
        let mut parts = rel.components();
        if let (Some(first), Some(_)) = (parts.next(), parts.next()) {
            tops.insert(first.as_os_str().to_os_string());
        } else {
            tops.insert(std::ffi::OsString::new());
        }
    }
    let root = match tops.iter().next() {
        Some(t) if tops.len() == 1 && !t.is_empty() => out.join(t),
        _ => out.to_path_buf(),
    };
    if !root.join("OpenDTF.exe").is_file() {
        return Err("the update has no OpenDTF.exe".into());
    }
    Ok(root)
}

/// `--update-apply`'s arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplyArgs {
    pub staging: PathBuf,
    pub install: PathBuf,
    pub pid: u32,
    pub version: String,
    pub relaunch: bool,
    pub result: PathBuf,
    pub log: PathBuf,
}

impl ApplyArgs {
    pub fn to_args(&self) -> Vec<std::ffi::OsString> {
        vec![
            "--update-apply".into(),
            self.staging.clone().into(),
            self.install.clone().into(),
            self.pid.to_string().into(),
            self.version.clone().into(),
            if self.relaunch { "1" } else { "0" }.into(),
            self.result.clone().into(),
            self.log.clone().into(),
        ]
    }

    /// The arguments after `--update-apply`.
    pub fn parse(a: &[String]) -> Option<ApplyArgs> {
        let [staging, install, pid, version, relaunch, result, log] = a else {
            return None;
        };
        Some(ApplyArgs {
            staging: staging.into(),
            install: install.into(),
            pid: pid.parse().ok()?,
            version: version.clone(),
            relaunch: relaunch == "1",
            result: result.into(),
            log: log.into(),
        })
    }
}

/// What [`apply`] needs from Windows (the real one: [`RealApply`]).
pub trait ApplySys {
    /// Wait up to 60 s for the old OpenDTF to end.
    fn wait_exit(&mut self, pid: u32) -> bool;
    /// Point the Settings › Apps entry at `version` and the new uninstaller.
    fn register(&mut self, install: &Path, version: &str) -> Result<(), String>;
    fn launch(&mut self, exe: &Path);
    fn pause(&mut self);
    /// Tests: the old version was just moved aside.
    fn moved_aside(&mut self) {}
}

/// Rename, retrying for a few seconds (Explorer or an antivirus scan can
/// hold a file for a moment).
fn rename_retry(from: &Path, to: &Path, sys: &mut dyn ApplySys) -> std::io::Result<()> {
    let mut last = None;
    for _ in 0..10 {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) => last = Some(e),
        }
        sys.pause();
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("rename failed")))
}

/// Install the unpacked update `a.staging` over `a.install` (see the module
/// notes). `log` gets each step.
pub fn apply(
    a: &ApplyArgs,
    sys: &mut dyn ApplySys,
    log: &mut dyn FnMut(&str),
) -> Result<(), String> {
    log(&format!(
        "update {}: {} -> {} (waiting for OpenDTF pid {})",
        a.version,
        a.staging.display(),
        a.install.display(),
        a.pid
    ));
    if !sys.wait_exit(a.pid) {
        return Err("OpenDTF didn't quit".into());
    }
    if !a.staging.join("OpenDTF.exe").is_file() {
        return Err("the unpacked update has no OpenDTF.exe".into());
    }
    let parent = a
        .install
        .parent()
        .ok_or("the install folder has no parent folder")?;
    let backup = parent.join(BACKUP);
    if backup.exists() {
        std::fs::remove_dir_all(&backup)
            .map_err(|e| format!("couldn't remove an old backup ({e})"))?;
    }
    let had_wrapper = a.install.join("uninstall.ps1").is_file();
    rename_retry(&a.install, &backup, sys)
        .map_err(|e| format!("couldn't move the old version aside ({e})"))?;
    log("old version moved aside");
    sys.moved_aside();
    if let Err(e) = rename_retry(&a.staging, &a.install, sys) {
        let back = rename_retry(&backup, &a.install, sys);
        return Err(match back {
            Ok(()) => format!("couldn't move the new version in ({e}); the old one was put back"),
            Err(b) => format!(
                "couldn't move the new version in ({e}) nor the old one back ({b}): it is {}",
                backup.display()
            ),
        });
    }
    log("new version moved in");
    let finish = || -> Result<(), String> {
        if !a.install.join("OpenDTF.exe").is_file() {
            return Err("the new version has no OpenDTF.exe".into());
        }
        std::fs::write(a.install.join(MARKER), format!("{}\n", a.version))
            .map_err(|e| format!("couldn't mark the install ({e})"))?;
        if had_wrapper {
            std::fs::write(a.install.join("uninstall.ps1"), UNINSTALL_WRAPPER)
                .map_err(|e| format!("couldn't write uninstall.ps1 ({e})"))?;
        }
        Ok(())
    };
    if let Err(e) = finish() {
        // Put the old one back; the new one goes to the staging name.
        let _ = std::fs::rename(&a.install, &a.staging);
        return Err(match rename_retry(&backup, &a.install, sys) {
            Ok(()) => format!("{e}; the old version was put back"),
            Err(b) => format!(
                "{e}; the old version couldn't be put back ({b}): it is {}",
                backup.display()
            ),
        });
    }
    match sys.register(&a.install, &a.version) {
        Ok(()) => log("Settings › Apps entry updated"),
        Err(e) => log(&format!("Settings › Apps entry not updated: {e}")),
    }
    match std::fs::remove_dir_all(&backup) {
        Ok(()) => log("old version removed"),
        Err(e) => log(&format!("old version left at {} ({e})", backup.display())),
    }
    Ok(())
}

/// The real thing.
pub struct RealApply;

impl ApplySys for RealApply {
    fn wait_exit(&mut self, pid: u32) -> bool {
        opendtf_win::setup::wait_exit(pid, 60_000)
    }

    fn register(&mut self, install: &Path, version: &str) -> Result<(), String> {
        let exe = install.join("OpenDTF.exe");
        let set = |n: &str, v: &str| {
            opendtf_win::setup::set_user_string(UNINSTALL_KEY, n, v).map_err(|e| e.to_string())
        };
        set("DisplayVersion", version)?;
        set(
            "UninstallString",
            &format!("\"{}\" --uninstall", exe.display()),
        )?;
        set(
            "QuietUninstallString",
            &format!("\"{}\" --uninstall --quiet", exe.display()),
        )?;
        Ok(())
    }

    fn launch(&mut self, exe: &Path) {
        let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
        let mut c = std::process::Command::new(exe);
        if let Some(h) = home.filter(|h| h.is_dir()) {
            c.current_dir(h);
        }
        let _ = c.spawn();
    }

    fn pause(&mut self) {
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}

/// `OpenDTF.exe --update-apply …`: the exit code (0 installed).
pub fn apply_cli(args: &[String]) -> i32 {
    let Some(a) = ApplyArgs::parse(args) else {
        return 2;
    };
    let mut lines = Vec::new();
    let r = apply(&a, &mut RealApply, &mut |l| lines.push(l.to_string()));
    let stamp = crate::update::now_secs();
    let mut text = String::new();
    for l in &lines {
        text.push_str(&format!("{stamp} {l}\n"));
    }
    let outcome = match &r {
        Ok(()) => "ok".to_string(),
        Err(e) => format!("failed {e}"),
    };
    text.push_str(&format!("{stamp} result: {outcome}\n"));
    {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&a.log)
        {
            let _ = f.write_all(text.as_bytes());
        }
    }
    let _ = std::fs::write(&a.result, format!("{outcome}\n"));
    if a.relaunch {
        RealApply.launch(&a.install.join("OpenDTF.exe"));
    }
    i32::from(r.is_err())
}

/// CI (the Windows package job): unpack `zip` next to the per-user install
/// at `install` and apply it the way an update does (no wait, no relaunch),
/// then check the install is the zip's. Prints what it did; exit 0 when it
/// all holds.
pub fn self_test_cli(args: &[String]) -> i32 {
    let [zip, install] = args else {
        println!("usage: --update-self-test <zip> <install folder>");
        return 2;
    };
    let (zip, install) = (PathBuf::from(zip), PathBuf::from(install));
    let run = || -> Result<(), String> {
        let parent = install.parent().ok_or("no parent folder")?;
        let unpacked = parent.join(format!("{STAGING}-unpack"));
        let root = unzip_package(&zip, &unpacked)?;
        let staging = parent.join(STAGING);
        let _ = std::fs::remove_dir_all(&staging);
        std::fs::rename(&root, &staging).map_err(|e| e.to_string())?;
        let _ = std::fs::remove_dir_all(&unpacked);
        let want = std::fs::read(staging.join("OpenDTF.exe")).map_err(|e| e.to_string())?;
        // Something only the old install has, to see it go.
        std::fs::write(install.join("old-only.txt"), "old").map_err(|e| e.to_string())?;
        let a = ApplyArgs {
            staging,
            install: install.clone(),
            pid: 0xFFFF_FFF0,
            version: env!("CARGO_PKG_VERSION").into(),
            relaunch: false,
            result: parent.join("update-self-test-result.txt"),
            log: parent.join("update-self-test.log"),
        };
        apply(&a, &mut RealApply, &mut |l| println!("  {l}"))?;
        let got = std::fs::read(install.join("OpenDTF.exe")).map_err(|e| e.to_string())?;
        if got != want {
            return Err("the installed OpenDTF.exe isn't the zip's".into());
        }
        if install.join("old-only.txt").exists() {
            return Err("a file of the old version is still there".into());
        }
        if !install.join(MARKER).is_file() {
            return Err("no install marker".into());
        }
        if parent.join(BACKUP).exists() {
            return Err("the old version was left behind".into());
        }
        Ok(())
    };
    match run() {
        Ok(()) => {
            println!("update self-test: OK");
            0
        }
        Err(e) => {
            println!("update self-test: FAILED: {e}");
            1
        }
    }
}

// ── uninstall ─────────────────────────────────────────────────────────

/// `OpenDTF.exe --uninstall [--quiet]`: the exit code.
pub fn uninstall_cli(args: &[String]) -> i32 {
    let quiet = args.iter().any(|a| a == "--quiet");
    let Some(install) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
    else {
        return 1;
    };
    let say = |text: &str, warn: bool| {
        if !quiet {
            opendtf_win::install::message(text, warn);
        }
    };
    if install.join("unins000.exe").is_file() {
        say(
            "This OpenDTF was installed with the setup: uninstall it in Settings › Apps.",
            true,
        );
        return 1;
    }
    // Other OpenDTF windows from this install.
    let me = std::process::id();
    if let Ok(procs) = opendtf_win::process::processes() {
        for p in procs
            .iter()
            .filter(|p| p.pid != me && p.name().eq_ignore_ascii_case("OpenDTF"))
        {
            if opendtf_win::process::image_path(p.pid).is_some_and(|x| x.starts_with(&install)) {
                let _ = opendtf_win::process::terminate(p.pid);
            }
        }
    }
    // The printer: back to the Lancelot driver, if the user wants.
    let mut driver_note = "The printer driver was not changed.".to_string();
    let check = crate::driver_helper::check(&mut crate::driver_helper::RealSys);
    if check.code == 10 {
        let yes = quiet
            || opendtf_win::setup::ask(
                "Switch the printer back to the Lancelot driver so Colorbox can use it?\n\n\
                 Yes removes OpenDTF's printer driver. No keeps it, and Colorbox can't print.",
                true,
            );
        if yes {
            let file = std::env::temp_dir().join(format!("opendtf-restore-{me}.txt"));
            let exe = install.join("OpenDTF.exe");
            let args = vec![
                crate::driver_helper::FLAG.to_string(),
                "restore".into(),
                "--result".into(),
                file.to_string_lossy().into_owned(),
            ];
            let code = match opendtf_win::install::run_elevated(&exe, &args) {
                Ok(c) => c.map_or(6, |c| c as i32),
                Err(_) => crate::driver::EXIT_DECLINED,
            };
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            let _ = std::fs::remove_file(&file);
            let (_, said, _) = crate::driver_helper::read_result(&text);
            driver_note = if code == 0 {
                said.lines()
                    .next()
                    .unwrap_or("The printer uses the Lancelot driver again.")
                    .to_string()
            } else {
                format!(
                    "The printer couldn't be switched back to the Lancelot driver (code {code}). {}",
                    said.lines().next().unwrap_or("")
                )
                .trim()
                .to_string()
            };
        } else {
            driver_note =
                "The printer still uses OpenDTF's driver, so Colorbox can't print. To switch \
                           back, reinstall OpenDTF and use Switch back to Lancelot (Colorbox)."
                    .into();
        }
    }
    if let Some(p) = opendtf_win::setup::known_folder(opendtf_win::setup::Folder::Programs) {
        let _ = std::fs::remove_dir_all(p.join("OpenDTF"));
    }
    if let Some(d) = opendtf_win::setup::known_folder(opendtf_win::setup::Folder::Desktop) {
        let _ = std::fs::remove_file(d.join("OpenDTF.lnk"));
    }
    let _ = opendtf_win::setup::delete_user_key(UNINSTALL_KEY);
    // The folder goes once this process has ended: a copy of OpenDTF.exe in
    // the temp folder removes it.
    let finisher = std::env::temp_dir().join(format!("opendtf-uninstall-{me}.exe"));
    let started = std::fs::copy(install.join("OpenDTF.exe"), &finisher).is_ok()
        && std::process::Command::new(&finisher)
            .arg("--uninstall-finish")
            .arg(&install)
            .arg(me.to_string())
            .current_dir(std::env::temp_dir())
            .spawn()
            .is_ok();
    let folder_note = if started {
        String::new()
    } else {
        format!(" Delete the folder {} yourself.", install.display())
    };
    say(
        &format!(
            "OpenDTF was uninstalled. Your settings in %APPDATA%\\OpenDTF were kept.{folder_note}\n\n{driver_note}"
        ),
        false,
    );
    0
}

/// `--uninstall-finish <install> <pid>`: once the uninstaller has ended,
/// remove the install folder, then this copy at the next restart.
pub fn uninstall_finish_cli(args: &[String]) -> i32 {
    let [install, pid] = args else {
        return 2;
    };
    let install = PathBuf::from(install);
    // Only ever an OpenDTF install folder.
    if !install.join("OpenDTF.exe").is_file() {
        return 1;
    }
    opendtf_win::setup::wait_exit(pid.parse().unwrap_or(0), 120_000);
    let mut ok = false;
    for _ in 0..20 {
        if std::fs::remove_dir_all(&install).is_ok() || !install.exists() {
            ok = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    if let Ok(me) = std::env::current_exe() {
        let _ = opendtf_win::setup::delete_on_restart(&me);
    }
    i32::from(!ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("opendtf-wininst-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[derive(Default)]
    struct Fake {
        quit: bool,
        registered: Vec<String>,
        pauses: usize,
    }

    impl ApplySys for Fake {
        fn wait_exit(&mut self, _pid: u32) -> bool {
            self.quit
        }
        fn register(&mut self, _install: &Path, version: &str) -> Result<(), String> {
            self.registered.push(version.into());
            Ok(())
        }
        fn launch(&mut self, _exe: &Path) {}
        fn pause(&mut self) {
            self.pauses += 1;
        }
    }

    fn setup(root: &Path, old_wrapper: bool) -> ApplyArgs {
        let install = root.join("OpenDTF");
        std::fs::create_dir_all(install.join("driver")).unwrap();
        std::fs::write(install.join("OpenDTF.exe"), "old").unwrap();
        std::fs::write(install.join("old-only.txt"), "x").unwrap();
        if old_wrapper {
            std::fs::write(install.join("uninstall.ps1"), "old script").unwrap();
        }
        let staging = root.join(STAGING);
        std::fs::create_dir_all(staging.join("driver")).unwrap();
        std::fs::write(staging.join("OpenDTF.exe"), "new").unwrap();
        std::fs::write(staging.join("driver").join("install-driver.ps1"), "w").unwrap();
        ApplyArgs {
            staging,
            install,
            pid: 1,
            version: "9.9.9".into(),
            relaunch: false,
            result: root.join("r.txt"),
            log: root.join("l.txt"),
        }
    }

    #[test]
    fn an_update_swaps_the_folder_and_keeps_old_shortcuts_working() {
        let root = temp("swap");
        let a = setup(&root, true);
        let mut sys = Fake {
            quit: true,
            ..Fake::default()
        };
        let mut log = Vec::new();
        apply(&a, &mut sys, &mut |l| log.push(l.to_string())).unwrap();
        assert_eq!(
            std::fs::read_to_string(a.install.join("OpenDTF.exe")).unwrap(),
            "new"
        );
        assert!(a.install.join("driver/install-driver.ps1").is_file());
        assert!(!a.install.join("old-only.txt").exists(), "old files go");
        assert_eq!(
            std::fs::read_to_string(a.install.join("uninstall.ps1")).unwrap(),
            UNINSTALL_WRAPPER
        );
        assert!(a.install.join(MARKER).is_file());
        assert!(!a.staging.exists() && !root.join(BACKUP).exists());
        assert_eq!(sys.registered, vec!["9.9.9".to_string()]);
        assert!(log.iter().any(|l| l == "old version removed"), "{log:?}");
        // A new install (no uninstall.ps1) gets no wrapper.
        let root = temp("swap-new");
        let a = setup(&root, false);
        apply(
            &a,
            &mut Fake {
                quit: true,
                ..Fake::default()
            },
            &mut |_| {},
        )
        .unwrap();
        assert!(!a.install.join("uninstall.ps1").exists());
    }

    #[test]
    fn a_failed_update_leaves_the_old_version() {
        // OpenDTF didn't quit: nothing moves.
        let root = temp("noquit");
        let a = setup(&root, false);
        let e = apply(&a, &mut Fake::default(), &mut |_| {}).unwrap_err();
        assert_eq!(e, "OpenDTF didn't quit");
        assert_eq!(
            std::fs::read_to_string(a.install.join("OpenDTF.exe")).unwrap(),
            "old"
        );
        // No OpenDTF.exe in the update: nothing moves.
        let root = temp("noexe");
        let a = setup(&root, false);
        std::fs::remove_file(a.staging.join("OpenDTF.exe")).unwrap();
        let mut sys = Fake {
            quit: true,
            ..Fake::default()
        };
        assert!(apply(&a, &mut sys, &mut |_| {}).is_err());
        assert_eq!(
            std::fs::read_to_string(a.install.join("OpenDTF.exe")).unwrap(),
            "old"
        );
        assert!(sys.registered.is_empty());
        // The move in fails (the staging folder vanished): the old one is
        // put back.
        let root = temp("gone");
        let a = setup(&root, false);
        let mut sys = FailIn {
            staging: Some(a.staging.clone()),
        };
        let e = apply(&a, &mut sys, &mut |_| {}).unwrap_err();
        assert!(e.contains("the old one was put back"), "{e}");
        assert_eq!(
            std::fs::read_to_string(a.install.join("OpenDTF.exe")).unwrap(),
            "old"
        );
    }

    /// Removes the staging folder while the old version is being moved
    /// aside, so the move in fails.
    #[derive(Default)]
    struct FailIn {
        staging: Option<PathBuf>,
    }

    impl ApplySys for FailIn {
        fn wait_exit(&mut self, _pid: u32) -> bool {
            true
        }
        fn register(&mut self, _: &Path, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn launch(&mut self, _: &Path) {}
        fn pause(&mut self) {}
        fn moved_aside(&mut self) {
            if let Some(s) = self.staging.take() {
                let _ = std::fs::remove_dir_all(s);
            }
        }
    }

    #[test]
    fn apply_arguments_round_trip() {
        let a = ApplyArgs {
            staging: "C:\\a b\\OpenDTF.update".into(),
            install: "C:\\a b\\OpenDTF".into(),
            pid: 42,
            version: "1.14.0".into(),
            relaunch: true,
            result: "r".into(),
            log: "l".into(),
        };
        let v: Vec<String> = a
            .to_args()
            .iter()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        assert_eq!(v[0], "--update-apply");
        assert_eq!(ApplyArgs::parse(&v[1..]), Some(a));
        assert_eq!(ApplyArgs::parse(&v[1..4]), None);
    }

    #[test]
    fn a_package_unpacks_its_top_folder_safely() {
        let root = temp("unzip");
        let zip = root.join("p.zip");
        std::fs::write(
            &zip,
            crate::support::zip_stored(&[
                ("OpenDTF\\OpenDTF.exe".into(), b"exe".to_vec()),
                ("OpenDTF\\driver\\install-driver.ps1".into(), b"w".to_vec()),
                ("OpenDTF/cli/opendtf.exe".into(), b"cli".to_vec()),
            ]),
        )
        .unwrap();
        let out = root.join("out");
        let top = unzip_package(&zip, &out).unwrap();
        assert_eq!(top, out.join("OpenDTF"));
        assert_eq!(std::fs::read(top.join("OpenDTF.exe")).unwrap(), b"exe");
        assert!(top.join("driver").join("install-driver.ps1").is_file());
        assert!(top.join("cli").join("opendtf.exe").is_file());
        // Unsafe names stop it; so does a package without OpenDTF.exe.
        std::fs::write(
            &zip,
            crate::support::zip_stored(&[("../evil.exe".into(), b"x".to_vec())]),
        )
        .unwrap();
        assert!(unzip_package(&zip, &out).unwrap_err().contains("unsafe"));
        assert!(!root.join("evil.exe").exists());
        std::fs::write(
            &zip,
            crate::support::zip_stored(&[("OpenDTF/README.txt".into(), b"x".to_vec())]),
        )
        .unwrap();
        assert!(
            unzip_package(&zip, &out)
                .unwrap_err()
                .contains("no OpenDTF.exe")
        );
        std::fs::remove_dir_all(&root).ok();
    }
}
