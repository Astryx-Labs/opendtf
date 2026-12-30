//! What OpenDTF's own updater and uninstaller (the per-user, install.ps1
//! kind of install) need from Windows, without PowerShell:
//!
//! - [`wait_exit`]: `OpenProcess(PROCESS_SYNCHRONIZE)` and
//!   `WaitForSingleObject` (a process that's gone counts as ended);
//! - [`set_user_string`] / [`delete_user_key`]: `RegSetKeyValueW(REG_SZ)` and
//!   `RegDeleteTreeW` under `HKEY_CURRENT_USER` (the Settings › Apps entry);
//! - [`known_folder`]: `SHGetKnownFolderPath` for the Start menu's Programs
//!   folder and the Desktop (both can be redirected, OneDrive for one), freed
//!   with `CoTaskMemFree`;
//! - [`delete_on_restart`]: `MoveFileExW(MOVEFILE_DELAY_UNTIL_REBOOT)`, for
//!   the uninstaller's own copy in the temp folder;
//! - [`ask`]: a Yes/No message box (`MessageBoxW(MB_YESNO)`).
//!
//! Elsewhere they do nothing (or fail with "not available").

use std::io;
use std::path::{Path, PathBuf};

/// A shell folder [`known_folder`] finds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Folder {
    /// Start menu › Programs (the user's).
    Programs,
    /// The user's Desktop.
    Desktop,
}

#[cfg(not(windows))]
fn unavailable() -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, "not available")
}

/// Wait up to `ms` for process `pid` to end: `true` once it has (or it
/// was never there).
pub fn wait_exit(pid: u32, ms: u32) -> bool {
    #[cfg(windows)]
    {
        imp::wait_exit(pid, ms)
    }
    #[cfg(not(windows))]
    {
        let _ = (pid, ms);
        true
    }
}

/// Set a text value under `HKEY_CURRENT_USER\<key>` (the key is made if
/// needed).
pub fn set_user_string(key: &str, name: &str, value: &str) -> io::Result<()> {
    #[cfg(windows)]
    {
        imp::set_user_string(key, name, value)
    }
    #[cfg(not(windows))]
    {
        let _ = (key, name, value);
        Err(unavailable())
    }
}

/// Delete `HKEY_CURRENT_USER\<key>` and everything under it (gone already
/// is fine).
pub fn delete_user_key(key: &str) -> io::Result<()> {
    #[cfg(windows)]
    {
        imp::delete_user_key(key)
    }
    #[cfg(not(windows))]
    {
        let _ = key;
        Err(unavailable())
    }
}

/// Where a shell folder is for this user.
pub fn known_folder(f: Folder) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        imp::known_folder(f)
    }
    #[cfg(not(windows))]
    {
        let _ = f;
        None
    }
}

/// Delete `path` when Windows next starts (a running program can't delete
/// its own file).
pub fn delete_on_restart(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        imp::delete_on_restart(path)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err(unavailable())
    }
}

/// A Yes/No question ("OpenDTF"): `true` for Yes. `default_yes` elsewhere.
pub fn ask(text: &str, default_yes: bool) -> bool {
    #[cfg(windows)]
    {
        let _ = default_yes;
        imp::ask(text)
    }
    #[cfg(not(windows))]
    {
        let _ = text;
        default_yes
    }
}

