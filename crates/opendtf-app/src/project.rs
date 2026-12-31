//! Project files (`.odtf`): the sheet's layout, every item's edit stack and
//! the sheet settings, as versioned, human-readable JSON.
//!
//! A project never holds a print job. Prints are always RIPped again from
//! the sources, so there are no job folders to fill the disk or go stale.
//!
//! Per item: the source file (absolute path, plus the path relative to the
//! project so a folder moved as a whole still opens), optionally an embedded
//! PNG copy ("Embed images": portable projects), the edit stack, halftone,
//! position and size, and the text tool's parameters. Text items re-draw
//! from those; items with no file on disk are always embedded.
//!
//! Also here: recent projects, dirty tracking, the relink step for missing
//! images and crash recovery (one autosave file, rewritten every two minutes
//! while there are unsaved changes, removed on a clean exit).

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use image::{GrayImage, ImageEncoder, RgbaImage};
use opendtf_rip::art_halftone::ArtHalftone;
use opendtf_rip::color::{Intent, SourceProfile};
use rune::{CloseResponse, FileDialogOptions, QuitResponse, Tx};
use serde::{Deserialize, Serialize};

use crate::color::ColorSettings;
use crate::edit::Edits;
use crate::importer::Progress;
use crate::media::Media;
use crate::textart::TextSpec;
use crate::{Artwork, Item, ItemSpot, Print, State};

/// Project file extension.
pub const EXT: &str = "odtf";
/// The `format` every project file carries.
pub const FORMAT: &str = "opendtf-project";
/// Newest format version this build reads and the one it writes.
pub const VERSION: u32 = 1;
/// Recent projects kept in the File menu.
pub const RECENT_MAX: usize = 10;
const RECENT_FILE: &str = "recent-projects.txt";
/// The one recovery file (next to the app settings).
pub const RECOVERY_FILE: &str = "recovery.odtf";
/// Autosave interval while there are unsaved changes.
pub const AUTOSAVE_EVERY: Duration = Duration::from_secs(120);
/// How deep "Search folder" looks for missing images.
const SEARCH_DEPTH: usize = 8;
/// Directory entries "Search folder" reads at most.
const SEARCH_BUDGET: usize = 200_000;

/// The app-support folder that holds the settings, presets, prices, recent
/// projects and the recovery file.
pub fn settings_dir() -> Option<PathBuf> {
    opendtf_protocol::startup::default_script_path().and_then(|p| p.parent().map(Path::to_path_buf))
}

// ── the file format ────────────────────────────────────────────────────

/// A whole project file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectFile {
    /// Always [`FORMAT`].
    pub format: String,
    /// Format version ([`VERSION`]); newer files are refused, not misread.
    pub version: u32,
    /// The OpenDTF version that wrote the file (informational).
    #[serde(default)]
    pub app_version: String,
    /// Images are embedded in the file (the "Embed images" option).
    #[serde(default)]
    pub embed_images: bool,
    #[serde(default)]
    pub sheet: SheetFile,
    #[serde(default)]
    pub items: Vec<ItemFile>,
    /// Recovery files only: the project the unsaved work belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovered_from: Option<PathBuf>,
}

/// Media, print and color settings of the sheet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SheetFile {
    pub media: Media,
    /// Gap between items for auto-nest and new items, mm.
    pub spacing_mm: f32,
    pub print: Print,
    pub color: ColorFile,
    /// The added system printer the sheet prints on (its name); absent is
    /// the M1630.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub printer: Option<String>,
}

impl Default for SheetFile {
    fn default() -> Self {
        Self {
            media: Media::default(),
            spacing_mm: 5.0,
            print: Print::default(),
            color: ColorFile::default(),
            printer: None,
        }
    }
}

/// Color management choices. Profiles are referenced by path, never copied.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColorFile {
    /// Printer profile (`.pmm` package or `.icc`); `None` = built-in conversion.
    pub printer: Option<PathBuf>,
    /// `embedded`, `srgb`, `adobe-rgb`, `display-p3` or `file`.
    pub source: String,
    /// The source profile file when `source` is `file`.
    pub source_file: Option<PathBuf>,
    /// `perceptual`, `relative-colorimetric`, `saturation` or `absolute-colorimetric`.
    pub intent: String,
    pub black_point_compensation: bool,
    pub calibration: bool,
    pub ink_limit: bool,
    /// `direct` or `reference` (through the CMYK reference and the
    /// package's device link). Older files: direct.
    pub chain: String,
    /// The CMYK reference profile (e.g. ISOcoated_v2_eci.icc).
    pub reference_file: Option<PathBuf>,
    /// Intent of the reference chain, named like `intent`.
    pub variant: String,
}

const SOURCE_NAMES: [&str; 5] = ["embedded", "srgb", "adobe-rgb", "display-p3", "file"];

fn intent_name(i: Intent) -> String {
    i.name().to_ascii_lowercase().replace(' ', "-")
}

impl Default for ColorFile {
    fn default() -> Self {
        Self::of(&ColorSettings::new())
    }
}

impl ColorFile {
    pub fn of(c: &ColorSettings) -> Self {
        Self {
            printer: c.printer.as_ref().map(|p| p.path.clone()),
            source: SOURCE_NAMES[c.source_index()].into(),
            source_file: match &c.source {
                SourceProfile::File(_) => c.source_path.clone(),
                _ => None,
            },
            intent: intent_name(c.intent),
            black_point_compensation: c.bpc,
            calibration: c.calibration,
            ink_limit: c.ink_limit,
            chain: if c.use_reference {
                "reference"
            } else {
                "direct"
            }
            .into(),
            reference_file: c.reference.as_ref().map(|r| r.path.clone()),
            variant: intent_name(c.variant),
        }
    }

    /// Apply to `c`. A profile that no longer loads keeps the current one
    /// (the Color section shows the error).
    pub fn apply(&self, c: &mut ColorSettings) {
        match &self.printer {
            Some(p) if c.printer.as_ref().is_some_and(|cur| &cur.path == p) => {}
            Some(p) => {
                c.load_printer(p);
            }
            None => c.printer = None,
        }
        match (self.source.as_str(), &self.source_file) {
            ("file", Some(f)) => {
                if c.source_path.as_ref() != Some(f) {
                    c.load_source(f);
                }
            }
            (name, _) => c.set_source_index(
                SOURCE_NAMES[..4]
                    .iter()
                    .position(|n| *n == name)
                    .unwrap_or(0),
            ),
        }
        c.intent = Intent::ALL
            .into_iter()
            .find(|i| intent_name(*i) == self.intent)
            .unwrap_or_default();
        c.bpc = self.black_point_compensation;
        c.calibration = self.calibration;
        c.ink_limit = self.ink_limit;
        c.use_reference = self.chain == "reference";
        match &self.reference_file {
            Some(f) if c.reference.as_ref().is_some_and(|r| &r.path == f) => {}
            Some(f) => {
                c.load_reference(f);
            }
            None => c.reference = None,
        }
        c.variant = crate::color::VARIANTS
            .into_iter()
            .find(|i| intent_name(*i) == self.variant)
            .unwrap_or_default();
    }
}

/// One item on the sheet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ItemFile {
    pub name: String,
    /// The artwork file, absolute.
    pub path: Option<PathBuf>,
    /// The artwork file relative to the project's folder (`/`-separated).
    pub relative_path: Option<String>,
    /// The source's size in pixels when saved.
    pub size_px: [u32; 2],
    pub x_mm: f32,
    pub y_mm: f32,
    pub w_mm: f32,
    /// Freeform height (proportions unlocked); absent = locked, the height
    /// follows the artwork's proportions.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub h_mm: Option<f32>,
    /// The PDF page (0-based) for an item from a multipage PDF; absent = the
    /// first page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<usize>,
    /// The non-destructive edit stack (rotation and flips included).
    pub edits: Edits,
    pub halftone: Option<ArtHalftone>,
    /// Dots from was set by hand (it doesn't follow the shirt).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub dots_pinned: bool,
    /// Text tool parameters: the item is re-drawn from these.
    pub text: Option<TextSpec>,
    /// A copy of the source, for items with no file or with "Embed images".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub embedded: Option<Embedded>,
}

