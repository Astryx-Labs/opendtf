//! The resolution an artwork file says it has: PNG `pHYs`, JPEG JFIF or
//! EXIF density, TIFF X/YResolution. Read from the file's header only.
//!
//! A tag is honored when it is plausible for print art (50..=2400 ppi) and
//! isn't 72 or 96 ppi: those are what screen tools and phones write when
//! nobody chose a resolution, and honoring them would bring a 3000 px photo
//! in at 41.7 in. Non-square pixels use the horizontal value.

use std::io::Read;

/// The lowest and highest tagged resolutions honored, ppi.
pub const PLAUSIBLE: std::ops::RangeInclusive<f32> = 50.0..=2400.0;

/// The file's own resolution in ppi, if it has a usable one.
pub fn file_ppi(path: &std::path::Path) -> Option<f32> {
    let mut head = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(1 << 20)
        .read_to_end(&mut head)
        .ok()?;
    usable(raw_ppi(&head)?)
}

/// `ppi` if it's a resolution chosen for print (see the module docs). A
/// PNG stores pixels per meter, so 360 ppi reads back as 359.994: a value
/// within 0.05 of a whole number is that number.
pub fn usable(ppi: f32) -> Option<f32> {
    let ppi = if (ppi - ppi.round()).abs() < 0.05 {
        ppi.round()
    } else {
        ppi
    };
    let screen = [72.0, 96.0].iter().any(|s: &f32| (ppi - s).abs() < 0.5);
    (ppi.is_finite() && PLAUSIBLE.contains(&ppi) && !screen).then_some(ppi)
}

/// The tagged horizontal resolution of a PNG, JPEG or TIFF, ppi.
pub fn raw_ppi(b: &[u8]) -> Option<f32> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        png(b)
    } else if b.starts_with(&[0xFF, 0xD8]) {
        jpeg(b)
    } else if b.starts_with(b"II*\0") || b.starts_with(b"MM\0*") {
        tiff(b)
    } else {
        None
    }
}

fn be32(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?))
}

fn png(b: &[u8]) -> Option<f32> {
    let mut i = 8;
    while i + 8 <= b.len() {
        let len = be32(b, i)? as usize;
        let kind = b.get(i + 4..i + 8)?;
        if kind == b"pHYs" {
            let x = be32(b, i + 8)?;
            // Unit 1: pixels per meter. 0 (aspect only) says nothing.
            return (*b.get(i + 16)? == 1).then_some(x as f32 * 0.0254);
        }
        if kind == b"IDAT" || kind == b"IEND" {
            return None;
        }
        i = i.checked_add(12 + len)?;
    }
    None
}

fn jpeg(b: &[u8]) -> Option<f32> {
    let mut i = 2;
    let mut exif = None;
    while i + 4 <= b.len() && b[i] == 0xFF {
        let m = b[i + 1];
        // Start of scan: the header is over.
        if m == 0xDA {
            break;
        }
        let len = u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
        let seg = b.get(i + 4..i + 2 + len)?;
        if m == 0xE0 && seg.starts_with(b"JFIF\0") && seg.len() >= 12 {
            let x = u16::from_be_bytes([seg[8], seg[9]]) as f32;
            match seg[7] {
                1 => return Some(x),
                2 => return Some(x * 2.54),
                _ => {}
            }
        }
        if m == 0xE1 && seg.starts_with(b"Exif\0\0") {
            exif = tiff(&seg[6..]);
        }
        i += 2 + len;
    }
    exif
}

