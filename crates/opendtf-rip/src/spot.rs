//! Spot white channels in TIFF artwork.
//!
//! The vendor's "Spot color (TIFF RGB)" white mode takes the white layer from
//! a spot channel named "W1" or "White" in an RGB TIFF. A TIFF stores such a
//! channel as an extra sample after R, G, B (and the transparency, if any),
//! and names it in one of two places:
//!
//! - **InkNames** (tag 333): NUL-separated names, one per sample (or one per
//!   extra sample).
//! - **Photoshop image resources** (tag 34377, "8BIM" blocks): resource 1045
//!   (Unicode) or 1006 (Pascal) names the user channels in order (the
//!   transparency isn't one of them); resource 1077 / 1007 ("DisplayInfo")
//!   says which are spot channels.
//!
//! The `image` crate decodes RGB(A) and drops further samples, so this reads
//! the whole pixel data with the `tiff` crate and the two name tags with a
//! small IFD walk of its own (the `tiff` crate cuts ASCII values at the first
//! NUL, which is exactly the InkNames separator).
//!
//! Polarity: the plane is returned as white amount (255 = full white).
//! Photoshop shows and stores spot channels as ink = dark, so a channel that
//! Photoshop marks as a spot channel is inverted; InkNames samples follow
//! the TIFF "separated" convention (255 = full ink) and are taken as is.

use std::io::Cursor;
use std::path::Path;

use image::{GrayImage, RgbaImage};
use tiff::decoder::{Decoder, DecodingResult, Limits};
use tiff::tags::Tag;

/// A spot white channel found in the artwork.
#[derive(Debug, Clone)]
pub struct SpotWhite {
    /// The channel's name as stored ("W1", "White", …).
    pub name: String,
    /// White amount, 0 = none, 255 = full white; same size as the artwork.
    pub plane: GrayImage,
}

/// A TIFF decoded with its spot white channel.
#[derive(Debug, Clone)]
pub struct TiffArt {
    pub rgba: RgbaImage,
    pub white: SpotWhite,
}

/// Whether a channel name means spot white ("W1" or "White", any case).
pub fn is_white_name(name: &str) -> bool {
    let n = name.trim().trim_matches(char::from(0)).trim();
    n.eq_ignore_ascii_case("w1") || n.eq_ignore_ascii_case("white")
}

/// Open `path` as a TIFF with a spot white channel. `None` when it isn't a
/// TIFF, can't be read here, or has no channel named "W1" / "White".
pub fn open_spot_white(path: &Path) -> Option<TiffArt> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if ext != "tif" && ext != "tiff" {
        return None;
    }
    read_tiff(&std::fs::read(path).ok()?).ok().flatten()
}

