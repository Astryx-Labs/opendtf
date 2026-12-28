//! Printing a page image through a Windows printer driver, at 100%.
//!
//! The calls, in order:
//! - `EnumPrintersW` (level 2, for each printer's status) and
//!   `GetDefaultPrinterW` list printers;
//! - `OpenPrinterW` and `DocumentPropertiesW` read the printer's default
//!   `DEVMODEW` (or merge the one saved from the driver's own window,
//!   [`crate::driver`]) and set the paper (a standard `dmPaperSize`, or a custom
//!   `dmPaperWidth`/`dmPaperLength` in 0.1 mm), portrait, `dmScale` 100;
//! - `CreateDCW` makes a device context with that `DEVMODEW`;
//! - `GetDeviceCaps` (`LOGPIXELSX/Y`, `PHYSICALOFFSETX/Y`, `PHYSICALWIDTH/
//!   HEIGHT`, `HORZRES`/`VERTRES`) says where the printable area sits on the
//!   physical page, so each image lands at its position measured from the
//!   paper's corner, at `pixels / dpi` inches, never scaled to fit;
//! - `StartDocW` (its return value is the spooler's job id), `StartPage`,
//!   `StretchDIBits` (24-bit top-down DIB, `COLORONCOLOR`, a band of rows at
//!   a time), `EndPage`, `EndDoc` (or `AbortDoc`), `DeleteDC`.
//!
//! Elsewhere every call fails with "not available".

use std::io;

/// A printer Windows knows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Printer {
    pub name: String,
    pub default: bool,
    /// `PRINTER_INFO_2W.Status` (`PRINTER_STATUS_*` bits; 0 is ready).
    pub status: u32,
    /// `PRINTER_INFO_2W.Attributes` (`PRINTER_ATTRIBUTE_WORK_OFFLINE` is
    /// 0x400).
    pub attributes: u32,
}

/// A paper request: a standard size the drivers know, or a custom one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PaperRequest {
    Letter,
    Legal,
    Tabloid,
    A4,
    A3,
    /// Width and height, inches.
    Custom(f32, f32),
}

/// One page: RGB rows (3 bytes a pixel, no padding) at `dpi`, placed
/// `x_in, y_in` from the paper's top-left corner.
pub struct PageImage<'a> {
    pub rgb: &'a [u8],
    pub width_px: u32,
    pub height_px: u32,
    pub dpi: u32,
    pub x_in: f32,
    pub y_in: f32,
}

/// What the driver gave the job.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Device {
    /// Device pixels per inch.
    pub dpi_x: i32,
    pub dpi_y: i32,
    /// The paper, inches.
    pub paper_in: (f32, f32),
    /// The printable area: offset from the paper's corner and size, inches.
    pub printable_in: (f32, f32, f32, f32),
}

/// Where a page image lands in device pixels (relative to the printable
/// area's corner), or why it can't print at 100%.
pub fn placement(dev: &Device, p: &PageImage<'_>) -> Result<(i32, i32, i32, i32), String> {
    let (ox, oy, pw, ph) = dev.printable_in;
    let w_in = p.width_px as f32 / p.dpi as f32;
    let h_in = p.height_px as f32 / p.dpi as f32;
    // Half a device pixel of slack for rounding.
    let tol = 0.5 / dev.dpi_x.min(dev.dpi_y).max(1) as f32;
    if p.x_in + tol < ox
        || p.y_in + tol < oy
        || p.x_in + w_in > ox + pw + tol
        || p.y_in + h_in > oy + ph + tol
    {
        return Err(format!(
            "the page image ({w_in:.2} × {h_in:.2} in at {:.2}, {:.2}) is outside the area \
             this printer prints ({pw:.2} × {ph:.2} in at {ox:.2}, {oy:.2}); \
             OpenDTF doesn't scale prints, so pick a bigger margin or paper",
            p.x_in, p.y_in
        ));
    }
    let px = |v: f32, d: i32| (v as f64 * d as f64).round() as i32;
    let x = (px(p.x_in, dev.dpi_x) - px(ox, dev.dpi_x)).max(0);
    let y = (px(p.y_in, dev.dpi_y) - px(oy, dev.dpi_y)).max(0);
    Ok((x, y, px(w_in, dev.dpi_x), px(h_in, dev.dpi_y)))
}

/// Paper sizes within this much are the same paper, inches.
pub const PAPER_TOLERANCE_IN: f32 = 0.06;

