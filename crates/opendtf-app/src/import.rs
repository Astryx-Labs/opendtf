//! Batch import: turn what the user added (files, folders, ZIP archives,
//! multipage PDFs) into a list of artworks, each with a quantity read from
//! its file name ("Logo 6 copies.png", "Logo x6.png", "Logo qty6.png").
//!
//! Nothing is ever executed. ZIP members are only written as image files
//! under an extraction folder, after their names are checked (no absolute
//! paths, drive letters or `..`), with limits on count and size.

use std::path::{Path, PathBuf};

use opendtf_rip::vector::{VectorArt, VectorKind, kind_of};

/// Most copies a file name may ask for.
pub const MAX_QTY: u32 = 500;
/// Most artworks one batch adds (files × pages).
pub const MAX_FILES: usize = 2000;
/// Folder depth searched below an added folder.
const MAX_DEPTH: usize = 8;
/// Largest ZIP archive read (it's read into memory).
const MAX_ZIP_BYTES: u64 = 1_500_000_000;
/// Most pages taken from one PDF.
const MAX_PAGES: usize = 500;

/// One artwork to add.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub path: PathBuf,
    /// PDF page (0-based) when the file has several.
    pub page: Option<usize>,
    /// Copies to add (from the file name), at least 1.
    pub qty: u32,
    /// The item's name: the file name without the quantity token (and the
    /// page, for a multipage PDF).
    pub name: String,
}

/// The result of [`expand`].
#[derive(Debug, Default)]
pub struct Batch {
    pub entries: Vec<Entry>,
    /// Problems worth telling the user (skipped files, capped quantities).
    pub notes: Vec<String>,
    /// A folder, ZIP or multipage PDF was among the inputs (so the new items
    /// are laid out as a batch).
    pub is_batch: bool,
    /// What the user added, for the status line ("Order 1043.zip", or
    /// "3 files").
    pub label: String,
}

/// Image and vector files OpenDTF opens.
pub fn is_artwork(p: &Path) -> bool {
    opendtf_rip::color::is_supported_image(p) || kind_of(p).is_some()
}

pub fn is_zip(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip"))
}

/// Hidden files and folders, and macOS archive clutter.
fn hidden(name: &str) -> bool {
    name.starts_with('.') || name == "__MACOSX" || name.eq_ignore_ascii_case("thumbs.db")
}

/// Expand `inputs` into artworks. ZIP archives are extracted under
/// `extract_root` (a subfolder per archive).
pub fn expand(inputs: &[PathBuf], extract_root: &Path) -> Batch {
    let mut b = Batch {
        label: match inputs {
            [one] => one
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            _ => format!("{} files", inputs.len()),
        },
        ..Default::default()
    };
    let mut files = Vec::new();
    for p in inputs {
        if p.is_dir() {
            b.is_batch = true;
            walk(p, MAX_DEPTH, &mut files);
        } else if is_zip(p) {
            b.is_batch = true;
            match extract_zip(p, extract_root) {
                Ok(x) => {
                    if x.skipped > 0 {
                        b.notes.push(format!(
                            "{}: skipped {} file(s) that aren't artwork, had unsafe names or were damaged",
                            name_of(p),
                            x.skipped
                        ));
                    }
                    if !x.too_big.is_empty() {
                        b.notes.push(format!(
                            "{}: left out {} file(s) too large to unpack ({} MB each, {} GB in all): {}",
                            name_of(p),
                            x.too_big.len(),
                            ZIP_MEMBER_MAX >> 20,
                            ZIP_TOTAL_MAX >> 30,
                            x.too_big.join(", ")
                        ));
                    }
                    files.extend(x.files);
                }
                Err(e) => b.notes.push(format!("{}: {e}", name_of(p))),
            }
        } else if is_artwork(p) {
            files.push(p.clone());
        } else {
            b.notes.push(format!("{}: not an artwork file", name_of(p)));
        }
    }
    files.sort();
    files.dedup();
    if inputs.len() > 1 {
        b.is_batch = true;
    }
    for f in files {
        if b.entries.len() >= MAX_FILES {
            b.notes.push(format!("Stopped at {MAX_FILES} artworks."));
            break;
        }
        let file_name = name_of(&f);
        let (name, qty, capped) = parse_qty(&file_name);
        if capped {
            b.notes
                .push(format!("{file_name}: quantity capped at {MAX_QTY}"));
        }
        let pages = if kind_of(&f) == Some(VectorKind::Pdf) {
            VectorArt::page_count(&f).unwrap_or(1).clamp(1, MAX_PAGES)
        } else {
            1
        };
        if pages > 1 {
            b.is_batch = true;
            let (stem, ext) = split_ext(&name);
            for page in 0..pages {
                b.entries.push(Entry {
                    path: f.clone(),
                    page: Some(page),
                    qty,
                    name: format!("{stem} · page {}{ext}", page + 1),
                });
            }
        } else {
            b.entries.push(Entry {
                path: f,
                page: None,
                qty,
                name,
            });
        }
    }
    b
}

