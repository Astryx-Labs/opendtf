//! The running processes, read-only: names, ids, image paths and which
//! listen on given TCP ports. For finding Colorbox (which holds the printer
//! while it runs) without PowerShell.
//!
//! The calls: `CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS)` with
//! `Process32FirstW`/`Process32NextW` for names and ids;
//! `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` with
//! `QueryFullProcessImageNameW` for a path (other users' processes may refuse:
//! no path then); `GetExtendedTcpTable(TCP_TABLE_OWNER_PID_LISTENER, IPv4)`
//! for the listening ports' owners.
//!
//! Closing (for "Close Colorbox and install driver…", only after the user
//! confirmed it): `EnumWindows` with `GetWindowThreadProcessId` and
//! `IsWindowVisible` finds a process's top-level windows, `PostMessageW
//! (WM_CLOSE)` asks each to close (as clicking X does); what is left is
//! stopped with `OpenProcess(PROCESS_TERMINATE)` and `TerminateProcess`.
//!
//! Elsewhere every call fails with "not available".

use std::io;
use std::path::PathBuf;

/// One running process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Process {
    pub pid: u32,
    /// The executable's file name (`Colorbox.exe`).
    pub exe: String,
}

impl Process {
    /// The name without `.exe`, as PowerShell's `ProcessName` shows it.
    pub fn name(&self) -> &str {
        let e = self.exe.as_str();
        if e.len() > 4 && e[e.len() - 4..].eq_ignore_ascii_case(".exe") {
            &e[..e.len() - 4]
        } else {
            e
        }
    }
}

/// Every running process.
pub fn processes() -> io::Result<Vec<Process>> {
    #[cfg(windows)]
    {
        imp::processes()
    }
    #[cfg(not(windows))]
    {
        Err(unavailable())
    }
}

/// A process's full image path (`None` if Windows won't say, e.g. a system
/// process or another user's).
pub fn image_path(pid: u32) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        imp::image_path(pid)
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        None
    }
}

/// The ids of the processes listening on any of `ports` (TCP, IPv4).
pub fn listeners(ports: &[u16]) -> io::Result<Vec<u32>> {
    #[cfg(windows)]
    {
        imp::listeners(ports)
    }
    #[cfg(not(windows))]
    {
        let _ = ports;
        Err(unavailable())
    }
}

/// Ask a process's visible top-level windows to close (`WM_CLOSE`, as
/// clicking X does). The number of windows asked (0 elsewhere).
pub fn close_windows(pid: u32) -> usize {
    #[cfg(windows)]
    {
        imp::close_windows(pid)
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        0
    }
}

/// Stop a process at once (it can't save anything). A process running with
/// more rights than this one refuses (access denied).
pub fn terminate(pid: u32) -> io::Result<()> {
    #[cfg(windows)]
    {
        imp::terminate(pid)
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        Err(unavailable())
    }
}

/// This process's id.
pub fn current_pid() -> u32 {
    std::process::id()
}

/// A port number from a `MIB_TCPROW_OWNER_PID.dwLocalPort` (network byte
/// order in the low 16 bits).
pub fn port_from_row(dw: u32) -> u16 {
    u16::from_be((dw & 0xffff) as u16)
}

#[cfg(not(windows))]
fn unavailable() -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, "not available")
}