/// An embedded source: PNG bytes in base64.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Embedded {
    pub png: String,
    /// The ICC profile the file carried, base64.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icc: Option<String>,
    /// The file's spot white channel (TIFF "W1" / "White").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spot: Option<EmbeddedSpot>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EmbeddedSpot {
    pub name: String,
    /// Grayscale PNG, base64.
    pub png: String,
}

/// `WhiteVolume` as `"normal"` / `"double"`.
pub mod white_volume {
    use opendtf_protocol::weave::WhiteVolume;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &WhiteVolume, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(v.name())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<WhiteVolume, D::Error> {
        String::deserialize(d)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

/// `WeaveStep` as its Colorbox feather value (70 / 100). Loads the old
/// 0–100 number (100 → Fine, anything else → Standard: before CAPTURE009 the
/// value was not applied, so every job printed with the Standard step) or
/// the names `"standard"` / `"fine"`.
pub mod feather {
    use opendtf_protocol::weave::WeaveStep;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &WeaveStep, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u32(v.feather())
    }

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Raw {
        Num(f64),
        Name(String),
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<WeaveStep, D::Error> {
        Ok(match Raw::deserialize(d)? {
            Raw::Num(n) if n >= 100.0 => WeaveStep::Fine,
            Raw::Num(_) => WeaveStep::Standard,
            Raw::Name(s) => s.parse().map_err(serde::de::Error::custom)?,
        })
    }
}

/// `PrintDirection` as `"bi"` / `"uni"`.
pub mod print_direction {
    use opendtf_protocol::weave::PrintDirection;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &PrintDirection, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(v.name())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<PrintDirection, D::Error> {
        String::deserialize(d)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

/// `PrintSpeed` as `"high"` / `"medium"` / `"low"`.
pub mod print_speed {
    use opendtf_protocol::pass::PrintSpeed;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &PrintSpeed, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(v.name())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<PrintSpeed, D::Error> {
        String::deserialize(d)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

/// The printer model in the preferences: its key, or null when not chosen
/// yet. A file from before 1.8.4 has no field: [`printer_model::pro`].
pub mod printer_model {
    use opendtf_protocol::model::PrinterModel;
    use serde::{Deserialize, Deserializer, Serializer};

    /// Everyone updating from before 1.8.4 has an M1630 Pro.
    pub fn pro() -> Option<PrinterModel> {
        Some(PrinterModel::Pro)
    }

    pub fn serialize<S: Serializer>(v: &Option<PrinterModel>, s: S) -> Result<S::Ok, S::Error> {
        match v {
            Some(m) => s.serialize_str(m.key()),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<PrinterModel>, D::Error> {
        Ok(match Option::<String>::deserialize(d)? {
            // An unknown key (a newer OpenDTF): ask again rather than guess.
            Some(k) => PrinterModel::from_key(&k),
            None => None,
        })
    }
}

/// Which sources go into the file as PNG copies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Embed {
    /// None (the dirty-tracking fingerprint).
    Never,
    /// Only what can't be found again: no file, or the file is gone.
    Needed,
    /// Every image ("Embed images").
    All,
}

/// An image a project file still has to embed.
struct EmbedLater {
    /// Its item's place in the file.
    at: usize,
    source: Arc<RgbaImage>,
    icc: Option<Vec<u8>>,
    spot: Option<(String, Arc<GrayImage>)>,
}

/// A project file whose embedded images aren't encoded yet
/// ([`State::project_file_later`]). `Send`: finish it on a worker.
pub struct Unfinished {
    pub file: ProjectFile,
    embeds: Vec<EmbedLater>,
}

impl Unfinished {
    /// Encode the embedded images (PNG + base64): the slow part.
    pub fn finish(mut self) -> Result<ProjectFile, String> {
        for e in self.embeds {
            self.file.items[e.at].embedded = Some(Embedded {
                png: png_b64(&e.source)?,
                icc: e.icc.map(|b| B64.encode(b)),
                spot: match e.spot {
                    Some((name, plane)) => Some(EmbeddedSpot {
                        name,
                        png: gray_png_b64(&plane)?,
                    }),
                    None => None,
                },
            });
        }
        Ok(self.file)
    }
}

/// Parse a project file's text.
pub fn parse(text: &str) -> Result<ProjectFile, String> {
    let f: ProjectFile =
        serde_json::from_str(text).map_err(|e| format!("Not an OpenDTF project ({e})."))?;
    if f.format != FORMAT {
        return Err(format!("Not an OpenDTF project (format “{}”).", f.format));
    }
    if f.version > VERSION {
        return Err(format!(
            "This project was saved by a newer OpenDTF (format {}; this one reads up to {VERSION}). \
             Update OpenDTF to open it.",
            f.version
        ));
    }
    Ok(f)
}

pub fn read(path: &Path) -> Result<ProjectFile, String> {
    let t = std::fs::read_to_string(path)
        .map_err(|e| format!("Couldn't open {}: {e}", path.display()))?;
    parse(&t).map_err(|e| format!("{}: {e}", file_name(path)))
}

/// Write via a temporary file and a rename, so a crash never leaves half a file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    write_atomic_with(path, |w| {
        use std::io::Write;
        w.write_all(bytes)
    })
}

/// [`write_atomic`] for data written as it is made (`write` gets a buffered
/// file). On an error (or a cancel) the temporary file is removed and the
/// destination is left as it was.
pub fn write_atomic_with(
    path: &Path,
    write: impl FnOnce(&mut std::io::BufWriter<std::fs::File>) -> std::io::Result<()>,
) -> Result<(), String> {
    if let Some(dir) = path.parent()
        && !dir.as_os_str().is_empty()
    {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_file_name(format!(".{}.tmp", file_name(path)));
    let fail = |e: std::io::Error| format!("Couldn't write {}: {e}", path.display());
    // The data reaches the disk before the rename makes it the file, so a
    // power cut leaves the old file or the new one, never an empty one.
    let written = (|| {
        use std::io::Write;
        let mut w = std::io::BufWriter::with_capacity(1 << 20, std::fs::File::create(&tmp)?);
        write(&mut w)?;
        w.flush()?;
        let f = w.into_inner().map_err(|e| e.into_error())?;
        f.sync_all()
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(fail(e));
    }
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        fail(e)
    })?;
    // And the rename itself (the folder's entry) on Unix.
    #[cfg(unix)]
    if let Some(dir) = path.parent() {
        let dir = if dir.as_os_str().is_empty() {
            Path::new(".")
        } else {
            dir
        };
        if let Ok(d) = std::fs::File::open(dir) {
            let _ = d.sync_all();
        }
    }
    Ok(())
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.display().to_string())
}

/// `to` relative to the folder `from` (`/`-separated, `..` where needed).
/// `None` when they share no root (another drive).
pub fn relative_path(from: &Path, to: &Path) -> Option<String> {
    let a: Vec<Component> = from.components().collect();
    let b: Vec<Component> = to.components().collect();
    let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    if common == 0 {
        return None;
    }
    let mut parts: Vec<String> = vec!["..".into(); a.len() - common];
    parts.extend(
        b[common..]
            .iter()
            .map(|c| c.as_os_str().to_string_lossy().into_owned()),
    );
    Some(parts.join("/"))
}

fn png_b64(img: &RgbaImage) -> Result<String, String> {
    let mut buf = Vec::new();
    image::codecs::png::PngEncoder::new(&mut buf)
        .write_image(
            img.as_raw(),
            img.width(),
            img.height(),
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|e| e.to_string())?;
    Ok(B64.encode(buf))
}

fn gray_png_b64(img: &GrayImage) -> Result<String, String> {
    let mut buf = Vec::new();
    image::codecs::png::PngEncoder::new(&mut buf)
        .write_image(
            img.as_raw(),
            img.width(),
            img.height(),
            image::ExtendedColorType::L8,
        )
        .map_err(|e| e.to_string())?;
    Ok(B64.encode(buf))
}

fn decode_png(b64: &str) -> Result<image::DynamicImage, String> {
    let bytes = B64.decode(b64.trim()).map_err(|e| e.to_string())?;
    image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).map_err(|e| e.to_string())
}

impl Embedded {
    fn decode(&self) -> Result<Artwork, String> {
        let image = decode_png(&self.png)?.to_rgba8();
        let spot = match &self.spot {
            Some(sp) => Some(ItemSpot::new(
                sp.name.clone(),
                decode_png(&sp.png)?.to_luma8(),
            )),
            None => None,
        };
        let icc = match &self.icc {
            Some(t) => Some(B64.decode(t.trim()).map_err(|e| e.to_string())?),
            None => None,
        };
        Ok(Artwork { image, spot, icc })
    }
}

impl ItemFile {
    /// The file name to look for when relinking.
    pub fn file_name(&self) -> String {
        self.path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .or_else(|| {
                self.relative_path
                    .as_ref()
                    .and_then(|r| r.rsplit('/').next())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| self.name.clone())
    }

    /// Find the source: re-draw text, the file (absolute, then relative to
    /// the project), else the embedded copy. Also says where it came from.
    pub fn source(&self, dir: Option<&Path>) -> Option<(Artwork, Option<PathBuf>)> {
        if let Some(t) = &self.text
            && let Ok(image) = crate::textart::render_at(
                t,
                if t.dpi > 0.0 {
                    t.dpi
                } else {
                    crate::textart::TEXT_DPI
                },
            )
        {
            return Some((
                Artwork {
                    image,
                    spot: None,
                    icc: None,
                },
                None,
            ));
        }
        let rel = dir.zip(self.relative_path.as_ref()).map(|(d, r)| d.join(r));
        for p in self.path.iter().chain(rel.iter()) {
            // A page of a multipage PDF: that page, not the first.
            if let Some(page) = self.page.filter(|_| p.is_file())
                && let Ok(Some(v)) = opendtf_rip::vector::VectorArt::open_page(p, page)
                && let Ok(image) = v.rasterize(v.raster_width(self.w_mm.max(1.0)))
            {
                return Some((
                    Artwork {
                        image,
                        spot: None,
                        icc: None,
                    },
                    Some(p.clone()),
                ));
            }
            if p.is_file()
                && let Ok(a) = crate::load_artwork(p)
            {
                return Some((a, Some(p.clone())));
            }
        }
        let a = self.embedded.as_ref()?.decode().ok()?;
        Some((a, self.path.clone()))
    }

    /// The item, placed as saved, from its source.
    fn to_item(&self, art: Artwork, path: Option<PathBuf>) -> Item {
        let mut it = Item::new(self.name.clone(), art.image, self.w_mm.max(1.0));
        it.path = path;
        it.spot = art.spot;
        it.x_mm = self.x_mm;
        it.y_mm = self.y_mm;
        it.h_free = self.h_mm.filter(|h| *h > 0.0);
        // Keep a PDF page re-rasterizable on resize.
        if let (Some(page), Some(p)) = (self.page, it.path.as_ref())
            && let Ok(Some(v)) = opendtf_rip::vector::VectorArt::open_page(p, page)
        {
            it.vector = Some(std::sync::Arc::new(v));
        }
        it.edits = self.edits;
        it.halftone = self.halftone;
        // Saved before the halftone and the knockout shared one screen.
        crate::look::unify_screens(&mut it);
        it.dots_pinned = self.dots_pinned;
        it.text = self.text.clone();
        it
    }
}

// ── session: the open project ─────────────────────────────────────────

/// What to do once the unsaved-changes question is answered.
#[derive(Debug, Clone, PartialEq)]
pub enum After {
    New,
    /// Show the Open dialog.
    Open,
    OpenPath(PathBuf),
    /// Open a printed job from the history (its id).
    OpenJob(crate::queue::JobId),
    Close,
    Quit,
    /// Settings › Updates or the update chip's Restart to install: quit,
    /// install the downloaded update and open OpenDTF again.
    RestartToUpdate,
}

/// An item whose image couldn't be found when the project opened.
#[derive(Debug, Clone, PartialEq)]
pub struct Missing {
    /// Its place in the item list.
    pub index: usize,
    pub item: ItemFile,
}

/// A project file with its images loaded (on a worker): ready to install.
pub struct Opened {
    sheet: SheetFile,
    embed: bool,
    /// In file order: the item and its file's ICC profile, or what's missing.
    items: Vec<Loaded>,
}

/// An item of a project as loaded: it and its file's ICC profile, or
/// what's missing.
type Loaded = Result<(Item, Option<Vec<u8>>), Box<Missing>>;

/// Load `f`'s images (a few at once). `dir` is the project's folder.
pub fn prepare_project(f: ProjectFile, dir: Option<&Path>, progress: &Progress) -> Opened {
    progress
        .total
        .store(f.items.len(), std::sync::atomic::Ordering::Relaxed);
    let items = crate::importer::par_map(&f.items, |itf| itf.source(dir), progress)
        .into_iter()
        .zip(f.items)
        .enumerate()
        .map(|(index, (found, itf))| match found {
            Some((art, path)) => {
                let icc = art.icc.clone();
                Ok((itf.to_item(art, path), icc))
            }
            None => Err(Box::new(Missing { index, item: itf })),
        })
        .collect();
    Opened {
        sheet: f.sheet,
        embed: f.embed_images,
        items,
    }
}

/// Unsaved work found at launch.
#[derive(Debug, Clone)]
pub struct Recovery {
    pub file: ProjectFile,
    pub saved_at: Option<SystemTime>,
}

#[derive(Debug)]
pub struct Session {
    /// The project's file; `None` = untitled.
    pub path: Option<PathBuf>,
    /// Fingerprint at the last save or open; `None` = never matches (recovered work).
    saved: Option<u64>,
    /// "Embed images" for this project.
    pub embed: bool,
    /// Most recent first.
    pub recent: Vec<PathBuf>,
    /// Where recent projects and the recovery file live; `None` (tests,
    /// headless) = never touch the disk.
    pub dir: Option<PathBuf>,
    /// The unsaved-changes question is up.
    pub prompt: Option<After>,
    /// Items waiting for their image (the relink dialog).
    pub relink: Vec<Missing>,
    /// The relink dialog's last result.
    pub relink_note: Option<String>,
    /// Unsaved work from a crash, offered at launch.
    pub recovery: Option<Recovery>,
    pub last_autosave: Instant,
    /// A recovery file was written and not yet removed.
    recovery_written: bool,
    /// "Don't save" was chosen: close and quit no longer ask.
    discarding: bool,
    /// The window title last set.
    title: String,
    /// Bumped by every poll ([`tick`]).
    poll_gen: u64,
    /// `is_dirty` as computed by the poll of generation `.0`.
    dirty_at: std::cell::Cell<Option<(u64, bool)>>,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            path: None,
            saved: None,
            embed: false,
            recent: Vec::new(),
            dir: None,
            prompt: None,
            relink: Vec::new(),
            relink_note: None,
            recovery: None,
            last_autosave: Instant::now(),
            recovery_written: false,
            discarding: false,
            title: String::new(),
            poll_gen: 0,
            dirty_at: std::cell::Cell::new(None),
        }
    }
}

impl Session {
    /// Bumped by every poll; 0 until the first (tests, headless set-up).
    pub fn poll_gen(&self) -> u64 {
        self.poll_gen
    }