fn name_of(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// `name.ext` → (`name`, `.ext`).
fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

/// Artwork files under `dir`, `depth` folders deep, hidden ones skipped.
fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        if out.len() >= MAX_FILES * 2 {
            return;
        }
        let name = e.file_name().to_string_lossy().into_owned();
        if hidden(&name) {
            continue;
        }
        let p = e.path();
        if p.is_dir() {
            if depth > 0 {
                walk(&p, depth - 1, out);
            }
        } else if is_artwork(&p) {
            out.push(p);
        }
    }
}

/// The quantity a file name asks for: "<name> <N> copies", "<name> x<N>",
/// "<name> qty<N>" / "qty <N>" at the end of the name (before the extension),
/// case-insensitive, separated by spaces, `_` or `-`. Returns the name
/// without the token, the quantity (1 when none) and whether it was capped.
pub fn parse_qty(file_name: &str) -> (String, u32, bool) {
    let (stem, ext) = split_ext(file_name);
    // Tokens and where each starts in `stem`.
    let mut toks: Vec<(usize, &str)> = Vec::new();
    let mut start = None;
    for (i, ch) in stem.char_indices() {
        let sep = ch == ' ' || ch == '_' || ch == '-';
        match (sep, start) {
            (false, None) => start = Some(i),
            (true, Some(s)) => {
                toks.push((s, &stem[s..i]));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        toks.push((s, &stem[s..]));
    }
    let num = |t: &str| -> Option<u64> {
        (!t.is_empty() && t.len() <= 9 && t.bytes().all(|b| b.is_ascii_digit()))
            .then(|| t.parse().ok())
            .flatten()
    };
    let n = toks.len();
    let lower = |t: &str| t.to_ascii_lowercase();
    // (quantity, index of the first token of the quantity)
    let found = if n >= 3 && matches!(lower(toks[n - 1].1).as_str(), "copies" | "copy") {
        num(toks[n - 2].1).map(|q| (q, n - 2))
    } else if n >= 2 && lower(toks[n - 2].1) == "qty" {
        num(toks[n - 1].1).map(|q| (q, n - 2))
    } else if n >= 2 {
        let t = lower(toks[n - 1].1);
        t.strip_prefix('x')
            .or_else(|| t.strip_prefix("qty"))
            .or_else(|| t.strip_prefix('×'))
            .and_then(num)
            .map(|q| (q, n - 1))
    } else {
        None
    };
    match found {
        Some((q, first)) if q >= 1 => {
            let name = stem[..toks[first].0].trim_end_matches([' ', '_', '-']);
            if name.is_empty() {
                return (file_name.to_string(), 1, false);
            }
            let capped = q > MAX_QTY as u64;
            (format!("{name}{ext}"), q.min(MAX_QTY as u64) as u32, capped)
        }
        _ => (file_name.to_string(), 1, false),
    }
}

/// A ZIP member name made safe to write under a folder: relative, with no
/// `..`, no drive letter or root, and no hidden parts. `None` = skip it.
pub fn safe_member_path(name: &str) -> Option<PathBuf> {
    let name = name.replace('\\', "/");
    if name.ends_with('/') || name.starts_with('/') || name.contains(':') {
        return None;
    }
    let mut out = PathBuf::new();
    for part in name.split('/') {
        match part {
            "" | "." => continue,
            ".." => return None,
            p if hidden(p) => return None,
            p => out.push(p),
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

/// Largest artwork taken out of a ZIP archive (uncompressed).
pub const ZIP_MEMBER_MAX: usize = 512 << 20;
/// Most bytes one archive may unpack to, all members together.
pub const ZIP_TOTAL_MAX: u64 = 2 << 30;

/// What [`extract_zip`] took out and left.
#[derive(Debug, Default)]
pub struct Extracted {
    pub files: Vec<PathBuf>,
    /// Members that aren't artwork or had unsafe names.
    pub skipped: usize,
    /// Artwork left out for its size (or the archive's total), by name.
    pub too_big: Vec<String>,
}

/// Extract the artwork in a ZIP archive into a fresh folder under `root`,
/// one member at a time: nothing over [`ZIP_MEMBER_MAX`], and no more than
/// [`ZIP_TOTAL_MAX`] in all (the rest is skipped and named).
pub fn extract_zip(zip: &Path, root: &Path) -> Result<Extracted, String> {
    extract_zip_capped(zip, root, ZIP_MEMBER_MAX, ZIP_TOTAL_MAX)
}

pub fn extract_zip_capped(
    zip: &Path,
    root: &Path,
    member_max: usize,
    total_max: u64,
) -> Result<Extracted, String> {
    let len = std::fs::metadata(zip).map_err(|e| e.to_string())?.len();
    if len > MAX_ZIP_BYTES {
        return Err("the archive is too large (over 1.5 GB)".into());
    }
    let data = std::fs::read(zip).map_err(|e| e.to_string())?;
    let members = opendtf_rip::color::zip_members(&data).map_err(|e| e.to_string())?;
    let stem = zip
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "archive".into());
    // A new folder per import, so a second import of the same archive
    // doesn't overwrite files a project may use.
    let mut dest = root.join(&stem);
    let mut n = 2;
    while dest.exists() {
        dest = root.join(format!("{stem} {n}"));
        n += 1;
    }
    let mut out = Extracted::default();
    let mut total: u64 = 0;
    for m in &members {
        if m.name.ends_with('/') {
            continue;
        }
        let Some(rel) = safe_member_path(&m.name) else {
            out.skipped += 1;
            continue;
        };
        if !is_artwork(&rel) || out.files.len() >= MAX_FILES {
            out.skipped += 1;
            continue;
        }
        let out_path = dest.join(&rel);
        // `rel` is relative with no `..`, so this always holds.
        if !out_path.starts_with(&dest) {
            out.skipped += 1;
            continue;
        }
        let left = total_max.saturating_sub(total);
        let cap = (member_max as u64).min(left) as usize;
        if m.size > cap {
            out.too_big.push(name_of(&rel));
            continue;
        }
        // Inflated alone and written at once: one member in memory.
        let bytes = match opendtf_rip::color::zip_read(&data, m, cap) {
            Ok(b) => b,
            Err(e) => {
                // Over the cap (declared or as inflated), or damaged: this
                // member only, the rest of the archive still comes in.
                let e = e.to_string();
                if e.contains("too large") || e.contains("HasMoreOutput") {
                    out.too_big.push(name_of(&rel));
                } else {
                    out.skipped += 1;
                }
                continue;
            }
        };
        total += bytes.len() as u64;
        if let Some(d) = out_path.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        std::fs::write(&out_path, bytes).map_err(|e| e.to_string())?;
        out.files.push(out_path);
    }
    Ok(out)
}

/// How long extracted archives are kept.
pub const KEEP_IMPORTS: std::time::Duration = std::time::Duration::from_secs(7 * 24 * 3600);

/// The folder ZIP archives are extracted into.
pub fn imports_root() -> PathBuf {
    crate::project::settings_dir()
        .map(|d| d.join("imports"))
        .unwrap_or_else(|| std::env::temp_dir().join("opendtf-imports"))
}

/// A file extracted from an archive (temporary: see [`clean_imports`]).
pub fn is_temp_import(p: &Path) -> bool {
    p.starts_with(imports_root())
}

/// Remove extracted archives older than `keep` under `root` (at start-up).
/// Returns how many folders went.
pub fn clean_imports(root: &Path, keep: std::time::Duration) -> usize {
    let Ok(rd) = std::fs::read_dir(root) else {
        return 0;
    };
    let now = std::time::SystemTime::now();
    let mut n = 0;
    for e in rd.flatten() {
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| now.duration_since(t).ok())
            .is_some_and(|age| age > keep);
        if old
            && e.file_type().is_ok_and(|t| t.is_dir())
            && std::fs::remove_dir_all(e.path()).is_ok()
        {
            n += 1;
        }
    }
    n
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::time::Duration;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("opendtf-import-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn png(path: &Path) {
        image::RgbaImage::from_pixel(4, 4, image::Rgba([10, 20, 30, 255]))
            .save(path)
            .unwrap();
    }

    #[test]
    fn quantities_come_from_clear_file_name_patterns() {
        assert_eq!(
            parse_qty("Aurora 6 copies.png"),
            ("Aurora.png".into(), 6, false)
        );
        assert_eq!(parse_qty("Aurora_x6.png"), ("Aurora.png".into(), 6, false));
        assert_eq!(
            parse_qty("Aurora X12.PNG"),
            ("Aurora.PNG".into(), 12, false)
        );
        assert_eq!(parse_qty("Logo qty3.png"), ("Logo.png".into(), 3, false));
        assert_eq!(parse_qty("Logo-qty-3.png"), ("Logo.png".into(), 3, false));
        assert_eq!(parse_qty("Logo 1 copy.svg"), ("Logo.svg".into(), 1, false));
        assert_eq!(parse_qty("Big x900.png"), ("Big.png".into(), MAX_QTY, true));
        // Not quantities.
        for n in [
            "Box 2024.png",
            "x-ray.png",
            "Max6.png",
            "Logo x.png",
            "6 copies.png",
            "x6.png",
            "Logo x0.png",
            "Team 12 players.png",
        ] {
            assert_eq!(parse_qty(n), (n.to_string(), 1, false), "{n}");
        }
    }

    #[test]
    fn zip_member_names_are_made_safe() {
        assert_eq!(safe_member_path("a/b.png"), Some(PathBuf::from("a/b.png")));
        assert_eq!(
            safe_member_path("dir\\c.png"),
            Some(PathBuf::from("dir/c.png"))
        );
        assert_eq!(safe_member_path("./x.png"), Some(PathBuf::from("x.png")));
        for bad in [
            "../evil.png",
            "a/../../evil.png",
            "/etc/evil.png",
            "C:\\evil.png",
            "__MACOSX/._a.png",
            ".hidden.png",
            "dir/",
        ] {
            assert_eq!(safe_member_path(bad), None, "{bad}");
        }
    }

    /// A stored (uncompressed) zip of `(name, bytes)`.
    fn zip_of(members: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        let crc = |d: &[u8]| {
            let mut c = 0xffff_ffffu32;
            for &b in d {
                c ^= b as u32;
                for _ in 0..8 {
                    c = if c & 1 != 0 {
                        (c >> 1) ^ 0xedb8_8320
                    } else {
                        c >> 1
                    };
                }
            }
            !c
        };
        for (name, data) in members {
            let off = out.len() as u32;
            let (n, len, c) = (name.len() as u16, data.len() as u32, crc(data));
            out.extend_from_slice(b"PK\x03\x04");
            out.extend_from_slice(&[20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            out.extend_from_slice(&c.to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&n.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(data);
            central.extend_from_slice(b"PK\x01\x02");
            central.extend_from_slice(&[20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            central.extend_from_slice(&c.to_le_bytes());
            central.extend_from_slice(&len.to_le_bytes());
            central.extend_from_slice(&len.to_le_bytes());
            central.extend_from_slice(&n.to_le_bytes());
            central.extend_from_slice(&[0; 12]);
            central.extend_from_slice(&off.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let cd = out.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(b"PK\x05\x06\0\0\0\0");
        let k = members.len() as u16;
        out.extend_from_slice(&k.to_le_bytes());
        out.extend_from_slice(&k.to_le_bytes());
        out.extend_from_slice(&(central.len() as u32).to_le_bytes());
        out.extend_from_slice(&cd.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn folders_are_scanned_for_artwork_only() {
        let d = temp("folder");
        std::fs::create_dir_all(d.join("sub/.secret")).unwrap();
        png(&d.join("a.png"));
        png(&d.join("sub/Logo 4 copies.png"));
        png(&d.join("sub/.secret/hidden.png"));
        png(&d.join(".dot.png"));
        std::fs::write(d.join("notes.txt"), b"x").unwrap();
        let b = expand(std::slice::from_ref(&d), &temp("folder-x"));
        assert!(b.is_batch);
        let names: Vec<(&str, u32)> = b.entries.iter().map(|e| (e.name.as_str(), e.qty)).collect();
        assert_eq!(names, [("a.png", 1), ("Logo.png", 4)]);
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    fn zip_archives_are_extracted_safely() {
        let d = temp("zip");
        let mut buf = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(4, 4, image::Rgba([1, 2, 3, 255]))
            .write_to(&mut buf, image::ImageFormat::Png)
            .unwrap();
        let pngb = buf.into_inner();
        let zip = d.join("Order 1043.zip");
        std::fs::write(
            &zip,
            zip_of(&[
                ("art/Shirt x3.png", &pngb),
                ("../escape.png", &pngb),
                ("__MACOSX/art/._Shirt x3.png", b"junk"),
                ("readme.txt", b"hi"),
            ]),
        )
        .unwrap();
        let root = d.join("imports");
        let b = expand(std::slice::from_ref(&zip), &root);
        assert_eq!(b.label, "Order 1043.zip");
        assert_eq!(b.entries.len(), 1, "{:?} {:?}", b.entries, b.notes);
        assert_eq!(
            (b.entries[0].name.as_str(), b.entries[0].qty),
            ("Shirt.png", 3)
        );
        assert!(b.entries[0].path.starts_with(root.join("Order 1043")));
        assert!(!d.join("escape.png").exists() && !root.join("escape.png").exists());
        assert!(
            b.notes.iter().any(|n| n.contains("skipped 3")),
            "{:?}",
            b.notes
        );
        // A second import goes to a new folder.
        let again = expand(std::slice::from_ref(&zip), &root);
        assert!(again.entries[0].path.starts_with(root.join("Order 1043 2")));
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    fn zip_members_over_the_caps_are_skipped_not_the_archive() {
        let d = temp("zipcap");
        let zip = d.join("Big.zip");
        let small = vec![7u8; 100];
        let big = vec![9u8; 5000];
        std::fs::write(
            &zip,
            zip_of(&[
                ("a.png", &small),
                ("huge.png", &big),
                ("b.png", &small),
                ("c.png", &small),
            ]),
        )
        .unwrap();
        // Per member: 1000 bytes; in all: 250 (two small ones).
        let x = extract_zip_capped(&zip, &d.join("imports"), 1000, 250).unwrap();
        let names: Vec<String> = x.files.iter().map(|f| name_of(f)).collect();
        assert_eq!(names, ["a.png", "b.png"]);
        assert_eq!(x.too_big, ["huge.png", "c.png"]);
        assert!(!d.join("imports/Big/huge.png").exists());
        // The real caps leave room for large artwork.
        let x = extract_zip(&zip, &d.join("imports")).unwrap();
        assert_eq!(x.files.len(), 4);
        assert!(x.too_big.is_empty());
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    fn old_extracted_archives_are_cleaned_up() {
        let d = temp("clean");
        std::fs::create_dir_all(d.join("Old order")).unwrap();
        std::fs::create_dir_all(d.join("New order")).unwrap();
        std::fs::write(d.join("loose.png"), b"x").unwrap();
        let week_ago = std::time::SystemTime::now() - Duration::from_secs(8 * 24 * 3600);
        std::fs::File::open(d.join("Old order"))
            .unwrap()
            .set_modified(week_ago)
            .unwrap();
        assert_eq!(clean_imports(&d, KEEP_IMPORTS), 1);
        assert!(!d.join("Old order").exists());
        assert!(d.join("New order").exists() && d.join("loose.png").exists());
        assert_eq!(clean_imports(&d.join("missing"), KEEP_IMPORTS), 0);
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    fn multipage_pdfs_give_one_entry_per_page() {
        let d = temp("pdf");
        let p = d.join("Sheet x2.pdf");
        std::fs::write(&p, pdf_doc(3)).unwrap();
        let b = expand(std::slice::from_ref(&p), &d);
        assert!(b.is_batch);
        let got: Vec<(Option<usize>, u32, &str)> = b
            .entries
            .iter()
            .map(|e| (e.page, e.qty, e.name.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                (Some(0), 2, "Sheet · page 1.pdf"),
                (Some(1), 2, "Sheet · page 2.pdf"),
                (Some(2), 2, "Sheet · page 3.pdf"),
            ]
        );
        std::fs::remove_dir_all(d).ok();
    }

    /// A PDF of `n` pages with a red box on each.
    pub fn pdf_doc(n: usize) -> Vec<u8> {
        let content = "1 0 0 rg 36 18 72 36 re f";
        let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 3 + 2 * i)).collect();
        let mut objs = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            format!("<< /Type /Pages /Kids [{}] /Count {n} >>", kids.join(" ")),
        ];
        for i in 0..n {
            objs.push(format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 144 72] /Contents {} 0 R >>",
                4 + 2 * i
            ));
            objs.push(format!(
                "<< /Length {} >>\nstream\n{content}\nendstream",
                content.len()
            ));
        }
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offs = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            offs.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
        }
        let xref = out.len();
        out.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes(),
        );
        for o in offs {
            out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                objs.len() + 1
            )
            .as_bytes(),
        );
        out
    }
}