/// Decode an RGB TIFF and pull out its spot white channel. `Ok(None)` when
/// the file has no channel named "W1" / "White".
pub fn read_tiff(bytes: &[u8]) -> Result<Option<TiffArt>, String> {
    let tags = RawTags::read(bytes).ok_or("not a TIFF")?;
    let mut dec = Decoder::new(Cursor::new(bytes))
        .map_err(|e| e.to_string())?
        .with_limits(Limits::unlimited());
    let err = |e: tiff::TiffError| e.to_string();
    let photometric: u16 = dec
        .get_tag_unsigned(Tag::PhotometricInterpretation)
        .map_err(err)?;
    if photometric != 2 {
        return Err("only RGB TIFFs carry a spot white channel here".into());
    }
    let samples: usize = dec
        .find_tag_unsigned::<u16>(Tag::SamplesPerPixel)
        .map_err(err)?
        .unwrap_or(1) as usize;
    if samples <= 3 {
        return Ok(None);
    }
    let planar: u16 = dec
        .find_tag_unsigned(Tag::PlanarConfiguration)
        .map_err(err)?
        .unwrap_or(1);
    if planar != 1 {
        return Err("planar TIFFs aren't supported for spot channels".into());
    }
    let extra: Vec<u16> = dec
        .find_tag_unsigned_vec(Tag::ExtraSamples)
        .map_err(err)?
        .unwrap_or_default();
    let n_extra = samples - 3;
    let kind = |i: usize| extra.get(i).copied().unwrap_or(0);
    // A leading associated (1) or unassociated (2) alpha is the transparency.
    let alpha = matches!(kind(0), 1 | 2).then_some(3usize);
    let premultiplied = kind(0) == 1;

    // Name every extra sample (index into the pixel's samples).
    let mut names: Vec<Option<String>> = vec![None; samples];
    let mut spot_kind: Vec<bool> = vec![false; samples];
    if let Some(ink) = tags.get(333) {
        let mut list: Vec<String> = ink
            .split(|&b| b == 0)
            .map(|s| String::from_utf8_lossy(s).into_owned())
            .collect();
        while list.last().is_some_and(|s| s.is_empty()) {
            list.pop();
        }
        if list.len() == samples {
            for (i, n) in list.into_iter().enumerate() {
                names[i] = Some(n);
            }
        } else if list.len() == n_extra {
            for (i, n) in list.into_iter().enumerate() {
                names[3 + i] = Some(n);
            }
        }
    }
    if let Some(ps) = tags.get(34377) {
        let res = photoshop_resources(ps);
        let user: Vec<usize> = (3..samples).filter(|&s| Some(s) != alpha).collect();
        let ps_names = res
            .iter()
            .find(|(id, _)| *id == 1045)
            .map(|(_, d)| unicode_names(d))
            .or_else(|| {
                res.iter()
                    .find(|(id, _)| *id == 1006)
                    .map(|(_, d)| pascal_names(d))
            })
            .unwrap_or_default();
        for (s, n) in user.iter().zip(ps_names) {
            names[*s].get_or_insert(n);
        }
        if let Some(kinds) = res
            .iter()
            .find(|(id, _)| *id == 1077)
            .map(|(_, d)| display_kinds(d.get(4..).unwrap_or(&[]), 13))
            .or_else(|| {
                res.iter()
                    .find(|(id, _)| *id == 1007)
                    .map(|(_, d)| display_kinds(d, 14))
            })
        {
            for (s, k) in user.iter().zip(kinds) {
                spot_kind[*s] = k == 2;
            }
        }
    }
    let Some(spot) =
        (3..samples).find(|&s| Some(s) != alpha && names[s].as_deref().is_some_and(is_white_name))
    else {
        return Ok(None);
    };

    let (w, h) = dec.dimensions().map_err(err)?;
    // The `tiff` crate reads only R G B (A) of an RGB image. Relabeled as
    // gray ("BlackIsZero") it hands over every sample per pixel, still
    // decompressed and un-predicted, so decode a copy patched that way.
    let mut patched = bytes.to_vec();
    tags.set_short(&mut patched, 262, 1)
        .ok_or("TIFF has no photometric tag")?;
    let mut dec = Decoder::new(Cursor::new(patched.as_slice()))
        .map_err(err)?
        .with_limits(Limits::unlimited());
    let data: Vec<u8> = match dec.read_image().map_err(err)? {
        DecodingResult::U8(v) => v,
        DecodingResult::U16(v) => v.into_iter().map(|x| (x >> 8) as u8).collect(),
        _ => return Err("unsupported TIFF sample format".into()),
    };
    let px = w as usize * h as usize;
    if data.len() < px * samples {
        return Err("TIFF pixel data is short".into());
    }
    let mut rgba = RgbaImage::new(w, h);
    let mut plane = GrayImage::new(w, h);
    let invert = spot_kind[spot];
    for (i, (o, g)) in rgba.pixels_mut().zip(plane.pixels_mut()).enumerate() {
        let p = &data[i * samples..(i + 1) * samples];
        let a = alpha.map_or(255, |ai| p[ai]);
        let un = |c: u8| {
            if premultiplied && a > 0 && a < 255 {
                ((c as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8
            } else {
                c
            }
        };
        o.0 = [un(p[0]), un(p[1]), un(p[2]), a];
        g.0 = [if invert { 255 - p[spot] } else { p[spot] }];
    }
    Ok(Some(TiffArt {
        rgba,
        white: SpotWhite {
            name: names[spot].clone().unwrap_or_default(),
            plane,
        },
    }))
}

/// The first IFD's tags as raw value bytes (enough for InkNames and the
/// Photoshop resources, which the `tiff` crate doesn't hand over whole).
struct RawTags {
    le: bool,
    /// (tag, offset of its 12-byte IFD entry, value bytes)
    tags: Vec<(u16, usize, Vec<u8>)>,
}

impl RawTags {
    fn read(d: &[u8]) -> Option<Self> {
        let le = match d.get(0..4)? {
            b"II*\0" => true,
            b"MM\0*" => false,
            _ => return None,
        };
        let u16_at = |at: usize| -> Option<u16> {
            let b: [u8; 2] = d.get(at..at + 2)?.try_into().ok()?;
            Some(if le {
                u16::from_le_bytes(b)
            } else {
                u16::from_be_bytes(b)
            })
        };
        let u32_at = |at: usize| -> Option<u32> {
            let b: [u8; 4] = d.get(at..at + 4)?.try_into().ok()?;
            Some(if le {
                u32::from_le_bytes(b)
            } else {
                u32::from_be_bytes(b)
            })
        };
        let ifd = u32_at(4)? as usize;
        let n = u16_at(ifd)? as usize;
        let mut tags = Vec::new();
        for e in 0..n {
            let at = ifd + 2 + e * 12;
            let tag = u16_at(at)?;
            let ty = u16_at(at + 2)?;
            let count = u32_at(at + 4)? as usize;
            let size = match ty {
                1 | 2 | 6 | 7 => 1,
                3 | 8 => 2,
                4 | 9 | 11 | 13 => 4,
                5 | 10 | 12 => 8,
                _ => continue,
            };
            let len = size * count;
            let off = if len <= 4 {
                at + 8
            } else {
                u32_at(at + 8)? as usize
            };
            if let Some(v) = d.get(off..off + len) {
                tags.push((tag, at, v.to_vec()));
            }
        }
        Some(Self { le, tags })
    }

    fn get(&self, tag: u16) -> Option<&[u8]> {
        self.tags
            .iter()
            .find(|(t, _, _)| *t == tag)
            .map(|(_, _, v)| v.as_slice())
    }

    /// Overwrite a single SHORT tag's value in `file` (the same bytes).
    fn set_short(&self, file: &mut [u8], tag: u16, v: u16) -> Option<()> {
        let (_, at, _) = self.tags.iter().find(|(t, _, _)| *t == tag)?;
        let b = if self.le {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        };
        file.get_mut(at + 8..at + 10)?.copy_from_slice(&b);
        Some(())
    }
}

fn be16(d: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_be_bytes(d.get(at..at + 2)?.try_into().ok()?) as usize)
}
fn be32(d: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_be_bytes(d.get(at..at + 4)?.try_into().ok()?) as usize)
}