    pub fn mark_saved(&mut self, fingerprint: u64) {
        self.saved = Some(fingerprint);
    }

    /// Use `dir` for recent projects and recovery; offer recovery if a
    /// recovery file is there.
    pub fn open_store(&mut self, dir: &Path) {
        self.dir = Some(dir.to_path_buf());
        self.recent = load_recent(dir);
        self.recovery = find_recovery(dir);
    }

    /// A project dialog is up (shortcuts wait).
    pub fn dialog_open(&self) -> bool {
        self.prompt.is_some() || !self.relink.is_empty() || self.recovery.is_some()
    }

    /// Put `path` at the top of the recent list (and save the list).
    pub fn remember(&mut self, path: &Path) {
        self.recent.retain(|p| p != path);
        self.recent.insert(0, path.to_path_buf());
        self.recent.truncate(RECENT_MAX);
        self.save_recent();
    }

    pub fn forget(&mut self, path: &Path) {
        self.recent.retain(|p| p != path);
        self.save_recent();
    }

    fn save_recent(&self) {
        if let Some(dir) = &self.dir {
            let text: String = self
                .recent
                .iter()
                .map(|p| format!("{}\n", p.display()))
                .collect();
            let _ = write_atomic(&dir.join(RECENT_FILE), text.as_bytes());
        }
    }

