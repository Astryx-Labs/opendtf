//! A Windows printer driver's own settings: paper type and quality in its
//! `DEVMODEW`, and the driver's own settings window.
//!
//! The calls:
//! - `DeviceCapabilitiesW` with `DC_MEDIATYPES` / `DC_MEDIATYPENAMES` (the
//!   paper types and their names, 64 characters each) and
//!   `DC_ENUMRESOLUTIONS` (pairs of `LONG` dots per inch);
//! - `OpenPrinterW` and `DocumentPropertiesW` read the printer's default
//!   `DEVMODEW`, and with `DM_IN_PROMPT | DM_IN_BUFFER | DM_OUT_BUFFER` show
//!   the driver's window over the app (`GetForegroundWindow`, when it is one
//!   of this process's windows) and return what was set there.
//!
//! A `DEVMODEW` is kept as bytes ([`DevMode`]): the public part (wingdi.h)
//! then `dmDriverExtra` bytes the driver keeps for itself. The few fields
//! read and set here are at fixed offsets, so this part is plain Rust and
//! tested on every system. Elsewhere the calls fail with "not available".

#[cfg(not(windows))]
use std::io;

/// `dmFields` bits (wingdi.h).
pub const DM_PRINTQUALITY: u32 = 0x0000_0400;
pub const DM_YRESOLUTION: u32 = 0x0000_2000;
pub const DM_MEDIATYPE: u32 = 0x0200_0000;

/// Byte offsets in `DEVMODEW` (wingdi.h; checked against `windows-sys` in
/// a Windows test).
const OFF_SIZE: usize = 68;
const OFF_DRIVER_EXTRA: usize = 70;
const OFF_FIELDS: usize = 72;
const OFF_PRINT_QUALITY: usize = 90;
const OFF_Y_RESOLUTION: usize = 96;
const OFF_MEDIA_TYPE: usize = 196;
/// `sizeof(DEVMODEW)` today.
pub const DEVMODEW_SIZE: usize = 220;

/// A `DEVMODEW` as the driver gave it: public part and private part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DevMode(Vec<u8>);

impl DevMode {
    /// Checks the sizes the record states (`dmSize + dmDriverExtra` bytes,
    /// at least up to `dmFields`); extra bytes after it are dropped.
    pub fn from_bytes(mut b: Vec<u8>) -> Option<DevMode> {
        if b.len() < OFF_FIELDS + 4 {
            return None;
        }
        let size = u16::from_le_bytes([b[OFF_SIZE], b[OFF_SIZE + 1]]) as usize;
        let extra = u16::from_le_bytes([b[OFF_DRIVER_EXTRA], b[OFF_DRIVER_EXTRA + 1]]) as usize;
        if size < OFF_FIELDS + 4 || b.len() < size + extra {
            return None;
        }
        b.truncate(size + extra);
        Some(DevMode(b))
    }

    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    fn size(&self) -> usize {
        u16::from_le_bytes([self.0[OFF_SIZE], self.0[OFF_SIZE + 1]]) as usize
    }

    /// The public part holds `n` bytes at `off`.
    fn has(&self, off: usize, n: usize) -> bool {
        off + n <= self.size()
    }

    pub fn fields(&self) -> u32 {
        u32::from_le_bytes(
            self.0[OFF_FIELDS..OFF_FIELDS + 4]
                .try_into()
                .unwrap_or([0; 4]),
        )
    }

    fn set_fields(&mut self, f: u32) {
        self.0[OFF_FIELDS..OFF_FIELDS + 4].copy_from_slice(&f.to_le_bytes());
    }

    fn i16_at(&self, off: usize) -> i16 {
        i16::from_le_bytes([self.0[off], self.0[off + 1]])
    }

    /// `dmMediaType`, when the driver uses it.
    pub fn media_type(&self) -> Option<u32> {
        (self.fields() & DM_MEDIATYPE != 0 && self.has(OFF_MEDIA_TYPE, 4)).then(|| {
            u32::from_le_bytes(
                self.0[OFF_MEDIA_TYPE..OFF_MEDIA_TYPE + 4]
                    .try_into()
                    .unwrap_or([0; 4]),
            )
        })
    }