/// Photoshop image resource blocks: (id, data).
fn photoshop_resources(d: &[u8]) -> Vec<(u16, &[u8])> {
    let mut out = Vec::new();
    let mut at = 0;
    while d.get(at..at + 4) == Some(b"8BIM") {
        let Some(id) = be16(d, at + 4) else { break };
        let name_len = d.get(at + 6).copied().unwrap_or(0) as usize;
        // Pascal name (length byte + chars) padded to an even size.
        let name = (1 + name_len).next_multiple_of(2);
        let size_at = at + 6 + name;
        let Some(size) = be32(d, size_at) else { break };
        let start = size_at + 4;
        let Some(data) = d.get(start..start + size) else {
            break;
        };
        out.push((id as u16, data));
        at = start + size.next_multiple_of(2);
    }
    out
}

/// Resource 1045: Unicode strings (u32 length in UTF-16 units, then BE units).
fn unicode_names(d: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(n) = be32(d, at) {
        let units: Option<Vec<u16>> = (0..n)
            .map(|i| be16(d, at + 4 + 2 * i).map(|u| u as u16))
            .collect();
        let Some(units) = units else { break };
        out.push(
            String::from_utf16_lossy(&units)
                .trim_end_matches('\0')
                .to_string(),
        );
        at += 4 + 2 * n;
    }
    out
}

/// Resource 1006: Pascal strings back to back.
fn pascal_names(d: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(&n) = d.get(at) {
        let Some(s) = d.get(at + 1..at + 1 + n as usize) else {
            break;
        };
        out.push(String::from_utf8_lossy(s).into_owned());
        at += 1 + n as usize;
    }
    out
}

/// DisplayInfo records: the "kind" byte (0 / 1 = alpha, 2 = spot) of each.
fn display_kinds(d: &[u8], record: usize) -> Vec<u8> {
    d.chunks_exact(record).map(|r| r[12]).collect()
}