    /// Remove the recovery file (saved, discarded or quit cleanly).
    pub fn clear_recovery(&mut self) {
        if let Some(dir) = &self.dir {
            let _ = std::fs::remove_file(dir.join(RECOVERY_FILE));
        }
        self.recovery_written = false;
    }
}

pub fn load_recent(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_to_string(dir.join(RECENT_FILE))
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .take(RECENT_MAX)
        .collect()
}

/// The recovery file in `dir`, if there is a readable one (a broken one is removed).
pub fn find_recovery(dir: &Path) -> Option<Recovery> {
    let path = dir.join(RECOVERY_FILE);
    let text = std::fs::read_to_string(&path).ok()?;
    match parse(&text) {
        Ok(file) => Some(Recovery {
            file,
            saved_at: std::fs::metadata(&path).and_then(|m| m.modified()).ok(),
        }),
        Err(_) => {
            let _ = std::fs::remove_file(&path);
            None
        }
    }
}

// ── the state side ────────────────────────────────────────────────────

impl State {
    /// The sheet as a project file. `dir` is the project's folder (for
    /// relative paths).
    pub fn project_file(&self, dir: Option<&Path>, embed: Embed) -> Result<ProjectFile, String> {
        self.project_file_later(dir, embed).finish()
    }

    /// [`State::project_file`] without the slow part: the images it embeds
    /// are PNG-encoded by [`Unfinished::finish`], which can run on a worker.
    pub fn project_file_later(&self, dir: Option<&Path>, embed: Embed) -> Unfinished {
        let mut items = Vec::with_capacity(self.items.len());
        let mut embeds = Vec::new();
        for it in &self.items {
            let wanted = match embed {
                Embed::Never => false,
                // Only this mode asks the disk (a stat per item).
                // Files extracted from a ZIP are temporary (cleaned after a
                // week): such items are embedded like ones with no file.
                Embed::Needed => {
                    it.text.is_none()
                        && !it
                            .path
                            .as_ref()
                            .is_some_and(|p| p.is_file() && !crate::import::is_temp_import(p))
                }
                Embed::All => true,
            };
            if wanted {
                embeds.push(EmbedLater {
                    at: items.len(),
                    source: it.source.clone(),
                    icc: self
                        .color
                        .embedded_for(&it.source)
                        .map(|p| p.bytes().to_vec()),
                    spot: it
                        .spot
                        .as_ref()
                        .map(|sp| (sp.name.clone(), sp.source.clone())),
                });
            }
            items.push(self.item_file(it, dir));
        }
        Unfinished {
            file: ProjectFile {
                format: FORMAT.into(),
                version: VERSION,
                app_version: opendtf_protocol::version::display(),
                embed_images: self.project.embed,
                sheet: SheetFile {
                    media: self.media,
                    spacing_mm: self.spacing_mm,
                    print: self.print,
                    color: ColorFile::of(&self.color),
                    printer: self.sheet_printer.clone(),
                },
                items,
                recovered_from: None,
            },
            embeds,
        }
    }

    fn item_file(&self, it: &Item, dir: Option<&Path>) -> ItemFile {
        ItemFile {
            name: it.name.clone(),
            path: it.path.clone(),
            relative_path: dir
                .zip(it.path.as_ref())
                .and_then(|(d, p)| relative_path(d, p)),
            size_px: [it.source.width(), it.source.height()],
            x_mm: it.x_mm,
            y_mm: it.y_mm,
            w_mm: it.w_mm,
            h_mm: it.h_free,
            page: it.vector.as_ref().map(|v| v.page).filter(|p| *p > 0),
            edits: it.edits,
            halftone: it.halftone,
            dots_pinned: it.dots_pinned,
            text: it.text.clone(),
            embedded: None,
        }
    }

    /// What dirty tracking compares: the project without image data, plus
    /// the identity of sources that have no file. Streams the JSON into the
    /// hasher (no string, no disk access).
    pub fn fingerprint(&self) -> u64 {
        struct HashWrite<'a>(&'a mut DefaultHasher);
        impl std::io::Write for HashWrite<'_> {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.0.write(b);
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut h = DefaultHasher::new();
        let f = self.project_file_later(None, Embed::Never).file;
        let _ = serde_json::to_writer(HashWrite(&mut h), &f);
        for it in &self.items {
            if it.path.is_none() && it.text.is_none() {
                (Arc::as_ptr(&it.source) as usize).hash(&mut h);
            }
        }
        h.finish()
    }

    /// [`State::is_dirty`] as of this frame's poll (the view and the title
    /// share one computation per frame; see [`tick`]). Exact when no poll
    /// ran yet.
    pub fn dirty_shown(&self) -> bool {
        match self.project.dirty_at.get() {
            Some((g, d)) if g == self.project.poll_gen => d,
            _ => self.is_dirty(),
        }
    }

    /// Unsaved changes. An untitled, empty sheet never counts.
    pub fn is_dirty(&self) -> bool {
        if self.project.path.is_none() && self.items.is_empty() && self.project.saved.is_some() {
            return false;
        }
        self.project.saved != Some(self.fingerprint())
    }

    /// "Untitled" or the file's name without the extension.
    pub fn project_name(&self) -> String {
        self.project
            .path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".into())
    }

    pub fn window_title(&self) -> String {
        if self.dirty_shown() {
            format!("{} • edited — OpenDTF", self.project_name())
        } else {
            format!("{} — OpenDTF", self.project_name())
        }
    }

    /// Forget the sheet's items, selection and history.
    fn clear_sheet(&mut self) {
        self.items.clear();
        self.selection.clear();
        self.undo.clear();
        self.redo.clear();
        self.pending = None;
        self.marquee = None;
        self.queue.clear();
        self.crop = crate::FULL;
        self.project.relink.clear();
        self.project.relink_note = None;
        self.sheet_printer = None;
        self.escp.forget_paper_media();
        self.refresh_roll();
    }

    /// File → New: an empty, untitled sheet with the Preferences' media,
    /// start margin, gap, units and rulers. Other print and color settings
    /// stay as they are (presets are for switching those).
    pub fn new_project(&mut self) {
        self.clear_sheet();
        // The Preferences' defaults: media, margin, gap, units, rulers.
        self.apply_prefs_defaults();
        self.project.path = None;
        self.project.embed = false;
        self.project.discarding = false;
        self.sync_fields();
        self.settle_sheet();
        self.project.mark_saved(self.fingerprint());
        self.project.clear_recovery();
        self.message = Some("New project.".into());
    }

    /// Replace the sheet with `f`. `dir` is the project's folder (relative
    /// paths). Items whose image can't be found wait in the relink list.
    pub fn load_project(&mut self, f: ProjectFile, dir: Option<&Path>) {
        self.install_project(prepare_project(f, dir, &Progress::default()));
    }

    /// Replace the sheet with a project whose images are loaded.
    pub fn install_project(&mut self, o: Opened) {
        self.clear_sheet();
        self.media = o.sheet.media;
        self.refresh_roll();
        self.spacing_mm = o.sheet.spacing_mm;
        self.set_print(|p| *p = o.sheet.print);
        // The print start is the printer's setting, not the sheet's (old
        // files that stored one still open).
        let m = self.prefs.prefs.margin_mm;
        if self.print.margin_mm != m {
            self.set_print(|p| p.margin_mm = m);
        }
        // The project's color choices (not saved as the app default).
        o.sheet.color.apply(&mut self.color);
        self.sheet_printer = o.sheet.printer.clone();
        self.escp.forget_paper_media();
        self.refresh_roll();
        self.sync_paper_media();
        self.project.embed = o.embed;
        for r in o.items {
            match r {
                Ok((it, icc)) => {
                    let source = it.source.clone();
                    self.items.push(it);
                    self.color.register_embedded(&source, icc);
                }
                Err(m) => self.project.relink.push(*m),
            }
        }
        self.refresh_all();
        self.sync_fields();
        self.sync_media_fields();
        // A fresh history: loading isn't an undo step.
        self.settle_sheet();
    }