    /// Sets `dmMediaType` (false when the record is too short for it).
    pub fn set_media_type(&mut self, v: u32) -> bool {
        if !self.has(OFF_MEDIA_TYPE, 4) {
            return false;
        }
        self.0[OFF_MEDIA_TYPE..OFF_MEDIA_TYPE + 4].copy_from_slice(&v.to_le_bytes());
        self.set_fields(self.fields() | DM_MEDIATYPE);
        true
    }

    /// `dmPrintQuality` and `dmYResolution` (the same as x without
    /// `DM_YRESOLUTION`), when the driver uses them. Negative values are the
    /// `DMRES_*` levels.
    pub fn quality(&self) -> Option<(i16, i16)> {
        let f = self.fields();
        if f & DM_PRINTQUALITY == 0 || !self.has(OFF_Y_RESOLUTION, 2) {
            return None;
        }
        let x = self.i16_at(OFF_PRINT_QUALITY);
        let y = if f & DM_YRESOLUTION != 0 {
            self.i16_at(OFF_Y_RESOLUTION)
        } else {
            x
        };
        Some((x, y))
    }

    /// Sets `dmPrintQuality` and `dmYResolution`.
    pub fn set_quality(&mut self, x: i16, y: i16) -> bool {
        if !self.has(OFF_Y_RESOLUTION, 2) {
            return false;
        }
        self.0[OFF_PRINT_QUALITY..OFF_PRINT_QUALITY + 2].copy_from_slice(&x.to_le_bytes());
        self.0[OFF_Y_RESOLUTION..OFF_Y_RESOLUTION + 2].copy_from_slice(&y.to_le_bytes());
        self.set_fields(self.fields() | DM_PRINTQUALITY | DM_YRESOLUTION);
        true
    }
}

/// What a driver offers: its paper types (code, name) and resolutions
/// (x, y dpi), and its current settings.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Caps {
    pub media: Vec<(u32, String)>,
    pub resolutions: Vec<(i32, i32)>,
    pub current: Option<DevMode>,
}

/// `DC_MEDIATYPENAMES` output: `count` names of 64 UTF-16 units each,
/// NUL-padded.
pub fn media_names(buf: &[u16], count: usize) -> Vec<String> {
    buf.chunks(64)
        .take(count)
        .map(|c| {
            let n = c.iter().position(|&u| u == 0).unwrap_or(c.len());
            String::from_utf16_lossy(&c[..n]).trim().to_string()
        })
        .collect()
}

/// `DC_ENUMRESOLUTIONS` output: (x, y) pairs, each once, in order.
pub fn resolutions(buf: &[i32]) -> Vec<(i32, i32)> {
    let mut v: Vec<(i32, i32)> = Vec::new();
    for p in buf.as_chunks::<2>().0 {
        let r = (p[0], p[1]);
        if r.0 > 0 && r.1 > 0 && !v.contains(&r) {
            v.push(r);
        }
    }
    v
}

/// `bytes` in u64 storage (aligned for a `DEVMODEW`), little-endian, at
/// least `min` bytes long.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn aligned(bytes: &[u8], min: usize) -> Vec<u64> {
    let mut v = vec![0u64; bytes.len().max(min).div_ceil(8)];
    for (i, b) in bytes.iter().enumerate() {
        v[i / 8] |= (*b as u64) << (8 * (i % 8));
    }
    v
}

#[cfg(windows)]
pub use imp::{caps, default_devmode, driver_window};

#[cfg(not(windows))]
fn not_here() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "a Windows driver's settings are only available on Windows",
    )
}

#[cfg(not(windows))]
pub fn caps(_printer: &str) -> io::Result<Caps> {
    Err(not_here())
}

#[cfg(not(windows))]
pub fn default_devmode(_printer: &str) -> io::Result<DevMode> {
    Err(not_here())
}

/// Show the driver's own settings window, starting from `start` (or the
/// printer's defaults). `Ok(None)` when it's canceled. It's modal: call it
/// off the UI thread.
#[cfg(not(windows))]
pub fn driver_window(_printer: &str, _start: Option<&DevMode>) -> io::Result<Option<DevMode>> {
    Err(not_here())
}