/// The paper the driver chose matches the one asked for (either way round
/// is not accepted: a turned page would put the image in the wrong place).
pub fn paper_matches(dev: &Device, want: (f32, f32)) -> bool {
    (dev.paper_in.0 - want.0).abs() <= PAPER_TOLERANCE_IN
        && (dev.paper_in.1 - want.1).abs() <= PAPER_TOLERANCE_IN
}

/// `rows` RGB rows as a top-down 24-bit DIB (BGR, rows padded to 4 bytes).
pub fn dib_rows(rgb: &[u8], width: u32) -> Vec<u8> {
    let w = width as usize;
    let stride = (w * 3).div_ceil(4) * 4;
    let rows = rgb.len() / (w * 3).max(1);
    let mut out = vec![0u8; stride * rows];
    for (src, dst) in rgb.chunks_exact(w * 3).zip(out.chunks_exact_mut(stride)) {
        for (s, d) in src
            .as_chunks::<3>()
            .0
            .iter()
            .zip(dst.as_chunks_mut::<3>().0)
        {
            d[0] = s[2];
            d[1] = s[1];
            d[2] = s[0];
        }
    }
    out
}

impl PaperRequest {
    pub fn size_in(self) -> (f32, f32) {
        match self {
            PaperRequest::Letter => (8.5, 11.0),
            PaperRequest::Legal => (8.5, 14.0),
            PaperRequest::Tabloid => (11.0, 17.0),
            PaperRequest::A4 => (210.0 / 25.4, 297.0 / 25.4),
            PaperRequest::A3 => (297.0 / 25.4, 420.0 / 25.4),
            PaperRequest::Custom(w, h) => (w, h),
        }
    }
}

#[cfg(windows)]
pub use imp::{Doc, printers};

#[cfg(not(windows))]
pub fn printers() -> io::Result<Vec<Printer>> {
    Err(not_here())
}

#[cfg(not(windows))]
fn not_here() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "printing through a Windows driver is only available on Windows",
    )
}

/// A print job in progress (Windows). Elsewhere it can't be started.
#[cfg(not(windows))]
pub struct Doc {
    _private: (),
}

#[cfg(not(windows))]
impl Doc {
    pub fn start(
        _printer: &str,
        _doc_name: &str,
        _paper: PaperRequest,
        _output: Option<&std::path::Path>,
    ) -> io::Result<Doc> {
        Err(not_here())
    }
    pub fn start_with(
        _printer: &str,
        _doc_name: &str,
        _paper: PaperRequest,
        _output: Option<&std::path::Path>,
        _base: Option<&crate::driver::DevMode>,
    ) -> io::Result<Doc> {
        Err(not_here())
    }
    pub fn device(&self) -> Device {
        unreachable!("a Doc can't exist here")
    }
    pub fn job_id(&self) -> i32 {
        0
    }
    pub fn page(&mut self, _p: &PageImage<'_>) -> io::Result<()> {
        Err(not_here())
    }
    pub fn finish(self) -> io::Result<i32> {
        Err(not_here())
    }
}