    /// Put a loaded item on the sheet (at `at`, else at the end).
    fn place_loaded(
        &mut self,
        f: &ItemFile,
        art: Artwork,
        path: Option<PathBuf>,
        at: Option<usize>,
    ) {
        let icc = art.icc.clone();
        let it = f.to_item(art, path);
        let source = it.source.clone();
        match at {
            Some(i) => self.items.insert(i.min(self.items.len()), it),
            None => self.items.push(it),
        }
        self.color.register_embedded(&source, icc);
    }

    /// Re-make every working image and preview.
    fn refresh_all(&mut self) {
        self.queue.clear();
        for i in 0..self.items.len() {
            self.enqueue(i);
        }
        self.pump_proc();
    }

    /// A project read and loaded for File → Open: make it the project.
    pub fn finish_open(&mut self, path: &Path, r: Result<Opened, String>) {
        match r {
            Ok(o) => {
                self.install_project(o);
                self.project.path = Some(path.to_path_buf());
                self.project.discarding = false;
                self.project.remember(path);
                self.project.mark_saved(self.fingerprint());
                self.project.clear_recovery();
                let missing = self.project.relink.len();
                self.message = Some(if missing == 0 {
                    format!("Opened {}.", file_name(path))
                } else {
                    format!("Opened {}: {missing} image(s) missing.", file_name(path))
                });
            }
            Err(e) => {
                if !path.exists() {
                    self.project.forget(path);
                }
                self.message = Some(e);
            }
        }
    }

    /// Save to `path` (`.odtf` added if missing): it becomes the project's file.
    pub fn save_project_to(&mut self, path: &Path) -> Result<PathBuf, String> {
        let path = if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(EXT))
        {
            path.to_path_buf()
        } else {
            path.with_extension(EXT)
        };
        let embed = if self.project.embed {
            Embed::All
        } else {
            Embed::Needed
        };
        let f = self.project_file(path.parent(), embed)?;
        let text = serde_json::to_string_pretty(&f).map_err(|e| e.to_string())?;
        write_atomic(&path, text.as_bytes())?;
        self.project.path = Some(path.clone());
        self.project.remember(&path);
        self.project.mark_saved(self.fingerprint());
        self.project.clear_recovery();
        self.message = Some(format!("Saved {}.", file_name(&path)));
        Ok(path)
    }

    /// Write the recovery file to `dir` (one file, replaced each time).
    /// `background`: write on a thread (the UI never waits on the disk).
    pub fn write_recovery(&mut self, dir: &Path, background: bool) {
        self.project.last_autosave = Instant::now();
        let folder = self.project.path.as_ref().and_then(|p| p.parent());
        let mut later = self.project_file_later(folder, Embed::Needed);
        later.file.recovered_from = self.project.path.clone();
        let path = dir.join(RECOVERY_FILE);
        self.project.recovery_written = true;
        // PNG-encoding embedded images and the JSON can take a while: off
        // the UI thread when asked.
        let write = move || -> Result<(), String> {
            let f = later.finish()?;
            let text = serde_json::to_string(&f).map_err(|e| e.to_string())?;
            write_atomic(&path, text.as_bytes())
        };
        if background {
            std::thread::spawn(write);
        } else {
            let _ = write();
        }
    }

    /// Bring back the work from the recovery file (still unsaved).
    pub fn restore_recovery(&mut self) {
        let Some(r) = self.project.recovery.take() else {
            return;
        };
        let from = r.file.recovered_from.clone();
        self.load_project(r.file, from.as_ref().and_then(|p| p.parent()));
        self.project.path = from;
        self.project.saved = None;
        self.message = Some("Restored unsaved work.".into());
    }

    pub fn discard_recovery(&mut self) {
        self.project.recovery = None;
        self.project.clear_recovery();
    }

    /// Relink: look for the missing images by file name in `folder` (and
    /// below). Found ones go back on the sheet where they were.
    pub fn relink_in(&mut self, folder: &Path) -> usize {
        let names: Vec<String> = self
            .project
            .relink
            .iter()
            .map(|m| m.item.file_name())
            .collect();
        let found = find_files(folder, &names);
        let mut missing = std::mem::take(&mut self.project.relink);
        missing.sort_by_key(|m| m.index);
        let mut relinked = 0;
        for m in missing {
            let hit = found
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(&m.item.file_name()))
                .map(|(_, p)| p.clone());
            let loaded = hit.and_then(|p| crate::load_artwork(&p).ok().map(|a| (a, p)));
            match loaded {
                Some((art, p)) => {
                    self.place_loaded(&m.item, art, Some(p), Some(m.index));
                    relinked += 1;
                }
                None => self.project.relink.push(m),
            }
        }
        if relinked > 0 {
            self.selection.clear();
            self.refresh_all();
            self.sync_fields();
        }
        let left = self.project.relink.len();
        let note = match (relinked, left) {
            (0, _) => format!("No missing image was found in {}.", file_name(folder)),
            (n, 0) => format!("Relinked {n} image(s)."),
            (n, l) => format!("Relinked {n} image(s); {l} still missing."),
        };
        if left == 0 {
            self.message = Some(note);
            self.project.relink_note = None;
        } else {
            self.project.relink_note = Some(note);
        }
        relinked
    }

    /// Give up on the images still missing (their items are dropped).
    pub fn drop_missing(&mut self) {
        let n = self.project.relink.len();
        self.project.relink.clear();
        self.project.relink_note = None;
        if n > 0 {
            self.message = Some(format!("Removed {n} item(s) whose image is missing."));
        }
    }
}

/// Files under `root` (depth-first, bounded) whose names are in `names`
/// (case-insensitive): (name as wanted, path). The first match wins.
pub fn find_files(root: &Path, names: &[String]) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    let mut budget = SEARCH_BUDGET;
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut subdirs = Vec::new();
        for e in rd.flatten() {
            if budget == 0 {
                return out;
            }
            budget -= 1;
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            if p.is_dir() {
                if depth < SEARCH_DEPTH {
                    subdirs.push(p);
                }
            } else if let Some(want) = names.iter().find(|n| n.eq_ignore_ascii_case(&name))
                && !out.iter().any(|(n, _)| n.eq_ignore_ascii_case(want))
            {
                out.push((want.clone(), p));
            }
        }
        subdirs.sort();
        stack.extend(subdirs.into_iter().rev().map(|d| (d, depth + 1)));
    }
    out
}

/// A state holding `f`'s sheet, for the print pipeline only (the job
/// queue makes a saved job's print input from it): items placed as saved,
/// nothing processed or previewed. Fails when an image can't be found.
pub fn scratch_state(f: ProjectFile) -> Result<State, String> {
    scratch_state_in(f, None)
}

/// [`scratch_state`] for a project file in `dir` (its relative image paths
/// resolve against it).
pub fn scratch_state_in(f: ProjectFile, dir: Option<&Path>) -> Result<State, String> {
    let mut t = State {
        media: f.sheet.media,
        spacing_mm: f.sheet.spacing_mm,
        print: f.sheet.print,
        sheet_printer: f.sheet.printer.clone(),
        ..State::default()
    };
    t.refresh_roll();
    f.sheet.color.apply(&mut t.color);
    for itf in &f.items {
        let Some((art, path)) = itf.source(dir) else {
            return Err(format!(
                "“{}” can't be found any more: open the job from the history to relink it.",
                itf.file_name()
            ));
        };
        t.place_loaded(itf, art, path, None);
    }
    Ok(t)
}

// ── commands (menus, keys, dialogs) ───────────────────────────────────

/// Run `after` now, or ask about unsaved changes first.
pub fn guard(s: &mut State, tx: &mut Tx, after: After) {
    if s.is_dirty() {
        s.project.prompt = Some(after);
    } else {
        proceed(s, tx, after);
    }
}

/// Carry on with what was waiting for the unsaved-changes question.
pub fn proceed(s: &mut State, tx: &mut Tx, after: After) {
    s.project.prompt = None;
    match after {
        After::New => s.new_project(),
        After::Open => open_dialog(tx),
        After::OpenPath(p) => s.open_project(&p),
        After::OpenJob(id) => s.open_history_now(id),
        After::Close => {
            s.project.discarding = true;
            tx.close_window();
        }
        After::Quit => {
            s.project.discarding = true;
            tx.quit();
        }
        After::RestartToUpdate => {
            s.update_restart = true;
            s.project.discarding = true;
            tx.quit();
        }
    }
}