#[cfg(windows)]
mod imp {
    use std::io;
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::Graphics::Gdi::{DEVMODEW, DM_IN_BUFFER, DM_IN_PROMPT, DM_OUT_BUFFER};
    use windows_sys::Win32::Graphics::Printing::{
        ClosePrinter, DocumentPropertiesW, OpenPrinterW, PRINTER_HANDLE,
    };
    use windows_sys::Win32::Storage::Xps::{
        DC_ENUMRESOLUTIONS, DC_MEDIATYPENAMES, DC_MEDIATYPES, DeviceCapabilitiesW,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GA_ROOT, GetAncestor, GetForegroundWindow, GetWindowThreadProcessId, IDCANCEL, IDOK,
    };

    use super::{Caps, DevMode, aligned, media_names, resolutions};

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn last_error(what: &str) -> io::Error {
        let e = io::Error::last_os_error();
        io::Error::new(e.kind(), format!("{what}: {e}"))
    }

    /// An open printer, closed when dropped.
    struct Printer {
        h: PRINTER_HANDLE,
        name: Vec<u16>,
    }

    impl Printer {
        fn open(printer: &str) -> io::Result<Printer> {
            let name = wide(printer);
            let mut h = PRINTER_HANDLE { Value: null_mut() };
            // SAFETY: `name` is NUL-terminated; `h` receives the handle.
            if unsafe { OpenPrinterW(name.as_ptr(), &mut h, null()) } == 0 {
                return Err(last_error(&format!("OpenPrinterW({printer})")));
            }
            Ok(Printer { h, name })
        }

        /// The driver's DEVMODEW size in bytes.
        fn devmode_size(&self) -> io::Result<usize> {
            // SAFETY: a zero mode asks for the size; nothing is written.
            let n = unsafe {
                DocumentPropertiesW(
                    null_mut(),
                    self.h,
                    self.name.as_ptr(),
                    null_mut(),
                    null(),
                    0,
                )
            };
            if n <= 0 {
                return Err(last_error("DocumentPropertiesW"));
            }
            Ok(n as usize)
        }
    }

    impl Drop for Printer {
        fn drop(&mut self) {
            // SAFETY: `h` was opened by OpenPrinterW and is closed once.
            unsafe { ClosePrinter(self.h) };
        }
    }

