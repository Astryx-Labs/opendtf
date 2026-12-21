//! Parallel helpers for the RIP: row bands over scoped threads, and the
//! machine's thread count and physical memory.
//!
//! Every parallel step here splits work whose result per pixel (or per row)
//! doesn't depend on any other: the output is byte-identical to the
//! sequential code, whatever the thread count.

use std::thread;

use image::RgbaImage;

use crate::Plane;
use crate::separation::Cmyk;

/// Worker threads to use: the machine's available parallelism.
pub fn threads() -> usize {
    thread::available_parallelism().map_or(1, |n| n.get())
}

/// Rows per band to split `rows` rows over [`threads`] workers.
pub(crate) fn band_rows(rows: usize) -> usize {
    rows.div_ceil(threads()).max(1)
}

/// Run `f(first_row, out_rows)` over bands of `out` (`row_len` items per
/// row), one scoped thread per band.
pub(crate) fn rows_mut<T: Send>(out: &mut [T], row_len: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    if row_len == 0 || out.is_empty() {
        return;
    }
    let band = band_rows(out.len() / row_len);
    if band * row_len >= out.len() {
        f(0, out);
        return;
    }
    let f = &f;
    thread::scope(|s| {
        for (i, chunk) in out.chunks_mut(band * row_len).enumerate() {
            s.spawn(move || f(i * band, chunk));
        }
    });
}

/// A separation over rows: RGBA pixels in, the matching K C M Y bytes out.
pub(crate) trait SeparateRows: Fn(&[u8], [&mut [u8]; 4]) + Sync {}
impl<F: Fn(&[u8], [&mut [u8]; 4]) + Sync> SeparateRows for F {}

/// Separate RGBA rows `raw` (`w` pixels wide) into the matching rows of
/// `out` (K C M Y) by row bands: `f(src_rgba, [k, c, m, y])` gets matching
/// rows of the image and of each plane.
pub(crate) fn cmyk_bands(
    raw: &[u8],
    w: usize,
    out: [&mut [u8]; 4],
    f: impl Fn(&[u8], [&mut [u8]; 4]) + Sync,
) {
    if w == 0 || raw.is_empty() {
        return;
    }
    let band = band_rows(raw.len() / (w * 4)) * w;
    let f = &f;
    let [k, c, m, y] = out;
    thread::scope(|s| {
        let k = k.chunks_mut(band);
        let c = c.chunks_mut(band);
        let m = m.chunks_mut(band);
        let y = y.chunks_mut(band);
        for ((((src, k), c), m), y) in raw.chunks(band * 4).zip(k).zip(c).zip(m).zip(y) {
            s.spawn(move || f(src, [k, c, m, y]));
        }
    });
}

/// [`cmyk_bands`] over a whole image into new planes.
pub(crate) fn separate(img: &RgbaImage, f: impl Fn(&[u8], [&mut [u8]; 4]) + Sync) -> Cmyk {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let mut out = Cmyk {
        c: Plane::new(w, h),
        m: Plane::new(w, h),
        y: Plane::new(w, h),
        k: Plane::new(w, h),
    };
    let planes = [
        &mut out.k.data[..],
        &mut out.c.data[..],
        &mut out.m.data[..],
        &mut out.y.data[..],
    ];
    cmyk_bands(img.as_raw(), w, planes, f);
    out
}

/// Total physical memory in bytes, if the OS reports it.
pub fn physical_memory() -> Option<u64> {
    imp::physical_memory()
}

#[cfg(target_os = "linux")]
mod imp {
    pub fn physical_memory() -> Option<u64> {
        let info = std::fs::read_to_string("/proc/meminfo").ok()?;
        let line = info.lines().find(|l| l.starts_with("MemTotal:"))?;
        let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
        Some(kb * 1024)
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::{c_char, c_int, c_void};

    unsafe extern "C" {
        fn sysctlbyname(
            name: *const c_char,
            oldp: *mut c_void,
            oldlenp: *mut usize,
            newp: *mut c_void,
            newlen: usize,
        ) -> c_int;
    }

    pub fn physical_memory() -> Option<u64> {
        let mut v = 0u64;
        let mut len = size_of::<u64>();
        // SAFETY: `hw.memsize` is a 64-bit integer; `v` and `len` describe a
        // valid, writable 8-byte buffer, and no new value is set.
        let r = unsafe {
            sysctlbyname(
                c"hw.memsize".as_ptr(),
                (&raw mut v).cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        (r == 0 && len == size_of::<u64>() && v > 0).then_some(v)
    }
}

#[cfg(windows)]
mod imp {
    #[repr(C)]
    struct MemoryStatusEx {
        length: u32,
        memory_load: u32,
        total_phys: u64,
        avail_phys: u64,
        total_page_file: u64,
        avail_page_file: u64,
        total_virtual: u64,
        avail_virtual: u64,
        avail_extended_virtual: u64,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalMemoryStatusEx(buffer: *mut MemoryStatusEx) -> i32;
    }

    pub fn physical_memory() -> Option<u64> {
        let mut s = MemoryStatusEx {
            length: size_of::<MemoryStatusEx>() as u32,
            memory_load: 0,
            total_phys: 0,
            avail_phys: 0,
            total_page_file: 0,
            avail_page_file: 0,
            total_virtual: 0,
            avail_virtual: 0,
            avail_extended_virtual: 0,
        };
        // SAFETY: `s` is a MEMORYSTATUSEX with its length set, as the API
        // requires; it is only written during the call.
        let ok = unsafe { GlobalMemoryStatusEx(&mut s) };
        (ok != 0 && s.total_phys > 0).then_some(s.total_phys)
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod imp {
    pub fn physical_memory() -> Option<u64> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bands_cover_every_row_once() {
        for rows in [1usize, 2, 3, 7, 64, 1001] {
            let mut v = vec![0u32; rows * 3];
            rows_mut(&mut v, 3, |y0, chunk| {
                for (i, r) in chunk.chunks_mut(3).enumerate() {
                    r.iter_mut().for_each(|x| *x += (y0 + i) as u32 + 1);
                }
            });
            let want: Vec<u32> = (0..rows).flat_map(|y| [y as u32 + 1; 3]).collect();
            assert_eq!(v, want);
        }
    }

    #[test]
    fn reports_physical_memory() {
        if cfg!(any(target_os = "linux", target_os = "macos", windows)) {
            let m = physical_memory().expect("physical memory");
            assert!(m >= 256 << 20, "{m}");
        }
        assert!(threads() >= 1);
    }
}