/// The question's "Save": save, then carry on.
pub fn save_then(s: &mut State, tx: &mut Tx, after: Option<After>) {
    s.project.prompt = None;
    match s.project.path.clone() {
        Some(p) => match s.save_project_to(&p) {
            Ok(_) => {
                if let Some(a) = after {
                    proceed(s, tx, a);
                }
            }
            Err(e) => s.message = Some(e),
        },
        None => save_as_dialog(s, tx, after),
    }
}

/// File → Save As… (then `after`, if the save went through).
pub fn save_as_dialog(s: &State, tx: &mut Tx, after: Option<After>) {
    let options = FileDialogOptions {
        title: "Save project".into(),
        directory: s
            .project
            .path
            .as_ref()
            .and_then(|p| p.parent())
            .map(Path::to_path_buf),
        file_name: Some(format!("{}.{EXT}", s.project_name())),
        filters: vec![("OpenDTF project".into(), vec![EXT.into()])],
        ..Default::default()
    };
    tx.save_file(options, move |s: &mut State, result, tx| match result {
        Ok(Some(p)) => match s.save_project_to(&p) {
            Ok(_) => {
                if let Some(a) = after {
                    proceed(s, tx, a);
                }
            }
            Err(e) => s.message = Some(e),
        },
        Ok(None) => {}
        Err(e) => s.message = Some(format!("Save dialog failed: {e}")),
    });
}

/// The Open project dialog (no unsaved-changes check: see [`guard`]).
pub fn open_dialog(tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Open project".into(),
        filters: vec![("OpenDTF project".into(), vec![EXT.into()])],
        ..Default::default()
    };
    tx.open_file(options, |s: &mut State, result, _| match result {
        Ok(Some(p)) => s.open_project(&p),
        Ok(None) => {}
        Err(e) => s.message = Some(format!("Open dialog failed: {e}")),
    });
}

/// Relink → "Search folder…".
pub fn relink_dialog(tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Search a folder for the missing images".into(),
        ..Default::default()
    };
    tx.open_folder(options, |s: &mut State, result, _| match result {
        Ok(Some(dir)) => {
            s.relink_in(&dir);
        }
        Ok(None) => {}
        Err(e) => s.message = Some(format!("Folder dialog failed: {e}")),
    });
}

/// Every poll: keep the window title current, autosave the recovery file
/// while there are unsaved changes, and remove it once there are none.
pub fn tick(s: &mut State, tx: &mut Tx) -> bool {
    // One dirty check per poll, shared with the title and the view (a
    // handler always runs another poll before the view is built).
    s.project.poll_gen += 1;
    let dirty = s.is_dirty();
    s.project.dirty_at.set(Some((s.project.poll_gen, dirty)));
    let title = s.window_title();
    if title != s.project.title {
        tx.set_title(title.clone());
        s.project.title = title;
    }
    if let Some(dir) = s.project.dir.clone() {
        let every = s.prefs.prefs.autosave();
        if dirty && every.is_some_and(|e| s.project.last_autosave.elapsed() >= e) {
            s.write_recovery(&dir, true);
        } else if !dirty && s.project.recovery_written {
            s.project.clear_recovery();
        }
    }
    false
}

/// Wake the app now and then so autosave runs while nothing else happens.
pub fn spawn_ticker(wake: rune::Waker) {
    let _ = std::thread::Builder::new()
        .name("opendtf-autosave".into())
        .spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(30));
                wake();
            }
        });
}

pub fn on_close_request(s: &mut State, _: &mut Tx) -> CloseResponse {
    if s.project.discarding || !s.is_dirty() {
        CloseResponse::Close
    } else {
        s.project.prompt = Some(After::Close);
        CloseResponse::Defer
    }
}

pub fn on_quit_request(s: &mut State, _: &mut Tx) -> QuitResponse {
    if s.project.discarding || !s.is_dirty() {
        QuitResponse::Quit
    } else {
        s.project.prompt = Some(After::Quit);
        QuitResponse::Defer
    }
}