fn tiff(b: &[u8]) -> Option<f32> {
    let le = b.starts_with(b"II");
    let u16_at = |i: usize| -> Option<u16> {
        let s: [u8; 2] = b.get(i..i + 2)?.try_into().ok()?;
        Some(if le {
            u16::from_le_bytes(s)
        } else {
            u16::from_be_bytes(s)
        })
    };
    let u32_at = |i: usize| -> Option<u32> {
        let s: [u8; 4] = b.get(i..i + 4)?.try_into().ok()?;
        Some(if le {
            u32::from_le_bytes(s)
        } else {
            u32::from_be_bytes(s)
        })
    };
    let ifd = u32_at(4)? as usize;
    let n = u16_at(ifd)? as usize;
    let (mut x, mut unit) = (None, 2);
    for k in 0..n {
        let e = ifd + 2 + 12 * k;
        match u16_at(e)? {
            0x011A => {
                let off = u32_at(e + 8)? as usize;
                let (num, den) = (u32_at(off)?, u32_at(off + 4)?);
                if den != 0 {
                    x = Some(num as f32 / den as f32);
                }
            }
            0x0128 => unit = u16_at(e + 8)?,
            _ => {}
        }
    }
    match unit {
        2 => x,
        3 => x.map(|v| v * 2.54),
        // 1: no absolute unit.
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_with(phys: Option<(u32, u8)>) -> Vec<u8> {
        let img = image::RgbaImage::new(4, 4);
        let mut out = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        if let Some((ppm, unit)) = phys {
            // pHYs right after IHDR (8 + 25 bytes).
            let mut c = b"pHYs".to_vec();
            c.extend(ppm.to_be_bytes());
            c.extend(ppm.to_be_bytes());
            c.push(unit);
            let crc = crc32(&c);
            let mut chunk = 9u32.to_be_bytes().to_vec();
            chunk.extend(&c);
            chunk.extend(crc.to_be_bytes());
            out.splice(33..33, chunk);
        }
        out
    }

    fn crc32(d: &[u8]) -> u32 {
        let mut c = 0xFFFF_FFFFu32;
        for &b in d {
            c ^= b as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    0xEDB8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
        }
        !c
    }

    #[test]
    fn png_phys_in_pixels_per_meter() {
        // 360 ppi = 14 173 px/m.
        let p = raw_ppi(&png_with(Some((14_173, 1)))).unwrap();
        assert!((p - 360.0).abs() < 0.01, "{p}");
        assert_eq!(raw_ppi(&png_with(Some((14_173, 0)))), None);
        assert_eq!(raw_ppi(&png_with(None)), None);
    }

    #[test]
    fn jpeg_jfif_and_exif_density() {
        let jfif = |unit: u8, d: u16| {
            let mut b = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 16];
            b.extend(b"JFIF\0\x01\x02");
            b.push(unit);
            b.extend(d.to_be_bytes());
            b.extend(d.to_be_bytes());
            b.extend([0, 0, 0xFF, 0xDA]);
            b
        };
        assert_eq!(raw_ppi(&jfif(1, 300)), Some(300.0));
        assert!((raw_ppi(&jfif(2, 118)).unwrap() - 299.72).abs() < 0.01);
        assert_eq!(raw_ppi(&jfif(0, 1)), None);
        // EXIF: XResolution 240/1, unit inch.
        let mut t = b"II*\0\x08\0\0\0".to_vec();
        t.extend(2u16.to_le_bytes());
        t.extend([0x1A, 0x01, 5, 0, 1, 0, 0, 0]);
        t.extend(38u32.to_le_bytes());
        t.extend([0x28, 0x01, 3, 0, 1, 0, 0, 0, 2, 0, 0, 0]);
        t.extend(0u32.to_le_bytes());
        t.extend(240u32.to_le_bytes());
        t.extend(1u32.to_le_bytes());
        let mut b = vec![0xFF, 0xD8, 0xFF, 0xE1];
        b.extend(((t.len() + 8) as u16).to_be_bytes());
        b.extend(b"Exif\0\0");
        b.extend(&t);
        b.extend([0xFF, 0xDA]);
        assert_eq!(raw_ppi(&b), Some(240.0));
        assert_eq!(raw_ppi(&t), Some(240.0), "the same IFD as a TIFF");
    }

    /// The test chart (2880 × 3600 px, 360 ppi) comes in at exactly
    /// 8.00 × 10.00 in; the same pixels without a tag keep 300 ppi
    /// (9.6 in wide, rounded to the millimeter as before).
    #[test]
    fn the_test_chart_imports_at_its_own_size() {
        let dir = std::env::temp_dir().join(format!("opendtf-ppi-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let chart = dir.join("chart.png");
        let mut b = png_with(Some((14_173, 1)));
        // A 2880 × 3600 IHDR (the pixels don't matter to the header read).
        b[16..20].copy_from_slice(&2880u32.to_be_bytes());
        b[20..24].copy_from_slice(&3600u32.to_be_bytes());
        std::fs::write(&chart, &b).unwrap();
        let ppi = file_ppi(&chart).unwrap();
        assert_eq!(ppi, 360.0);
        let w = crate::importer::import_width_mm(2880, Some(ppi));
        let it = crate::Item::new("chart", image::RgbaImage::new(2880, 3600), w);
        assert!(
            (it.w_mm / 25.4 - 8.0).abs() < 0.005,
            "{} in",
            it.w_mm / 25.4
        );
        assert!(
            (it.h_mm() / 25.4 - 10.0).abs() < 0.005,
            "{} in",
            it.h_mm() / 25.4
        );
        // No pHYs: today's size.
        let plain = dir.join("plain.png");
        std::fs::write(&plain, png_with(None)).unwrap();
        assert_eq!(file_ppi(&plain), None);
        assert_eq!(crate::importer::import_width_mm(2880, None), 244.0);
        // A 72 ppi tag (phones, screen tools): today's 300 ppi, not 40 in.
        let screen = dir.join("screen.png");
        std::fs::write(&screen, png_with(Some((2_835, 1)))).unwrap();
        assert_eq!(file_ppi(&screen), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn screen_and_implausible_tags_are_ignored() {
        assert_eq!(usable(360.0), Some(360.0));
        assert_eq!(usable(72.0), None);
        assert_eq!(usable(96.0), None);
        assert_eq!(usable(30.0), None);
        assert_eq!(usable(4800.0), None);
        assert_eq!(usable(50.0), Some(50.0));
    }
}