/// Print `pages` on `printer` at 100%; returns the spooler's job id.
/// `output` makes the driver write into that file instead (for "Microsoft
/// Print to PDF" and tests).
pub fn print_pages(
    printer: &str,
    doc_name: &str,
    paper: PaperRequest,
    pages: &[PageImage<'_>],
    output: Option<&std::path::Path>,
) -> io::Result<i32> {
    let mut doc = Doc::start(printer, doc_name, paper, output)?;
    for p in pages {
        doc.page(p)?;
    }
    doc.finish()
}

#[cfg(windows)]
mod imp {
    use std::io;
    use std::path::Path;
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, COLORONCOLOR, CreateDCW, DEVMODEW, DIB_RGB_COLORS,
        DM_IN_BUFFER, DM_ORIENTATION, DM_OUT_BUFFER, DM_PAPERLENGTH, DM_PAPERSIZE, DM_PAPERWIDTH,
        DM_SCALE, DMORIENT_PORTRAIT, DMPAPER_A3, DMPAPER_A4, DMPAPER_LEGAL, DMPAPER_LETTER,
        DMPAPER_TABLOID, DeleteDC, GDI_ERROR, GetDeviceCaps, HDC, HORZRES, LOGPIXELSX, LOGPIXELSY,
        PHYSICALHEIGHT, PHYSICALOFFSETX, PHYSICALOFFSETY, PHYSICALWIDTH, SRCCOPY,
        SetStretchBltMode, StretchDIBits, VERTRES,
    };
    use windows_sys::Win32::Graphics::Printing::{
        ClosePrinter, DocumentPropertiesW, EnumPrintersW, GetDefaultPrinterW, OpenPrinterW,
        PRINTER_ENUM_CONNECTIONS, PRINTER_ENUM_LOCAL, PRINTER_HANDLE, PRINTER_INFO_2W,
    };
    use windows_sys::Win32::Storage::Xps::{
        AbortDoc, DOCINFOW, EndDoc, EndPage, StartDocW, StartPage,
    };

    use super::{Device, PageImage, PaperRequest, Printer, dib_rows, paper_matches, placement};
    use crate::driver::DevMode;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// A NUL-terminated wide string from Windows.
    fn from_wide(p: *const u16) -> String {
        if p.is_null() {
            return String::new();
        }
        let mut n = 0;
        // SAFETY: Windows hands back NUL-terminated strings; we read up to
        // the NUL and no further.
        while unsafe { *p.add(n) } != 0 {
            n += 1;
        }
        // SAFETY: the `n` units before the NUL were just read.
        String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, n) })
    }

    fn last_error(what: &str) -> io::Error {
        let e = io::Error::last_os_error();
        io::Error::new(e.kind(), format!("{what}: {e}"))
    }

    fn default_printer() -> Option<String> {
        let mut n = 0u32;
        // SAFETY: a null buffer asks for the needed length in `n`.
        unsafe { GetDefaultPrinterW(null_mut(), &mut n) };
        if n == 0 {
            return None;
        }
        let mut buf = vec![0u16; n as usize];
        // SAFETY: `buf` holds `n` units, as `n` says.
        let ok = unsafe { GetDefaultPrinterW(buf.as_mut_ptr(), &mut n) };
        (ok != 0).then(|| from_wide(buf.as_ptr()))
    }

    /// The printers on this computer and those it's connected to.
    pub fn printers() -> io::Result<Vec<Printer>> {
        let flags = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;
        let (mut need, mut count) = (0u32, 0u32);
        // SAFETY: a null buffer of size 0 asks for the size needed.
        unsafe { EnumPrintersW(flags, null(), 2, null_mut(), 0, &mut need, &mut count) };
        if need == 0 {
            return Ok(Vec::new());
        }
        // u64 storage keeps the PRINTER_INFO_2W records aligned.
        let mut buf = vec![0u64; (need as usize).div_ceil(8)];
        // SAFETY: `buf` has at least `need` bytes.
        let ok = unsafe {
            EnumPrintersW(
                flags,
                null(),
                2,
                buf.as_mut_ptr().cast(),
                need,
                &mut need,
                &mut count,
            )
        };
        if ok == 0 {
            return Err(last_error("EnumPrintersW"));
        }
        // SAFETY: Windows wrote `count` PRINTER_INFO_2W records at the start
        // of `buf`, which outlives this slice.
        let recs = unsafe {
            std::slice::from_raw_parts(buf.as_ptr().cast::<PRINTER_INFO_2W>(), count as usize)
        };
        let def = default_printer();
        Ok(recs
            .iter()
            .map(|r| {
                let name = from_wide(r.pPrinterName);
                Printer {
                    default: def.as_deref() == Some(name.as_str()),
                    name,
                    status: r.Status,
                    attributes: r.Attributes,
                }
            })
            .collect())
    }

    /// The printer's default DEVMODEW (or `base`, merged by the driver)
    /// with the paper, portrait and 100% set, merged by the driver. `None`
    /// if the driver gives none (then the job uses the printer's own
    /// setting and the paper is checked).
    fn devmode(printer: &[u16], paper: PaperRequest, base: Option<&DevMode>) -> Option<Vec<u64>> {
        let mut h = PRINTER_HANDLE { Value: null_mut() };
        // SAFETY: `printer` is NUL-terminated; `h` receives the handle.
        if unsafe { OpenPrinterW(printer.as_ptr(), &mut h, null()) } == 0 {
            return None;
        }
        let res = (|| {
            // SAFETY: a zero mode asks for the DEVMODEW's size in bytes.
            let size = unsafe {
                DocumentPropertiesW(null_mut(), h, printer.as_ptr(), null_mut(), null(), 0)
            };
            if size <= 0 {
                return None;
            }
            let mut buf = vec![0u64; (size as usize).div_ceil(8)];
            let dm = buf.as_mut_ptr().cast::<DEVMODEW>();
            // The saved settings, in aligned storage at least the driver's
            // size (DocumentPropertiesW reads the sizes the record states).
            let saved = base.map(|b| crate::driver::aligned(b.bytes(), size as usize));
            let merged = saved.as_ref().is_some_and(|v| {
                // SAFETY: `buf` holds `size` bytes, aligned for DEVMODEW;
                // `v` holds a whole DEVMODEW whose stated sizes were checked
                // (DevMode::from_bytes), aligned too.
                let r = unsafe {
                    DocumentPropertiesW(
                        null_mut(),
                        h,
                        printer.as_ptr(),
                        dm,
                        v.as_ptr().cast::<DEVMODEW>(),
                        DM_IN_BUFFER | DM_OUT_BUFFER,
                    )
                };
                r >= 0
            });
            if !merged {
                // SAFETY: `buf` holds `size` bytes, aligned for DEVMODEW.
                let r = unsafe {
                    DocumentPropertiesW(null_mut(), h, printer.as_ptr(), dm, null(), DM_OUT_BUFFER)
                };
                if r < 0 {
                    return None;
                }
            }
            let (code, w, l) = match paper {
                PaperRequest::Letter => (DMPAPER_LETTER, 0, 0),
                PaperRequest::Legal => (DMPAPER_LEGAL, 0, 0),
                PaperRequest::Tabloid => (DMPAPER_TABLOID, 0, 0),
                PaperRequest::A4 => (DMPAPER_A4, 0, 0),
                PaperRequest::A3 => (DMPAPER_A3, 0, 0),
                // 0.1 mm units.
                PaperRequest::Custom(w, h) => {
                    (0, (w * 254.0).round() as i16, (h * 254.0).round() as i16)
                }
            };
            // SAFETY: `dm` points at the DEVMODEW Windows just filled in
            // `buf`; these are plain field writes.
            unsafe {
                let f = &mut (*dm).Anonymous1.Anonymous1;
                f.dmOrientation = DMORIENT_PORTRAIT as i16;
                f.dmScale = 100;
                (*dm).dmFields |= DM_ORIENTATION | DM_SCALE | DM_PAPERSIZE;
                f.dmPaperSize = code as i16;
                if code == 0 {
                    f.dmPaperWidth = w;
                    f.dmPaperLength = l;
                    (*dm).dmFields |= DM_PAPERWIDTH | DM_PAPERLENGTH;
                }
            }
            // SAFETY: in and out are the same valid buffer, as allowed.
            let r = unsafe {
                DocumentPropertiesW(
                    null_mut(),
                    h,
                    printer.as_ptr(),
                    dm,
                    dm,
                    DM_IN_BUFFER | DM_OUT_BUFFER,
                )
            };
            (r >= 0).then_some(buf)
        })();
        // SAFETY: `h` was opened above.
        unsafe { ClosePrinter(h) };
        res
    }

    fn caps(dc: HDC, i: u32) -> i32 {
        // SAFETY: a live DC and a capability index.
        unsafe { GetDeviceCaps(dc, i as i32) }
    }

    /// A print job in progress; dropped unfinished, it's aborted.
    pub struct Doc {
        dc: HDC,
        dev: Device,
        job: i32,
        done: bool,
    }

    impl Doc {
        pub fn start(
            printer: &str,
            doc_name: &str,
            paper: PaperRequest,
            output: Option<&Path>,
        ) -> io::Result<Doc> {
            Self::start_with(printer, doc_name, paper, output, None)
        }

        /// [`Doc::start`] with the driver settings saved from its own
        /// window (`base`); the paper, portrait and 100% still win.
        pub fn start_with(
            printer: &str,
            doc_name: &str,
            paper: PaperRequest,
            output: Option<&Path>,
            base: Option<&DevMode>,
        ) -> io::Result<Doc> {
            let name = wide(printer);
            let dm = devmode(&name, paper, base);
            let dmp = dm
                .as_ref()
                .map_or(null(), |b| b.as_ptr().cast::<DEVMODEW>());
            // SAFETY: `name` is NUL-terminated; `dmp` is null or the
            // driver's DEVMODEW, alive until after the call.
            let dc = unsafe { CreateDCW(null(), name.as_ptr(), null(), dmp) };
            if dc.is_null() {
                return Err(last_error(&format!("CreateDCW({printer})")));
            }
            let dpi_x = caps(dc, LOGPIXELSX).max(1);
            let dpi_y = caps(dc, LOGPIXELSY).max(1);
            let inch = |v: i32, d: i32| v as f32 / d as f32;
            let dev = Device {
                dpi_x,
                dpi_y,
                paper_in: (
                    inch(caps(dc, PHYSICALWIDTH), dpi_x),
                    inch(caps(dc, PHYSICALHEIGHT), dpi_y),
                ),
                printable_in: (
                    inch(caps(dc, PHYSICALOFFSETX), dpi_x),
                    inch(caps(dc, PHYSICALOFFSETY), dpi_y),
                    inch(caps(dc, HORZRES), dpi_x),
                    inch(caps(dc, VERTRES), dpi_y),
                ),
            };
            // `done` until StartDocW succeeds: nothing to abort before it.
            let mut doc = Doc {
                dc,
                dev,
                job: 0,
                done: true,
            };
            let want = paper.size_in();
            if !paper_matches(&dev, want) {
                return Err(io::Error::other(format!(
                    "{printer} is set to {:.2} × {:.2} in paper and the job is {:.2} × {:.2} in: \
                     set the paper in the printer's settings",
                    dev.paper_in.0, dev.paper_in.1, want.0, want.1
                )));
            }
            let title = wide(doc_name);
            let out = output.map(|p| wide(&p.display().to_string()));
            let info = DOCINFOW {
                cbSize: size_of::<DOCINFOW>() as i32,
                lpszDocName: title.as_ptr(),
                lpszOutput: out.as_ref().map_or(null(), |o| o.as_ptr()),
                lpszDatatype: null(),
                fwType: 0,
            };
            // SAFETY: `info` and the strings it points at live past the call.
            let job = unsafe { StartDocW(dc, &info) };
            if job <= 0 {
                return Err(last_error("StartDocW"));
            }
            doc.job = job;
            doc.done = false;
            Ok(doc)
        }

        pub fn device(&self) -> Device {
            self.dev
        }

        /// The spooler's job id.
        pub fn job_id(&self) -> i32 {
            self.job
        }

        /// Print one page, at 100%.
        pub fn page(&mut self, p: &PageImage<'_>) -> io::Result<()> {
            let (w, h) = (p.width_px as usize, p.height_px as usize);
            if w == 0 || h == 0 || p.rgb.len() != w * h * 3 || p.dpi == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "the page image's size doesn't match its pixels",
                ));
            }
            let (x, y, dw, dh) = placement(&self.dev, p).map_err(io::Error::other)?;
            // SAFETY: a live DC with a started document.
            if unsafe { StartPage(self.dc) } <= 0 {
                return Err(last_error("StartPage"));
            }
            // SAFETY: a live DC; COLORONCOLOR drops rows/columns cleanly
            // when the device resolution differs from the image's.
            unsafe { SetStretchBltMode(self.dc, COLORONCOLOR) };
            // Bands of rows keep the DIB copy small; band edges are placed
            // by rounding the same scale, so they meet without gaps.
            const BAND: usize = 256;
            let mut r0 = 0;
            while r0 < h {
                let r1 = (r0 + BAND).min(h);
                let y0 = (r0 as f64 * dh as f64 / h as f64).round() as i32;
                let y1 = (r1 as f64 * dh as f64 / h as f64).round() as i32;
                let bits = dib_rows(&p.rgb[r0 * w * 3..r1 * w * 3], p.width_px);
                let bmi = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: w as i32,
                        // Negative: top-down rows.
                        biHeight: -((r1 - r0) as i32),
                        biPlanes: 1,
                        biBitCount: 24,
                        biCompression: BI_RGB,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                // SAFETY: `bits` holds (r1 − r0) padded 24-bit rows of `w`
                // pixels, as `bmi` describes; both outlive the call.
                let n = unsafe {
                    StretchDIBits(
                        self.dc,
                        x,
                        y + y0,
                        dw,
                        y1 - y0,
                        0,
                        0,
                        w as i32,
                        (r1 - r0) as i32,
                        bits.as_ptr().cast(),
                        &bmi,
                        DIB_RGB_COLORS,
                        SRCCOPY,
                    )
                };
                if n == 0 || n == GDI_ERROR {
                    return Err(last_error("StretchDIBits"));
                }
                r0 = r1;
            }
            // SAFETY: a live DC with a started page.
            if unsafe { EndPage(self.dc) } <= 0 {
                return Err(last_error("EndPage"));
            }
            Ok(())
        }

        /// End the document; returns the job id.
        pub fn finish(mut self) -> io::Result<i32> {
            self.done = true;
            // SAFETY: a live DC with a started document.
            if unsafe { EndDoc(self.dc) } <= 0 {
                return Err(last_error("EndDoc"));
            }
            Ok(self.job)
        }
    }

    impl Drop for Doc {
        fn drop(&mut self) {
            if !self.done {
                // SAFETY: a live DC with a started document.
                unsafe { AbortDoc(self.dc) };
            }
            // SAFETY: the DC was made by CreateDCW and is deleted once.
            unsafe { DeleteDC(self.dc) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev() -> Device {
        // A 600 dpi Letter driver with a 1/8 in printable border.
        Device {
            dpi_x: 600,
            dpi_y: 600,
            paper_in: (8.5, 11.0),
            printable_in: (0.125, 0.125, 8.25, 10.75),
        }
    }

    fn img(rgb: &[u8], w: u32, h: u32, x: f32, y: f32) -> PageImage<'_> {
        PageImage {
            rgb,
            width_px: w,
            height_px: h,
            dpi: 300,
            x_in: x,
            y_in: y,
        }
    }

    #[test]
    fn a_page_lands_at_physical_size_from_the_paper_corner() {
        let px = vec![0u8; 300 * 300 * 3];
        // 1 in square, 1 in from the corner: 0.875 in into the printable area.
        let (x, y, w, h) = placement(&dev(), &img(&px, 300, 300, 1.0, 1.0)).unwrap();
        assert_eq!((x, y, w, h), (525, 525, 600, 600));
    }

    #[test]
    fn outside_the_printable_area_is_refused_not_scaled() {
        let px = vec![0u8; 3];
        // At 0.12 in, inside the driver's 0.125 in border.
        assert!(placement(&dev(), &img(&px, 1, 1, 0.12, 1.0)).is_err());
        // 8.26 in wide doesn't fit an 8.25 in printable width.
        let e = placement(&dev(), &img(&px, 2478, 1, 0.125, 1.0)).unwrap_err();
        assert!(e.contains("doesn't scale"), "{e}");
    }

    #[test]
    fn paper_must_match_upright() {
        assert!(paper_matches(&dev(), (8.5, 11.0)));
        assert!(!paper_matches(&dev(), (11.0, 8.5)));
        assert!(!paper_matches(&dev(), (210.0 / 25.4, 297.0 / 25.4)));
    }

    #[test]
    fn dib_rows_are_bgr_and_padded() {
        let rgb = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
        // Two rows of two pixels: 6 bytes, padded to 8.
        let d = dib_rows(&rgb, 2);
        assert_eq!(d, vec![3, 2, 1, 6, 5, 4, 0, 0, 9, 8, 7, 12, 11, 10, 0, 0]);
    }

    #[cfg(not(windows))]
    #[test]
    fn elsewhere_printing_says_it_isnt_here() {
        assert!(printers().is_err());
        assert!(print_pages("x", "y", PaperRequest::Letter, &[], None).is_err());
    }

    /// Lists printers without printing (CI runners have "Microsoft Print to
    /// PDF").
    #[cfg(windows)]
    #[test]
    fn windows_lists_printers() {
        let p = printers().expect("EnumPrintersW");
        eprintln!("{p:?}");
        assert!(p.iter().all(|q| !q.name.is_empty()));
    }

    /// End to end without paper: one page to "Microsoft Print to PDF",
    /// written into a file (DOCINFOW.lpszOutput). Skipped if that printer
    /// isn't installed.
    #[cfg(windows)]
    #[test]
    fn windows_prints_a_page_into_a_pdf_file() {
        const PDF: &str = "Microsoft Print to PDF";
        if !printers().unwrap_or_default().iter().any(|p| p.name == PDF) {
            eprintln!("{PDF} isn't installed: skipped");
            return;
        }
        let out =
            std::env::temp_dir().join(format!("opendtf-win-print-{}.pdf", std::process::id()));
        let _ = std::fs::remove_file(&out);
        let px = vec![0u8; 300 * 300 * 3];
        let page = img(&px, 300, 300, 1.0, 1.0);
        let job = print_pages(
            PDF,
            "OpenDTF test",
            PaperRequest::Letter,
            &[page],
            Some(&out),
        )
        .expect("print");
        assert!(job > 0);
        // The spooler writes the file shortly after EndDoc.
        let mut ok = false;
        for _ in 0..100 {
            if std::fs::metadata(&out).is_ok_and(|m| m.len() > 0) {
                ok = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let _ = std::fs::remove_file(&out);
        assert!(ok, "no PDF at {}", out.display());
    }
}