/// A clean exit leaves no recovery file behind.
pub fn on_quit(s: &mut State, _: &mut Tx) {
    // Where the window is now, for the next launch.
    s.save_placement(true);
    // A print still running: keep its pass count for the next session.
    let live = s.passes_since_clean();
    if live != s.prefs.prefs.passes_since_clean {
        s.set_prefs(|p| p.passes_since_clean = live);
    }
    s.project.clear_recovery();
    // The queue's last writes reach the disk before the app goes.
    s.jobs.flush();
    // A downloaded, verified update installs now (never while the printer
    // or the queue is busy): its helper waits for the app to end.
    s.install_update_on_quit();
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::scenes;
    use opendtf_protocol::weave::WhiteVolume;

    /// A fresh, empty folder under the system temp dir.
    pub fn temp_dir(tag: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let d = std::env::temp_dir().join(format!(
            "opendtf-test-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn test_image(w: u32, h: u32, seed: u8) -> RgbaImage {
        RgbaImage::from_fn(w, h, |x, y| {
            image::Rgba([
                (x * 7) as u8 ^ seed,
                (y * 5) as u8,
                seed,
                if (x + y) % 9 == 0 { 0 } else { 255 },
            ])
        })
    }

    /// A sheet with two image files (one rotated, cropped and halftoned),
    /// a text item and an in-memory item, with non-default settings.
    fn sample(dir: &Path) -> State {
        let art = dir.join("art");
        std::fs::create_dir_all(&art).unwrap();
        test_image(60, 40, 1).save(art.join("one.png")).unwrap();
        test_image(30, 50, 2).save(art.join("two.png")).unwrap();
        let mut s = State::default();
        s.add(&[art.join("one.png"), art.join("two.png")]);
        s.items[0].x_mm = 12.5;
        s.items[0].w_mm = 80.0;
        s.items[0].edits.rotate_cw();
        s.items[0].edits.crop = Some([0.1, 0.2, 0.5, 0.6]);
        s.items[0].edits.adjust.saturation = 25.0;
        s.items[1].halftone = Some(ArtHalftone::default());
        s.items[1].dots_pinned = true;
        s.items[1].edits.remove_bg = Some(Default::default());
        s.text.text = "Hi".into();
        s.text_edit = rune::TextEdit::new("Hi");
        s.add_text();
        s.items
            .push(Item::new("memory", test_image(16, 16, 3), 20.0));
        s.set_media(|m| {
            m.kind = crate::media::MediaKind::Sheet;
            m.sheet_preset = 0;
            m.landscape = true;
        });
        s.spacing_mm = 7.0;
        s.set_print(|p| {
            p.white_mode = 2;
            p.inflate_px = -12;
            p.ink_volume = [5, -5, 10, 0];
            p.white_volume = WhiteVolume::Double;
            p.mirror = false;
            // The printer's print start (sheets follow it; see below).
            p.margin_mm = 105.0;
            p.feather = opendtf_protocol::weave::WeaveStep::Fine;
            p.direction = opendtf_protocol::weave::PrintDirection::Unidirectional;
            p.auto_cut = true;
        });
        s.color.intent = Intent::Saturation;
        s.color.bpc = false;
        s
    }

    /// Everything a project stores, from a state (embedded images aside).
    fn stored(s: &State) -> ProjectFile {
        let mut f = s.project_file(None, Embed::Never).unwrap();
        for it in &mut f.items {
            it.path = None; // compared separately: relinking changes it
        }
        f
    }

    #[test]
    fn color_chain_is_saved_and_old_files_get_the_reference_route() {
        // A project from before the reference chain gets today's default:
        // the reference route (the printer profile alone until a reference
        // is loaded).
        let old: ColorFile =
            serde_json::from_str(r#"{"source": "srgb", "intent": "perceptual"}"#).unwrap();
        assert_eq!(old.chain, "reference");
        assert!(old.reference_file.is_none());
        let mut c = crate::color::ColorSettings::new();
        c.use_reference = false;
        old.apply(&mut c);
        assert!(c.use_reference && c.reference.is_none());

        let mut c = crate::color::ColorSettings::new();
        c.use_reference = true;
        c.variant = Intent::RelativeColorimetric;
        let f = ColorFile::of(&c);
        assert_eq!(f.chain, "reference");
        assert_eq!(f.variant, "relative-colorimetric");
        let back: ColorFile = serde_json::from_str(&serde_json::to_string(&f).unwrap()).unwrap();
        let mut d = crate::color::ColorSettings::new();
        back.apply(&mut d);
        assert!(d.use_reference);
        assert_eq!(d.variant, Intent::RelativeColorimetric);
    }

    #[test]
    fn old_print_settings_load_with_the_new_defaults() {
        use opendtf_protocol::weave::{PrintDirection, WeaveStep};
        // Before CAPTURE009: feather was a 0–100 number (not applied), no
        // direction or cutter fields.
        let old: crate::Print =
            serde_json::from_str(r#"{"mirror": false, "feather": 70}"#).unwrap();
        assert_eq!(old.feather, WeaveStep::Standard);
        assert_eq!(old.direction, PrintDirection::Bidirectional);
        assert!(!old.auto_cut && !old.mirror);
        let p: crate::Print = serde_json::from_str(r#"{"feather": 85}"#).unwrap();
        assert_eq!(p.feather, WeaveStep::Standard, "no in-between values");
        let p: crate::Print = serde_json::from_str(r#"{"feather": 100}"#).unwrap();
        assert_eq!(p.feather, WeaveStep::Fine);
        let p: crate::Print =
            serde_json::from_str(r#"{"feather": "fine", "direction": "uni"}"#).unwrap();
        assert_eq!(
            (p.feather, p.direction),
            (WeaveStep::Fine, PrintDirection::Unidirectional)
        );
        assert!(serde_json::from_str::<crate::Print>(r#"{"direction": "diagonal"}"#).is_err());
        // Print speed: older files have none (High).
        use opendtf_protocol::pass::PrintSpeed;
        assert_eq!(old.speed, PrintSpeed::High);
        let p: crate::Print = serde_json::from_str(r#"{"speed": "low"}"#).unwrap();
        assert_eq!(p.speed, PrintSpeed::Low);
        let q = crate::Print {
            speed: PrintSpeed::Medium,
            ..Default::default()
        };
        let text = serde_json::to_string(&q).unwrap();
        assert!(text.contains("\"speed\":\"medium\""), "{text}");
        assert_eq!(serde_json::from_str::<crate::Print>(&text).unwrap(), q);
        assert!(serde_json::from_str::<crate::Print>(r#"{"speed": "turbo"}"#).is_err());
        assert_eq!(q.weave().speed, PrintSpeed::Medium);
    }

    #[test]
    fn round_trip_restores_the_same_state() {
        let dir = temp_dir("round-trip");
        let mut s = sample(&dir);
        let path = s.save_project_to(&dir.join("sheet")).unwrap();
        assert_eq!(path.extension().unwrap(), "odtf");
        assert!(!s.is_dirty(), "just saved");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("\"format\": \"opendtf-project\""),
            "readable JSON"
        );
        assert!(
            text.contains("\"relative_path\": \"art/one.png\""),
            "{text}"
        );
        assert!(text.contains("\"white_volume\": \"double\""));
        assert!(text.contains("\"feather\": 100"), "{text}");
        assert!(text.contains("\"direction\": \"uni\""));
        assert!(text.contains("\"auto_cut\": true"));
        // Linked: only the in-memory item is embedded.
        let f = parse(&text).unwrap();
        let embedded: Vec<bool> = f.items.iter().map(|i| i.embedded.is_some()).collect();
        // Only a hand-set Dots from is written; absent reads as auto.
        let pinned: Vec<bool> = f.items.iter().map(|i| i.dots_pinned).collect();
        assert_eq!(pinned, [false, true, false, false]);
        assert_eq!(text.matches("dots_pinned").count(), 1, "{text}");
        assert_eq!(embedded, [false, false, false, true]);

        let mut t = State::default();
        t.open_project(&path);
        assert!(t.project.relink.is_empty());
        assert_eq!(stored(&t), stored(&s));
        assert_eq!(t.items.len(), 4);
        for (a, b) in s.items.iter().zip(&t.items) {
            assert_eq!(a.path, b.path);
            assert_eq!(*a.source, *b.source, "{}", a.name);
            assert_eq!((a.edits, a.halftone), (b.edits, b.halftone));
            assert_eq!(a.dots_pinned, b.dots_pinned, "{}", a.name);
        }
        assert_eq!(t.media, s.media);
        assert_eq!(t.print, s.print);
        assert_eq!(t.color.intent, Intent::Saturation);
        assert_eq!(t.sheet_printer, None, "M1630 by default");
        assert!(!t.is_dirty(), "a freshly opened project is clean");
        assert_eq!(t.project_name(), "sheet");
        // Any edit makes it dirty; saving clears it.
        t.items[1].x_mm += 1.0;
        assert!(t.is_dirty());
        assert!(t.window_title().contains("• edited"));
        t.save_project_to(&path).unwrap();
        assert!(!t.is_dirty());
        // Settings count too.
        t.set_print(|p| p.mirror = !p.mirror);
        assert!(t.is_dirty());
        // A sheet saved with another print start opens at the printer's:
        // the print start is a printer setting (Settings › Printers ›
        // Calibration), not the sheet's.
        let mut f = s.project_file(None, Embed::Never).unwrap();
        f.sheet.print.margin_mm = 80.0;
        s.load_project(f, None);
        assert_eq!(s.print.margin_mm, s.prefs.prefs.margin_mm);
    }

    #[test]
    fn edited_items_print_the_same_after_a_round_trip() {
        let dir = temp_dir("print-same");
        let mut s = sample(&dir);
        scenes::render_all_now(&mut s);
        let path = s.save_project_to(&dir.join("p.odtf")).unwrap();
        let mut t = State::default();
        t.open_project(&path);
        scenes::render_all_now(&mut t);
        for (a, b) in s.items.iter().zip(&t.items) {
            assert_eq!(*a.image, *b.image, "{} working image", a.name);
        }
    }

    #[test]
    fn embedded_projects_open_without_their_files() {
        let dir = temp_dir("embedded");
        let mut s = sample(&dir);
        s.project.embed = true;
        let path = s.save_project_to(&dir.join("embedded.odtf")).unwrap();
        let f = read(&path).unwrap();
        assert!(f.embed_images);
        assert!(f.items.iter().all(|i| i.embedded.is_some()));
        // The images are gone: the embedded copies stand in, no relink.
        std::fs::remove_dir_all(dir.join("art")).unwrap();
        let mut t = State::default();
        t.open_project(&path);
        assert!(t.project.relink.is_empty());
        assert_eq!(t.items.len(), 4);
        assert_eq!(*t.items[0].source, *s.items[0].source);
        assert!(t.project.embed);
        // Saved again, the copies stay (their files are still gone).
        let again = t.save_project_to(&dir.join("again.odtf")).unwrap();
        t.project.embed = false;
        let f = read(&again).unwrap();
        assert!(f.items[..2].iter().all(|i| i.embedded.is_some()));
    }

    #[test]
    fn linked_projects_follow_a_moved_folder_and_relink_missing_images() {
        let dir = temp_dir("linked");
        let mut s = sample(&dir);
        let path = s.save_project_to(&dir.join("linked.odtf")).unwrap();
        // Move the whole folder: absolute paths break, relative ones work.
        let moved = temp_dir("linked-moved");
        std::fs::rename(dir.join("art"), moved.join("art")).unwrap();
        std::fs::rename(&path, moved.join("linked.odtf")).unwrap();
        let mut t = State::default();
        t.open_project(&moved.join("linked.odtf"));
        assert!(t.project.relink.is_empty());
        assert_eq!(
            t.items[0].path.as_deref(),
            Some(&*moved.join("art/one.png"))
        );

        // Now lose the images: two items wait for a relink.
        let elsewhere = temp_dir("linked-elsewhere");
        std::fs::create_dir_all(elsewhere.join("deep/er")).unwrap();
        std::fs::rename(moved.join("art/one.png"), elsewhere.join("deep/er/ONE.png")).unwrap();
        std::fs::rename(moved.join("art/two.png"), elsewhere.join("two.png")).unwrap();
        let mut u = State::default();
        u.open_project(&moved.join("linked.odtf"));
        assert_eq!(u.project.relink.len(), 2);
        assert_eq!(u.items.len(), 2, "text + in-memory items still open");
        assert!(u.project.dialog_open());
        assert!(!u.is_dirty());
        // Search a folder: found by name (any case, any depth), put back in place.
        assert_eq!(u.relink_in(&elsewhere), 2);
        assert!(u.project.relink.is_empty() && !u.project.dialog_open());
        assert_eq!(u.items.len(), 4);
        assert_eq!(u.items[0].name, "one.png");
        assert_eq!(u.items[1].name, "two.png");
        assert_eq!(
            u.items[0].path.as_deref(),
            Some(&*elsewhere.join("deep/er/ONE.png"))
        );
        assert_eq!(stored(&u).items[0], stored(&s).items[0]);
        assert!(u.is_dirty(), "relinked paths are worth saving");

        // Not found: stays listed; "Remove" drops them.
        let mut v = State::default();
        std::fs::remove_file(elsewhere.join("two.png")).unwrap();
        std::fs::remove_file(elsewhere.join("deep/er/ONE.png")).unwrap();
        v.open_project(&moved.join("linked.odtf"));
        assert_eq!(v.relink_in(&elsewhere), 0);
        assert_eq!(v.project.relink.len(), 2);
        assert!(v.project.relink_note.is_some());
        v.drop_missing();
        assert!(!v.project.dialog_open());
        assert_eq!(v.items.len(), 2);
    }

    #[test]
    fn recovery_restores_unsaved_work_and_keeps_one_file() {
        let dir = temp_dir("recovery");
        let store = dir.join("support");
        let mut s = sample(&dir);
        let path = s.save_project_to(&dir.join("work.odtf")).unwrap();
        s.items[0].x_mm = 33.0;
        assert!(s.is_dirty());
        s.write_recovery(&store, false);
        s.items[0].x_mm = 44.0;
        s.write_recovery(&store, false);
        let files: Vec<_> = std::fs::read_dir(&store).unwrap().flatten().collect();
        assert_eq!(files.len(), 1, "only the latest recovery file is kept");

        // Next launch: offered, restored as unsaved work of the same project.
        let mut t = State::default();
        t.project.open_store(&store);
        assert!(t.project.dialog_open());
        t.restore_recovery();
        assert_eq!(t.items.len(), 4);
        assert_eq!(t.items[0].x_mm, 44.0);
        assert_eq!(t.project.path.as_deref(), Some(&*path));
        assert!(t.is_dirty(), "recovered work is unsaved until saved");
        // Saving removes the recovery file.
        t.save_project_to(&path).unwrap();
        assert!(!store.join(RECOVERY_FILE).exists());
        assert!(find_recovery(&store).is_none());

        // Discard removes it too; a broken one is ignored and removed.
        s.write_recovery(&store, false);
        let mut u = State::default();
        u.project.open_store(&store);
        u.discard_recovery();
        assert!(!store.join(RECOVERY_FILE).exists() && !u.project.dialog_open());
        std::fs::write(store.join(RECOVERY_FILE), "garbage").unwrap();
        assert!(find_recovery(&store).is_none());
        assert!(!store.join(RECOVERY_FILE).exists());
    }

    #[test]
    fn recent_projects_keep_the_last_ten_newest_first() {
        let dir = temp_dir("recent");
        let mut s = Session::default();
        s.open_store(&dir);
        for i in 0..12 {
            s.remember(Path::new(&format!("/p/{i}.odtf")));
        }
        s.remember(Path::new("/p/5.odtf"));
        assert_eq!(s.recent.len(), RECENT_MAX);
        assert_eq!(s.recent[0], Path::new("/p/5.odtf"));
        assert_eq!(s.recent[1], Path::new("/p/11.odtf"));
        assert_eq!(load_recent(&dir), s.recent, "stored next to the settings");
    }

    #[test]
    fn new_resets_and_untitled_empty_sheets_are_clean() {
        let dir = temp_dir("new");
        let mut s = State::default();
        assert!(!s.is_dirty());
        s.set_print(|p| p.mirror = false);
        assert!(!s.is_dirty(), "nothing on an untitled sheet to lose");
        s = sample(&dir);
        assert!(s.is_dirty());
        s.new_project();
        assert!(s.items.is_empty() && !s.is_dirty() && s.project.path.is_none());
        assert!(
            !s.print.mirror,
            "print settings carry over to the new sheet"
        );
    }

    #[test]
    fn files_from_newer_versions_and_other_formats_are_refused() {
        let f = State::default().project_file(None, Embed::Never).unwrap();
        let mut v = serde_json::to_value(&f).unwrap();
        assert!(parse(&v.to_string()).is_ok());
        v["version"] = (VERSION + 1).into();
        assert!(parse(&v.to_string()).unwrap_err().contains("newer"));
        v["version"] = VERSION.into();
        v["format"] = "something".into();
        assert!(parse(&v.to_string()).is_err());
        // Missing fields take their defaults (older or hand-written files).
        let min = parse(r#"{"format":"opendtf-project","version":1}"#).unwrap();
        assert_eq!(min.sheet.print, Print::default());
        assert!(min.items.is_empty());
    }

    #[test]
    fn relative_paths() {
        let r = |a: &str, b: &str| relative_path(Path::new(a), Path::new(b));
        assert_eq!(r("/a/b", "/a/b/c/d.png").as_deref(), Some("c/d.png"));
        assert_eq!(r("/a/b", "/a/x/d.png").as_deref(), Some("../x/d.png"));
    }

    /// A project saved when the halftone and the knockout had a screen each
    /// (and "grid" meant square dots) opens with one screen: the halftone's.
    #[test]
    fn an_old_project_with_two_screens_opens_with_one() {
        use opendtf_rip::art_halftone::Pattern;
        use opendtf_rip::knockout::Screen;
        let png = png_b64(&RgbaImage::from_pixel(
            40,
            20,
            image::Rgba([90, 90, 90, 255]),
        ))
        .unwrap();
        let text = format!(
            r#"{{"format": "opendtf-project", "version": 1, "items": [{{
                "name": "old.png", "size_px": [40, 20], "x_mm": 0, "y_mm": 0, "w_mm": 40,
                "embedded": {{"png": "{png}"}},
                "edits": {{"knockout": {{"garment": [0, 0, 0], "start": 0.1, "end": 0.4,
                    "screen": {{"kind": "halftone", "pattern": "grid", "lpi": 25.0, "angle_deg": 45.0}},
                    "px_per_inch": 25.4}}}},
                "halftone": {{"pattern": "lines", "lpi": 40.0, "angle_deg": 10.0,
                    "knockout": true, "px_per_inch": 25.4, "from_light": true}}
            }}, {{
                "name": "ko.png", "size_px": [40, 20], "x_mm": 0, "y_mm": 30, "w_mm": 40,
                "embedded": {{"png": "{png}"}},
                "edits": {{"knockout": {{"garment": [255, 255, 255],
                    "screen": {{"kind": "halftone", "pattern": "grid", "lpi": 25.0, "angle_deg": 45.0}}}}}}
            }}]}}"#
        );
        let t = scratch_state(parse(&text).unwrap()).unwrap();
        let both = &t.items[0];
        assert_eq!(crate::look::Look::of(both), crate::look::Look::Both);
        assert_eq!(
            both.edits.knockout.unwrap().screen,
            Screen::Halftone {
                pattern: Pattern::Lines,
                lpi: 40.0,
                angle_deg: 10.0
            }
        );
        let h = both.halftone.unwrap();
        assert!(!h.fm && h.curve.is_linear());
        // Knockout only keeps its own fade; the old "grid" is square dots.
        assert_eq!(
            t.items[1].edits.knockout.unwrap().screen,
            Screen::Halftone {
                pattern: Pattern::Square,
                lpi: 25.0,
                angle_deg: 45.0
            }
        );
    }
}