#[cfg(windows)]
mod imp {
    use super::Folder;
    use std::io;
    use std::path::{Path, PathBuf};
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_DELAY_UNTIL_REBOOT, MoveFileExW};
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, REG_SZ, RegDeleteTreeW, RegSetKeyValueW,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };
    use windows_sys::Win32::UI::Shell::{
        FOLDERID_Desktop, FOLDERID_Programs, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IDYES, MB_DEFBUTTON1, MB_ICONQUESTION, MB_SETFOREGROUND, MB_YESNO, MessageBoxW,
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    fn os_err(what: &str, code: u32) -> io::Error {
        let e = io::Error::from_raw_os_error(code as i32);
        io::Error::new(e.kind(), format!("{what}: {e}"))
    }

    pub fn wait_exit(pid: u32, ms: u32) -> bool {
        // SAFETY: rights and pid by value; a null result is checked.
        let h = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
        if h.is_null() {
            return true;
        }
        // SAFETY: `h` was opened with PROCESS_SYNCHRONIZE.
        let r = unsafe { WaitForSingleObject(h, ms) };
        // SAFETY: `h` is ours, closed once.
        unsafe { CloseHandle(h) };
        r == WAIT_OBJECT_0
    }

    pub fn set_user_string(key: &str, name: &str, value: &str) -> io::Result<()> {
        let (k, n, v) = (wide(key), wide(name), wide(value));
        // SAFETY: the strings are NUL-terminated and outlive the call; the
        // data size is `v`'s in bytes, its NUL included (as REG_SZ wants).
        let r = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                k.as_ptr(),
                n.as_ptr(),
                REG_SZ,
                v.as_ptr().cast(),
                (v.len() * 2) as u32,
            )
        };
        if r != 0 {
            return Err(os_err("RegSetKeyValueW", r));
        }
        Ok(())
    }

    pub fn delete_user_key(key: &str) -> io::Result<()> {
        let k = wide(key);
        // SAFETY: `k` is NUL-terminated and outlives the call.
        match unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, k.as_ptr()) } {
            0 | 2 => Ok(()), // 2: ERROR_FILE_NOT_FOUND, gone already
            r => Err(os_err("RegDeleteTreeW", r)),
        }
    }

    pub fn known_folder(f: Folder) -> Option<PathBuf> {
        let id = match f {
            Folder::Programs => FOLDERID_Programs,
            Folder::Desktop => FOLDERID_Desktop,
        };
        let mut p = null_mut();
        // SAFETY: `id` outlives the call; `p` receives a string Windows
        // allocated, freed below with CoTaskMemFree (also on failure).
        let r = unsafe { SHGetKnownFolderPath(&id, KF_FLAG_DEFAULT as u32, null_mut(), &mut p) };
        let out = if r == 0 && !p.is_null() {
            // SAFETY: `p` is a NUL-terminated UTF-16 string from Windows.
            let len = (0..).take_while(|&i| unsafe { *p.add(i) } != 0).count();
            // SAFETY: `len` units were just read from `p`.
            let s = unsafe { std::slice::from_raw_parts(p, len) };
            Some(PathBuf::from(String::from_utf16_lossy(s)))
        } else {
            None
        };
        // SAFETY: `p` came from SHGetKnownFolderPath (null is allowed).
        unsafe { CoTaskMemFree(p.cast()) };
        out
    }

    pub fn delete_on_restart(path: &Path) -> io::Result<()> {
        let w = wide(&path.to_string_lossy());
        // SAFETY: `w` is NUL-terminated; a null new name means delete.
        if unsafe { MoveFileExW(w.as_ptr(), null(), MOVEFILE_DELAY_UNTIL_REBOOT) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn ask(text: &str) -> bool {
        let (t, title) = (wide(text), wide("OpenDTF"));
        // SAFETY: both strings are NUL-terminated and outlive the call.
        let r = unsafe {
            MessageBoxW(
                null_mut(),
                t.as_ptr(),
                title.as_ptr(),
                MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON1 | MB_SETFOREGROUND,
            )
        };
        r == IDYES
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_that_isnt_there_has_ended() {
        // Far above any real pid.
        assert!(wait_exit(0xFFFF_FFF0, 10));
    }

    #[cfg(windows)]
    #[test]
    fn the_real_folders_and_registry_answer() {
        assert!(known_folder(Folder::Programs).is_some_and(|p| p.is_dir()));
        assert!(known_folder(Folder::Desktop).is_some());
        let key = format!("Software\\OpenDTF-test-{}", std::process::id());
        set_user_string(&key, "DisplayVersion", "1.2.3").unwrap();
        delete_user_key(&key).unwrap();
        delete_user_key(&key).unwrap();
        // Our own process hasn't ended.
        assert!(!wait_exit(std::process::id(), 10));
    }

    #[cfg(not(windows))]
    #[test]
    fn elsewhere_it_is_not_available() {
        assert!(set_user_string("x", "y", "z").is_err());
        assert_eq!(known_folder(Folder::Programs), None);
        assert!(ask("?", true));
    }
}