/// Write a little-endian, uncompressed, chunky 8-bit TIFF (for tests and the
/// headless demo scenes): `samples` samples per pixel (R G B, then extras),
/// with the given ExtraSamples kinds and optional raw InkNames / Photoshop
/// resource bytes.
pub fn write_tiff(
    w: u32,
    h: u32,
    samples: u16,
    extra: &[u16],
    pixels: &[u8],
    ink_names: Option<&[u8]>,
    photoshop: Option<&[u8]>,
) -> Vec<u8> {
    assert_eq!(pixels.len(), (w * h) as usize * samples as usize);
    // (tag, type, count, value bytes)
    let mut entries: Vec<(u16, u16, u32, Vec<u8>)> = Vec::new();
    let short = |v: u16| v.to_le_bytes().to_vec();
    let long = |v: u32| v.to_le_bytes().to_vec();
    entries.push((256, 4, 1, long(w)));
    entries.push((257, 4, 1, long(h)));
    entries.push((
        258,
        3,
        samples as u32,
        (0..samples).flat_map(|_| 8u16.to_le_bytes()).collect(),
    ));
    entries.push((259, 3, 1, short(1)));
    entries.push((262, 3, 1, short(2)));
    entries.push((273, 4, 1, Vec::new())); // strip offset, patched below
    entries.push((277, 3, 1, short(samples)));
    entries.push((278, 4, 1, long(h)));
    entries.push((279, 4, 1, long(pixels.len() as u32)));
    entries.push((284, 3, 1, short(1)));
    if let Some(n) = ink_names {
        entries.push((333, 2, n.len() as u32, n.to_vec()));
    }
    if !extra.is_empty() {
        entries.push((
            338,
            3,
            extra.len() as u32,
            extra.iter().flat_map(|e| e.to_le_bytes()).collect(),
        ));
    }
    if let Some(p) = photoshop {
        entries.push((34377, 7, p.len() as u32, p.to_vec()));
    }
    entries.sort_by_key(|e| e.0);
    let ifd_at = 8u32;
    let ifd_len = 2 + 12 * entries.len() as u32 + 4;
    let mut data_at = ifd_at + ifd_len;
    let mut blobs: Vec<u8> = Vec::new();
    let mut ifd: Vec<u8> = (entries.len() as u16).to_le_bytes().to_vec();
    let mut strip_entry = 0;
    for (tag, ty, count, val) in &entries {
        ifd.extend(tag.to_le_bytes());
        ifd.extend(ty.to_le_bytes());
        ifd.extend(count.to_le_bytes());
        if *tag == 273 {
            strip_entry = ifd.len();
            ifd.extend([0; 4]);
        } else if val.len() <= 4 {
            let mut v = val.clone();
            v.resize(4, 0);
            ifd.extend(v);
        } else {
            ifd.extend(data_at.to_le_bytes());
            blobs.extend(val);
            if val.len() % 2 == 1 {
                blobs.push(0);
            }
            data_at = ifd_at + ifd_len + blobs.len() as u32;
        }
    }
    ifd.extend(0u32.to_le_bytes());
    let strip_at = data_at;
    ifd[strip_entry..strip_entry + 4].copy_from_slice(&strip_at.to_le_bytes());
    let mut out = b"II*\0".to_vec();
    out.extend(ifd_at.to_le_bytes());
    out.extend(ifd);
    out.extend(blobs);
    out.extend(pixels);
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Photoshop resources naming the user channels (1045) and marking them
    /// spot (kind 2) or alpha (kind 0) in DisplayInfo (1077).
    pub(crate) fn photoshop_blob(names: &[&str], spot: &[bool]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut block = |id: u16, data: Vec<u8>| {
            out.extend(b"8BIM");
            out.extend(id.to_be_bytes());
            out.extend([0, 0]); // empty Pascal name, padded
            out.extend((data.len() as u32).to_be_bytes());
            let odd = data.len() % 2 == 1;
            out.extend(data);
            if odd {
                out.push(0);
            }
        };
        let mut uni = Vec::new();
        for n in names {
            let units: Vec<u16> = n.encode_utf16().collect();
            uni.extend((units.len() as u32).to_be_bytes());
            uni.extend(units.iter().flat_map(|u| u.to_be_bytes()));
        }
        block(1045, uni);
        let mut info = 1u32.to_be_bytes().to_vec();
        for &s in spot {
            info.extend([0u8; 12]);
            info.push(if s { 2 } else { 0 });
        }
        block(1077, info);
        out
    }

    /// A 4×2 RGBA + spot TIFF: left half opaque red with spot 200, right
    /// half transparent with spot 0.
    fn rgba_spot(names: Option<&[u8]>, ps: Option<&[u8]>, spot_val: u8) -> Vec<u8> {
        let mut px = Vec::new();
        for _y in 0..2 {
            for x in 0..4 {
                if x < 2 {
                    px.extend([255, 0, 0, 255, spot_val]);
                } else {
                    px.extend([0, 0, 0, 0, 255 - spot_val]);
                }
            }
        }
        write_tiff(4, 2, 5, &[2, 0], &px, names, ps)
    }

    #[test]
    fn white_names() {
        for n in ["W1", "w1", "White", "WHITE", " white\0"] {
            assert!(is_white_name(n), "{n}");
        }
        for n in ["W2", "Alpha 1", "Whites", ""] {
            assert!(!is_white_name(n), "{n}");
        }
    }

    #[test]
    fn ink_names_find_the_white_channel() {
        let names = b"Red\0Green\0Blue\0Alpha\0W1\0";
        let art = read_tiff(&rgba_spot(Some(names), None, 200))
            .unwrap()
            .expect("W1 found");
        assert_eq!(art.white.name, "W1");
        assert_eq!(art.rgba.get_pixel(0, 0).0, [255, 0, 0, 255]);
        assert_eq!(art.rgba.get_pixel(3, 1).0[3], 0);
        assert_eq!(art.white.plane.get_pixel(0, 0).0, [200]);
        assert_eq!(art.white.plane.get_pixel(3, 0).0, [55]);
        // Names for the extra samples only work too.
        let art = read_tiff(&rgba_spot(Some(b"Alpha\0White\0"), None, 200))
            .unwrap()
            .unwrap();
        assert_eq!(art.white.name, "White");
    }

    #[test]
    fn photoshop_spot_channel_is_inverted_to_white_amount() {
        // Photoshop names the user channels (not the transparency).
        let ps = photoshop_blob(&["White"], &[true]);
        let art = read_tiff(&rgba_spot(None, Some(&ps), 55)).unwrap().unwrap();
        assert_eq!(art.white.name, "White");
        // Stored as ink = dark: 55 → 200 white.
        assert_eq!(art.white.plane.get_pixel(0, 0).0, [200]);
        assert_eq!(art.white.plane.get_pixel(3, 0).0, [55]);
        // An alpha (not spot) channel named W1 is taken as is.
        let ps = photoshop_blob(&["W1"], &[false]);
        let art = read_tiff(&rgba_spot(None, Some(&ps), 55)).unwrap().unwrap();
        assert_eq!(art.white.plane.get_pixel(0, 0).0, [55]);
    }

    #[test]
    fn no_white_channel_is_none() {
        let ps = photoshop_blob(&["Gold"], &[true]);
        assert!(read_tiff(&rgba_spot(None, Some(&ps), 1)).unwrap().is_none());
        assert!(read_tiff(&rgba_spot(None, None, 1)).unwrap().is_none());
        // A plain RGB TIFF.
        let rgb = write_tiff(1, 1, 3, &[], &[1, 2, 3], None, None);
        assert!(read_tiff(&rgb).unwrap().is_none());
        assert!(read_tiff(b"not a tiff").is_err());
    }

    #[test]
    fn rgb_with_white_but_no_alpha_is_opaque() {
        let px = [10, 20, 30, 240, 40, 50, 60, 0];
        let t = write_tiff(2, 1, 4, &[0], &px, Some(b"R\0G\0B\0W1\0"), None);
        let art = read_tiff(&t).unwrap().unwrap();
        assert_eq!(art.rgba.get_pixel(0, 0).0, [10, 20, 30, 255]);
        assert_eq!(art.rgba.get_pixel(1, 0).0, [40, 50, 60, 255]);
        assert_eq!(art.white.plane.as_raw(), &vec![240, 0]);
    }

    #[test]
    fn opens_from_a_file() {
        let dir = std::env::temp_dir().join(format!("opendtf-spot-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("art.tif");
        std::fs::write(&p, rgba_spot(Some(b"R\0G\0B\0A\0W1\0"), None, 200)).unwrap();
        let art = open_spot_white(&p).expect("spot white");
        assert_eq!(art.white.plane.get_pixel(1, 1).0, [200]);
        let png = dir.join("art.png");
        std::fs::write(&png, b"x").unwrap();
        assert!(open_spot_white(&png).is_none());
        std::fs::remove_dir_all(&dir).ok();
    }
}