    fn to_devmode(buf: &[u64], size: usize) -> Option<DevMode> {
        // SAFETY: `buf` holds at least `size` initialized bytes.
        let b = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), size) };
        DevMode::from_bytes(b.to_vec())
    }

    pub fn default_devmode(printer: &str) -> io::Result<DevMode> {
        let p = Printer::open(printer)?;
        let size = p.devmode_size()?;
        let mut buf = vec![0u64; size.div_ceil(8)];
        // SAFETY: `buf` holds `size` bytes, aligned for DEVMODEW.
        let r = unsafe {
            DocumentPropertiesW(
                null_mut(),
                p.h,
                p.name.as_ptr(),
                buf.as_mut_ptr().cast::<DEVMODEW>(),
                null(),
                DM_OUT_BUFFER,
            )
        };
        if r < 0 {
            return Err(last_error("DocumentPropertiesW"));
        }
        to_devmode(&buf, size).ok_or_else(|| io::Error::other("the driver's DEVMODE doesn't read"))
    }

    /// Calls DeviceCapabilitiesW twice: the count, then the data into a
    /// buffer of `T` with `per` items per entry.
    fn device_caps<T: Copy + Default>(name: &[u16], cap: u16, per: usize) -> Vec<T> {
        // SAFETY: a null output asks for the count; `name` is NUL-terminated.
        let n = unsafe { DeviceCapabilitiesW(name.as_ptr(), null(), cap, null_mut(), null()) };
        if n <= 0 {
            return Vec::new();
        }
        let mut buf = vec![T::default(); n as usize * per];
        // SAFETY: `buf` holds `n` entries of `per` items, as the count says.
        let m = unsafe {
            DeviceCapabilitiesW(name.as_ptr(), null(), cap, buf.as_mut_ptr().cast(), null())
        };
        if m <= 0 {
            return Vec::new();
        }
        buf.truncate(m.min(n) as usize * per);
        buf
    }

    pub fn caps(printer: &str) -> io::Result<Caps> {
        let name = wide(printer);
        let codes: Vec<u32> = device_caps(&name, DC_MEDIATYPES, 1);
        let names = media_names(
            &device_caps::<u16>(&name, DC_MEDIATYPENAMES, 64),
            codes.len(),
        );
        let media = codes
            .into_iter()
            .zip(names)
            .filter(|(_, n)| !n.is_empty())
            .collect();
        let res = resolutions(&device_caps::<i32>(&name, DC_ENUMRESOLUTIONS, 2));
        Ok(Caps {
            media,
            resolutions: res,
            current: default_devmode(printer).ok(),
        })
    }

    /// The app's window, if it's in front (the user just clicked in it).
    fn app_window() -> HWND {
        // SAFETY: no arguments; returns a handle or null.
        let w = unsafe { GetForegroundWindow() };
        if w.is_null() {
            return null_mut();
        }
        let mut pid = 0u32;
        // SAFETY: `w` is a window handle; `pid` receives its process id.
        unsafe { GetWindowThreadProcessId(w, &mut pid) };
        // SAFETY: no arguments.
        if pid != unsafe { GetCurrentProcessId() } {
            return null_mut();
        }
        // SAFETY: `w` is a window handle; GA_ROOT gives its top window.
        unsafe { GetAncestor(w, GA_ROOT) }
    }

    /// The driver's own window, modal; `Ok(None)` when canceled.
    pub fn driver_window(printer: &str, start: Option<&DevMode>) -> io::Result<Option<DevMode>> {
        let p = Printer::open(printer)?;
        let size = p.devmode_size()?;
        let input = match start {
            Some(d) => d.clone(),
            None => default_devmode(printer)?,
        };
        let inbuf = aligned(input.bytes(), size);
        let mut out = vec![0u64; size.div_ceil(8)];
        let parent = app_window();
        // SAFETY: `out` holds `size` bytes for the driver's DEVMODEW;
        // `inbuf` holds a whole DEVMODEW (its stated sizes were checked);
        // both are aligned and outlive the call, which is modal.
        let r = unsafe {
            DocumentPropertiesW(
                parent,
                p.h,
                p.name.as_ptr(),
                out.as_mut_ptr().cast::<DEVMODEW>(),
                inbuf.as_ptr().cast::<DEVMODEW>(),
                DM_IN_PROMPT | DM_IN_BUFFER | DM_OUT_BUFFER,
            )
        };
        match r {
            IDOK => to_devmode(&out, size)
                .map(Some)
                .ok_or_else(|| io::Error::other("the driver's DEVMODE doesn't read")),
            IDCANCEL => Ok(None),
            _ => Err(last_error("DocumentPropertiesW")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bare DEVMODEW: dmSize 220, `extra` private bytes.
    fn dm(extra: u16) -> Vec<u8> {
        let mut b = vec![0u8; DEVMODEW_SIZE + extra as usize];
        b[OFF_SIZE..OFF_SIZE + 2].copy_from_slice(&(DEVMODEW_SIZE as u16).to_le_bytes());
        b[OFF_DRIVER_EXTRA..OFF_DRIVER_EXTRA + 2].copy_from_slice(&extra.to_le_bytes());
        b
    }

    #[test]
    fn a_devmode_checks_its_stated_sizes() {
        assert!(DevMode::from_bytes(vec![0; 10]).is_none());
        let mut short = dm(16);
        short.truncate(DEVMODEW_SIZE + 8);
        assert!(DevMode::from_bytes(short).is_none(), "private part cut off");
        let mut long = dm(16);
        long.extend([9; 5]);
        let d = DevMode::from_bytes(long).unwrap();
        assert_eq!(d.bytes().len(), DEVMODEW_SIZE + 16);
    }

    #[test]
    fn paper_type_and_quality_read_and_set() {
        let mut d = DevMode::from_bytes(dm(4)).unwrap();
        assert_eq!(d.media_type(), None, "not in dmFields yet");
        assert_eq!(d.quality(), None);
        assert!(d.set_media_type(259));
        assert!(d.set_quality(720, 720));
        assert_eq!(d.media_type(), Some(259));
        assert_eq!(d.quality(), Some((720, 720)));
        assert_eq!(
            d.fields() & (DM_MEDIATYPE | DM_PRINTQUALITY | DM_YRESOLUTION),
            DM_MEDIATYPE | DM_PRINTQUALITY | DM_YRESOLUTION
        );
        // Round trip through bytes, private part kept.
        let back = DevMode::from_bytes(d.bytes().to_vec()).unwrap();
        assert_eq!(back, d);
        // An old, short DEVMODE (no dmMediaType) refuses it.
        let mut old = dm(0);
        old[OFF_SIZE..OFF_SIZE + 2].copy_from_slice(&156u16.to_le_bytes());
        old.truncate(156);
        let mut o = DevMode::from_bytes(old).unwrap();
        assert!(!o.set_media_type(1));
        assert!(o.set_quality(-4, -4));
    }

    #[test]
    fn aligned_storage_keeps_the_bytes() {
        let v = aligned(&[1, 2, 3, 4, 5, 6, 7, 8, 9], 20);
        assert_eq!(v.len(), 3);
        assert_eq!(v[0], u64::from_le_bytes([1, 2, 3, 4, 5, 6, 7, 8]));
        assert_eq!(v[1], 9);
    }

    #[test]
    fn capability_lists_parse() {
        let mut buf = vec![0u16; 128];
        for (i, u) in "Plain paper".encode_utf16().enumerate() {
            buf[i] = u;
        }
        for (i, u) in "Epson Premium Presentation Matte"
            .encode_utf16()
            .enumerate()
        {
            buf[64 + i] = u;
        }
        assert_eq!(
            media_names(&buf, 2),
            ["Plain paper", "Epson Premium Presentation Matte"]
        );
        assert_eq!(media_names(&buf, 1).len(), 1);
        assert_eq!(
            resolutions(&[360, 360, 720, 720, 720, 720, 0, 0]),
            [(360, 360), (720, 720)]
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn elsewhere_the_driver_calls_say_so() {
        assert!(caps("x").is_err());
        assert!(default_devmode("x").is_err());
        assert!(driver_window("x", None).is_err());
    }

    /// The offsets match windows-sys' DEVMODEW.
    #[cfg(windows)]
    #[test]
    fn offsets_match_devmodew() {
        use std::mem::offset_of;
        use windows_sys::Win32::Graphics::Gdi::DEVMODEW;
        assert_eq!(size_of::<DEVMODEW>(), DEVMODEW_SIZE);
        assert_eq!(offset_of!(DEVMODEW, dmSize), OFF_SIZE);
        assert_eq!(offset_of!(DEVMODEW, dmDriverExtra), OFF_DRIVER_EXTRA);
        assert_eq!(offset_of!(DEVMODEW, dmFields), OFF_FIELDS);
        assert_eq!(offset_of!(DEVMODEW, dmYResolution), OFF_Y_RESOLUTION);
        assert_eq!(offset_of!(DEVMODEW, dmMediaType), OFF_MEDIA_TYPE);
        // dmPrintQuality is the last i16 of the printer half of the union.
        assert_eq!(offset_of!(DEVMODEW, Anonymous1) + 14, OFF_PRINT_QUALITY);
    }

    /// Reads a driver's lists without printing or opening a window
    /// ("Microsoft Print to PDF" is on CI runners; skipped without it).
    #[cfg(windows)]
    #[test]
    fn windows_reads_a_drivers_settings() {
        const PDF: &str = "Microsoft Print to PDF";
        if !crate::print::printers()
            .unwrap_or_default()
            .iter()
            .any(|p| p.name == PDF)
        {
            eprintln!("{PDF} isn't installed: skipped");
            return;
        }
        let c = caps(PDF).expect("caps");
        eprintln!("{c:?}");
        let d = default_devmode(PDF).expect("devmode");
        assert!(d.bytes().len() >= 156);
    }
}