#[cfg(windows)]
mod imp {
    use super::{Process, port_from_row};
    use std::io;
    use std::path::PathBuf;
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_INSUFFICIENT_BUFFER, ERROR_NO_MORE_FILES, GetLastError, HANDLE,
        INVALID_HANDLE_VALUE, NO_ERROR,
    };
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
    };
    use windows_sys::Win32::Networking::WinSock::AF_INET;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
        QueryFullProcessImageNameW, TerminateProcess,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
    };

    /// A handle, closed on drop.
    struct Handle(HANDLE);

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: `self.0` is a valid handle we own, closed once here.
            unsafe { CloseHandle(self.0) };
        }
    }

    fn err(what: &str) -> io::Error {
        let e = io::Error::last_os_error();
        io::Error::new(e.kind(), format!("{what}: {e}"))
    }

    fn text(w: &[u16]) -> String {
        let end = w.iter().position(|&c| c == 0).unwrap_or(w.len());
        String::from_utf16_lossy(&w[..end])
    }

    pub fn processes() -> io::Result<Vec<Process>> {
        // SAFETY: flags by value; the result is checked below.
        let h = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if h == INVALID_HANDLE_VALUE {
            return Err(err("CreateToolhelp32Snapshot"));
        }
        let snap = Handle(h);
        let mut e = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut out = Vec::new();
        // SAFETY: `e` is writable with dwSize set; `snap` is a process
        // snapshot.
        let mut ok = unsafe { Process32FirstW(snap.0, &mut e) };
        while ok != 0 {
            out.push(Process {
                pid: e.th32ProcessID,
                exe: text(&e.szExeFile),
            });
            // SAFETY: as above.
            ok = unsafe { Process32NextW(snap.0, &mut e) };
        }
        // SAFETY: reads this thread's last error; no memory involved.
        match unsafe { GetLastError() } {
            ERROR_NO_MORE_FILES => Ok(out),
            _ if !out.is_empty() => Ok(out),
            _ => Err(err("Process32FirstW")),
        }
    }

    pub fn image_path(pid: u32) -> Option<PathBuf> {
        // SAFETY: rights and pid by value; a null result is checked.
        let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if h.is_null() {
            return None;
        }
        let p = Handle(h);
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        // SAFETY: `buf` holds `n` UTF-16 units; Windows writes at most that
        // and sets `n` to the length written.
        let ok = unsafe {
            QueryFullProcessImageNameW(p.0, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut n)
        };
        (ok != 0).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..n as usize])))
    }

    /// What [`close_windows`]' callback reads and counts.
    struct Closing {
        pid: u32,
        asked: usize,
    }

    unsafe extern "system" fn close_one(w: HWND, l: LPARAM) -> windows_sys::core::BOOL {
        // SAFETY: `l` is the `&mut Closing` that `close_windows` passed to
        // EnumWindows, alive for the whole enumeration.
        let c = unsafe { &mut *(l as *mut Closing) };
        let mut pid = 0u32;
        // SAFETY: `w` is a window EnumWindows handed us; `pid` is writable.
        unsafe { GetWindowThreadProcessId(w, &mut pid) };
        // SAFETY: `w` as above; posting needs no memory of ours.
        if pid == c.pid
            && unsafe { IsWindowVisible(w) } != 0
            && unsafe { PostMessageW(w, WM_CLOSE, 0, 0) } != 0
        {
            c.asked += 1;
        }
        1
    }

    pub fn close_windows(pid: u32) -> usize {
        let mut c = Closing { pid, asked: 0 };
        // SAFETY: the callback reads `c` only during this call.
        unsafe { EnumWindows(Some(close_one), &mut c as *mut Closing as LPARAM) };
        c.asked
    }

    pub fn terminate(pid: u32) -> io::Result<()> {
        // SAFETY: rights and pid by value; a null result is checked.
        let h = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
        if h.is_null() {
            return Err(err("OpenProcess"));
        }
        let p = Handle(h);
        // SAFETY: `p.0` was opened with PROCESS_TERMINATE.
        if unsafe { TerminateProcess(p.0, 1) } == 0 {
            return Err(err("TerminateProcess"));
        }
        Ok(())
    }

    pub fn listeners(ports: &[u16]) -> io::Result<Vec<u32>> {
        let mut size = 0u32;
        let mut buf: Vec<u32> = Vec::new();
        loop {
            // SAFETY: `buf` is writable for `size` bytes (u32-aligned, as the
            // table needs); a zero size with a null pointer asks for the size.
            let r = unsafe {
                GetExtendedTcpTable(
                    if buf.is_empty() {
                        std::ptr::null_mut()
                    } else {
                        buf.as_mut_ptr().cast()
                    },
                    &mut size,
                    0,
                    AF_INET as u32,
                    TCP_TABLE_OWNER_PID_LISTENER,
                    0,
                )
            };
            match r {
                NO_ERROR => break,
                ERROR_INSUFFICIENT_BUFFER => buf = vec![0u32; (size as usize).div_ceil(4) + 1],
                e => {
                    return Err(io::Error::new(
                        io::Error::from_raw_os_error(e as i32).kind(),
                        format!(
                            "GetExtendedTcpTable: {}",
                            io::Error::from_raw_os_error(e as i32)
                        ),
                    ));
                }
            }
        }
        // MIB_TCPTABLE_OWNER_PID: a u32 count, then that many 6-u32 rows.
        let row = std::mem::size_of::<MIB_TCPROW_OWNER_PID>() / 4;
        let count = buf.first().copied().unwrap_or(0) as usize;
        let mut out: Vec<u32> = buf
            .get(1..1 + count * row)
            .unwrap_or(&[])
            .chunks_exact(row)
            .filter(|r| ports.contains(&port_from_row(r[2])))
            .map(|r| r[5])
            .collect();
        out.sort_unstable();
        out.dedup();
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_drop_exe_like_powershell() {
        let p = |e: &str| Process {
            pid: 1,
            exe: e.into(),
        };
        assert_eq!(p("Colorbox.exe").name(), "Colorbox");
        assert_eq!(p("C_M1630 Pro_Driver.EXE").name(), "C_M1630 Pro_Driver");
        assert_eq!(p("System").name(), "System");
        assert_eq!(p(".exe").name(), ".exe");
    }

    #[test]
    fn ports_come_in_network_order() {
        // 9100 = 0x238C, stored as 0x8C23 in the low word.
        assert_eq!(port_from_row(0x0000_8C23), 9100);
        assert_eq!(port_from_row(0xFFFF_0D52), 21005);
    }

    /// The real scan finds this test's own process.
    #[cfg(windows)]
    #[test]
    fn the_real_scan_finds_this_process() {
        let me = current_pid();
        let all = processes().unwrap();
        let mine = all
            .iter()
            .find(|p| p.pid == me)
            .expect("own process listed");
        let exe = std::env::current_exe().unwrap();
        let file = exe.file_name().unwrap().to_string_lossy().to_string();
        assert!(
            mine.exe.eq_ignore_ascii_case(&file),
            "{} vs {file}",
            mine.exe
        );
        assert!(image_path(me).is_some());
        assert!(listeners(&[9100, 21005]).is_ok());
    }

    #[cfg(not(windows))]
    #[test]
    fn elsewhere_it_is_not_available() {
        assert!(processes().is_err());
        assert!(listeners(&[9100]).is_err());
        assert_eq!(image_path(1), None);
    }
}
