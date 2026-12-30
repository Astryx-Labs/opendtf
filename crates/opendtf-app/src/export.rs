//! File › Export…: designs and gang sheets as files for other printers,
//! RIPs and DTF transfer vendors.
//!
//! The receiving RIP does the printer-specific work (white underbase, ICC),
//! so an export is composite RGB (sRGB) on a transparent background with
//! halftones and knockouts baked in exactly as the M1630 would print them:
//! each design's working image (the same one the print path uses, edits
//! still pending finished first) through the RIP's artwork stage
//! ([`opendtf_rip::export`]). Nothing here needs a printer.
//!
//! Two modes: the selected design(s), at their sheet size (one file, or one
//! file each into a folder), or every design on the sheet as one gang sheet,
//! re-nested for the vendor's sheet width with the shape-aware nester. The
//! re-nest is the export's own layout: the print sheet and its undo history
//! are left alone.
//!
//! The plan (layout, preview, vendor check) is made off the UI thread when
//! the dialog opens or a setting changes; the file is written off it too, a
//! band of rows at a time, to a temporary file renamed into place.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Instant;

use image::RgbaImage;
use opendtf_rip::export::{self as rip_export, Canvas, Format, Placement};
use rune::{Latest, Pixels};
use rune_kit::NumberFieldState;
use serde::{Deserialize, Serialize};

use crate::gang::{Layout, Turns};
use crate::{Pending, State, Tool, print};

/// The resolution a design should have at its print size.
pub const MIN_DPI: f32 = 300.0;
/// Lines thinner than this (and at least
/// [`opendtf_rip::export::MIN_RUN_MM`] long, or most of a design's ink) may
/// not transfer or last in the wash.
pub const MIN_LINE_MM: f32 = 0.3;
/// Resolution choices, in the order the dialog shows them.
pub const DPIS: [u32; 3] = [300, 150, 600];
/// Gang sheet widths, inches (and Custom).
pub const SHEET_INCHES: [f32; 3] = [13.0, 22.0, 24.0];
/// Spacing choices, inches.
pub const GAPS_IN: [f32; 3] = [0.125, 0.25, 0.5];
pub const GAP_NAMES: [&str; 3] = ["⅛ in", "¼ in", "½ in"];
/// Longest side of the dialog's preview, px.
const PREVIEW_PX: f32 = 560.0;
/// How often a running export wakes the window to redraw its progress.
const REDRAW: std::time::Duration = std::time::Duration::from_millis(200);

/// What the dialog exports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// The selected design(s) at their sheet size.
    #[default]
    Design,
    /// Every design on the sheet, re-nested into one file.
    Gang,
}

/// The gang sheet's width.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sheet {
    In13,
    #[default]
    In22,
    In24,
    Custom,
}

impl Sheet {
    pub const ALL: [Sheet; 4] = [Sheet::In13, Sheet::In22, Sheet::In24, Sheet::Custom];
    pub fn name(self) -> &'static str {
        match self {
            Sheet::In13 => "13 in",
            Sheet::In22 => "22 in",
            Sheet::In24 => "24 in",
            Sheet::Custom => "Custom",
        }
    }
}

/// The last-used export settings (saved in the preferences).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExportPrefs {
    pub mode: Mode,
    pub format: Format,
    pub dpi: u32,
    /// Selected designs: every one as its own file, into a folder.
    pub each_file: bool,
    pub sheet: Sheet,
    /// The Custom sheet width, mm.
    pub custom_mm: f32,
    /// Spacing between designs on a gang sheet, mm.
    pub gap_mm: f32,
}

impl Default for ExportPrefs {
    fn default() -> Self {
        Self {
            mode: Mode::Design,
            format: Format::Png,
            dpi: 300,
            each_file: false,
            sheet: Sheet::In22,
            custom_mm: 18.0 * 25.4,
            gap_mm: 0.25 * 25.4,
        }
    }
}

impl ExportPrefs {
    /// The gang sheet's width, mm.
    pub fn sheet_mm(&self) -> f32 {
        match self.sheet {
            Sheet::In13 => SHEET_INCHES[0] * 25.4,
            Sheet::In22 => SHEET_INCHES[1] * 25.4,
            Sheet::In24 => SHEET_INCHES[2] * 25.4,
            Sheet::Custom => self.custom_mm.clamp(25.4, 120.0 * 25.4),
        }
    }
    /// A resolution the dialog offers (old or hand-edited preferences fall back to 300).
    pub fn dpi(&self) -> u32 {
        if DPIS.contains(&self.dpi) {
            self.dpi
        } else {
            300
        }
    }
}

// ── the plan ──────────────────────────────────────────────────────────

/// One design as the export takes it: the print path's item (with edits
/// still to apply) and what the dialog says about it.
#[derive(Clone)]
struct Design {
    /// Index on the sheet.
    idx: usize,
    name: String,
    item: print::SheetItem,
    pending: Option<Pending>,
    /// Halftone or knockout screen: fine dots are intended.
    screened: bool,
}

/// What the worker needs to plan an export (owned: it runs off-thread).
#[derive(Clone)]
struct PlanInput {
    key: PlanKey,
    mode: Mode,
    each_file: bool,
    designs: Vec<Design>,
    sheet_mm: f32,
    stem: String,
    /// The gang sheet's nest (`None` in design mode).
    nest: Option<crate::gang::NestInput>,
}

/// What a plan was made for: a different key means it's out of date.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanKey {
    mode: Mode,
    each_file: bool,
    sheet_mm: u32,
    gap_mm: u32,
    turns: Turns,
    items: Vec<(usize, usize, u32, u32, u32, u32, bool)>,
}

/// One design placed in a file, mm from the file's top-left.
#[derive(Clone)]
pub struct Placed {
    /// Index into the plan's designs.
    pub design: usize,
    pub x_mm: f32,
    pub y_mm: f32,
    pub w_mm: f32,
    pub h_mm: f32,
    /// The working image, fitted to its box and turned as it sits.
    pub image: Arc<RgbaImage>,
    /// A halftone or knockout screen: cut at half coverage on export.
    pub dots: bool,
}

/// One file to write.
#[derive(Clone)]
pub struct FileSpec {
    /// File name without the extension.
    pub stem: String,
    pub w_mm: f32,
    pub h_mm: f32,
    pub items: Vec<Placed>,
}

impl FileSpec {
    /// The file's canvas at `dpi` (pixel positions rounded like the RIP's).
    pub fn canvas(&self, dpi: f32) -> Canvas {
        let to = |mm: f32| ((mm as f64 / 25.4) * dpi as f64).round() as i64;
        let mut c = Canvas::new(
            to(self.w_mm).max(1) as u32,
            to(self.h_mm).max(1) as u32,
            dpi.round() as u32,
        );
        for p in &self.items {
            c.items.push(Placement {
                image: p.image.clone(),
                x: to(p.x_mm),
                y: to(p.y_mm),
                w: to(p.w_mm).max(1) as u32,
                h: to(p.h_mm).max(1) as u32,
                dots: p.dots,
            });
        }
        c
    }
    /// Pixel size at `dpi`.
    pub fn px(&self, dpi: u32) -> (u32, u32) {
        (
            rip_export::px(self.w_mm, dpi),
            rip_export::px(self.h_mm, dpi),
        )
    }
}

/// The sheet's artwork for the system printer, ready to finish off the UI
/// thread.
#[derive(Clone)]
pub struct SheetArtwork(PlanInput);

impl SheetArtwork {
    /// Finish pending edits and lay the designs out as they sit: one file's
    /// worth of artwork, for [`FileSpec::canvas`] at the page setup's dpi.
    pub fn finish(self) -> Option<FileSpec> {
        self.0.run().files.into_iter().next()
    }

    /// The designs where they sit on a `w_mm` × `h_mm` page (the sheet's
    /// own coordinates, from its top-left corner): nothing cropped or
    /// moved, art past the page's edges left to the page's clipping.
    pub fn finish_on_page(self, w_mm: f32, h_mm: f32) -> Option<FileSpec> {
        let x0 = self
            .0
            .designs
            .iter()
            .map(|d| d.item.x_mm)
            .fold(f32::MAX, f32::min);
        let y0 = self
            .0
            .designs
            .iter()
            .map(|d| d.item.y_mm)
            .fold(f32::MAX, f32::min);
        let mut f = self.finish()?;
        for p in &mut f.items {
            p.x_mm += x0;
            p.y_mm += y0;
        }
        f.w_mm = w_mm;
        f.h_mm = h_mm;
        Some(f)
    }
}

/// What the vendor check found in one design's pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Pixelcheck {
    pub white_box: bool,
    pub thin: bool,
}

/// A finished plan.
pub struct Plan {
    pub key: PlanKey,
    /// Names and sheet indices of the designs, in plan order.
    pub designs: Vec<(usize, String)>,
    pub files: Vec<FileSpec>,
    pub checks: Vec<Pixelcheck>,
    /// Designs wider than the gang sheet (sheet indices).
    pub too_wide: Vec<usize>,
    /// The first file at preview size, on a checkerboard.
    pub preview: RgbaImage,
    /// Share of the first file with ink, for the size estimate.
    pub ink: f32,
    pub ms: f32,
}

impl PlanInput {
    fn run(self) -> Plan {
        let t = Instant::now();
        // The working images as the print path has them, pending edits finished.
        let images: Vec<Arc<RgbaImage>> = self
            .designs
            .iter()
            .map(|d| {
                let img = match &d.pending {
                    Some((src, e, h)) => crate::process(src.clone(), *e, *h).out,
                    None => d.item.image.clone(),
                };
                print::fit_image(&img, d.item.w_mm, d.item.h_mm)
            })
            .collect();
        let placed = |i: usize, x: f32, y: f32, turn: u8| {
            let it = &self.designs[i].item;
            let (mut w, mut h) = (it.w_mm, it.h_mm);
            let mut img = images[i].clone();
            for _ in 0..turn % 4 {
                img = Arc::new(image::imageops::rotate90(&*img));
                std::mem::swap(&mut w, &mut h);
            }
            Placed {
                design: i,
                x_mm: x,
                y_mm: y,
                w_mm: w,
                h_mm: h,
                image: img,
                dots: self.designs[i].screened,
            }
        };
        let mut too_wide = Vec::new();
        let files: Vec<FileSpec> = match self.mode {
            Mode::Design if self.each_file => (0..self.designs.len())
                .map(|i| {
                    let p = placed(i, 0.0, 0.0, 0);
                    FileSpec {
                        stem: String::new(),
                        w_mm: p.w_mm,
                        h_mm: p.h_mm,
                        items: vec![p],
                    }
                })
                .collect(),
            Mode::Design => {
                // As they sit on the sheet, cropped to their bounds.
                let x0 = self
                    .designs
                    .iter()
                    .map(|d| d.item.x_mm)
                    .fold(f32::MAX, f32::min);
                let y0 = self
                    .designs
                    .iter()
                    .map(|d| d.item.y_mm)
                    .fold(f32::MAX, f32::min);
                let x1 = self
                    .designs
                    .iter()
                    .map(|d| d.item.x_mm + d.item.w_mm)
                    .fold(f32::MIN, f32::max);
                let y1 = self
                    .designs
                    .iter()
                    .map(|d| d.item.y_mm + d.item.h_mm)
                    .fold(f32::MIN, f32::max);
                let items = (0..self.designs.len())
                    .map(|i| {
                        let it = &self.designs[i].item;
                        placed(i, it.x_mm - x0, it.y_mm - y0, 0)
                    })
                    .collect();
                vec![FileSpec {
                    stem: self.stem.clone(),
                    w_mm: (x1 - x0).max(0.1),
                    h_mm: (y1 - y0).max(0.1),
                    items,
                }]
            }
            Mode::Gang => {
                let layout = self
                    .nest
                    .and_then(|n| n.run(&|_| true))
                    .map(|n| n.layout)
                    .unwrap_or_else(|| Layout {
                        at: vec![Default::default(); self.designs.len()],
                        ..Default::default()
                    });
                let mut items = Vec::new();
                for (i, p) in layout.at.iter().enumerate().take(self.designs.len()) {
                    let pl = placed(i, p.x, p.y, p.turn);
                    if pl.w_mm > self.sheet_mm + 0.01 {
                        too_wide.push(self.designs[i].idx);
                    }
                    items.push(pl);
                }
                let h = items
                    .iter()
                    .map(|p| p.y_mm + p.h_mm)
                    .fold(0.0f32, f32::max)
                    .max(1.0);
                vec![FileSpec {
                    stem: self.stem.clone(),
                    w_mm: self.sheet_mm,
                    h_mm: h,
                    items,
                }]
            }
        };
        // The pixel checks, once per distinct design (copies share them).
        let mut seen: Vec<(*const RgbaImage, u32, u32, Pixelcheck)> = Vec::new();
        let checks = self
            .designs
            .iter()
            .zip(&images)
            .map(|(d, img)| {
                let k = (
                    Arc::as_ptr(img),
                    d.item.w_mm.to_bits(),
                    d.item.h_mm.to_bits(),
                );
                if let Some(c) = seen.iter().find(|s| (s.0, s.1, s.2) == k) {
                    return c.3;
                }
                let c = Pixelcheck {
                    white_box: rip_export::white_box(img),
                    thin: !d.screened
                        && rip_export::thin_parts(img, d.item.w_mm, d.item.h_mm, MIN_LINE_MM)
                            .found(),
                };
                seen.push((k.0, k.1, k.2, c));
                c
            })
            .collect();
        let (preview, ink) = match files.first() {
            Some(f) => preview_of(f),
            None => (RgbaImage::new(1, 1), 0.0),
        };
        Plan {
            key: self.key,
            designs: self
                .designs
                .iter()
                .map(|d| (d.idx, d.name.clone()))
                .collect(),
            files,
            checks,
            too_wide,
            preview,
            ink,
            ms: t.elapsed().as_secs_f32() * 1000.0,
        }
    }
}

/// The file at preview size on a checkerboard, and its share of ink.
fn preview_of(f: &FileSpec) -> (RgbaImage, f32) {
    let dpi = PREVIEW_PX / (f.w_mm.max(f.h_mm) / 25.4);
    let img = f.canvas(dpi).render();
    let mut ink = 0u64;
    let out = RgbaImage::from_fn(img.width(), img.height(), |x, y| {
        let p = img.get_pixel(x, y);
        if p[3] != 0 {
            ink += 1;
            *p
        } else if (x / 8 + y / 8) % 2 == 0 {
            image::Rgba([0xe9, 0xea, 0xec, 255])
        } else {
            image::Rgba([0xc9, 0xcc, 0xd1, 255])
        }
    });
    let n = (img.width() as u64 * img.height() as u64).max(1);
    (out, ink as f32 / n as f32)
}

// ── names ─────────────────────────────────────────────────────────────

/// A safe file name stem: lowercase letters, digits and dashes, at most
/// 60 characters, never empty or a name Windows reserves.
pub fn sanitize(s: &str) -> String {
    let mut out = String::new();
    for ch in s.chars() {
        let c = ch.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() || c == '_' {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let mut out: String = out.trim_matches('-').chars().take(60).collect();
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        out = "design".into();
    }
    const RESERVED: [&str; 22] = [
        "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
        "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
    ];
    if RESERVED.contains(&out.as_str()) {
        out = format!("{out}-design");
    }
    out
}

/// `stem.ext` in `dir`, or `stem-2.ext`, `stem-3.ext`… when that name is
/// taken on disk or by `taken` (names already given in this batch).
pub fn unique_path(dir: &Path, stem: &str, ext: &str, taken: &[PathBuf]) -> PathBuf {
    let mut n = 1;
    loop {
        let name = if n == 1 {
            format!("{stem}.{ext}")
        } else {
            format!("{stem}-{n}.{ext}")
        };
        let p = dir.join(name);
        let clash = taken.iter().any(|t| {
            t.file_name()
                .zip(p.file_name())
                .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
        });
        if !p.exists() && !clash {
            return p;
        }
        n += 1;
    }
}

/// The edits a design's name and caption mention, in words.
fn edit_words(it: &crate::Item) -> Vec<String> {
    let mut v = Vec::new();
    let e = &it.edits;
    if let Some(k) = &e.knockout {
        v.push(format!(
            "knockout to {}",
            crate::look::shirt_name(Some(k.garment)).to_lowercase()
        ));
    }
    if let Some(h) = &it.halftone {
        v.push(if h.fm {
            "FM dots".to_string()
        } else {
            format!("{} {:.0} lpi", h.pattern.name(), h.lpi)
        });
    }
    if e.remove_bg.is_some() {
        v.push("background removed".into());
    }
    if let Some(u) = e.upscale {
        v.push(format!("upscaled {:.2}×", u.factor));
    }
    if e.solid_edges.is_some() {
        v.push("solid edges".into());
    }
    v
}

/// The name stem a design exports as: its file name plus its main edits
/// ("tiger-knockout-black").
pub fn design_stem(it: &crate::Item) -> String {
    let base = match it.name.rsplit_once('.') {
        Some((stem, ext))
            if (1..=5).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric()) =>
        {
            stem.to_string()
        }
        _ => it.name.clone(),
    };
    let mut parts = vec![base];
    if let Some(k) = &it.edits.knockout {
        parts.push(format!(
            "knockout {}",
            crate::look::shirt_name(Some(k.garment))
        ));
    }
    if let Some(h) = &it.halftone {
        parts.push(if h.fm {
            "fm".into()
        } else {
            format!("{} {:.0}lpi", h.pattern.name(), h.lpi)
        });
    }
    sanitize(&parts.join(" "))
}

// ── the dialog's state ───────────────────────────────────────────────

/// A one-click fix a vendor-check line offers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fix {
    /// Open the upscale tool for this item.
    Upscale(usize),
    /// Remove ghost pixels on these designs.
    SolidEdges,
    /// Open Remove background for this item.
    RemoveBg(usize),
}

/// One vendor-check line.
#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    /// `None`: still being checked.
    pub ok: Option<bool>,
    pub text: String,
    /// The one-line fix under it.
    pub hint: Option<String>,
    pub fix: Option<Fix>,
}

impl Check {
    fn ok(text: impl Into<String>) -> Self {
        Self {
            ok: Some(true),
            text: text.into(),
            hint: None,
            fix: None,
        }
    }
    fn warn(text: impl Into<String>, hint: impl Into<String>, fix: Option<Fix>) -> Self {
        Self {
            ok: Some(false),
            text: text.into(),
            hint: Some(hint.into()),
            fix,
        }
    }
    fn pending(text: impl Into<String>) -> Self {
        Self {
            ok: None,
            text: text.into(),
            hint: None,
            fix: None,
        }
    }
}

/// An export being written.
pub struct Running {
    /// 0..=1000 over all files.
    pub progress: Arc<AtomicU32>,
    pub cancel: Arc<AtomicBool>,
    shown: u32,
}

impl Running {
    pub fn fraction(&self) -> f32 {
        self.progress.load(Ordering::Relaxed) as f32 / 1000.0
    }
}

/// The Export dialog.
#[derive(Default)]
pub struct ExportUi {
    pub open: bool,
    /// The custom sheet width field (display units).
    pub custom_field: NumberFieldState,
    plan_job: Latest<Plan>,
    /// The plan last asked for.
    asked: Option<PlanKey>,
    pub plan: Option<Plan>,
    pub preview: Option<Pixels>,
    pub running: Option<Running>,
    write_job: Latest<Result<Vec<PathBuf>, String>>,
    /// The last export's result: the files saved, or what went wrong.
    pub done: Option<Result<Vec<PathBuf>, String>>,
    /// The layers panel's context menu: the item and where it opened.
    pub menu: Option<(usize, rune::PointerPress)>,
}

impl ExportUi {
    pub fn set_waker(&mut self, w: rune::Waker) {
        self.plan_job.set_waker(w.clone());
        self.write_job.set_waker(w);
    }
}

impl State {
    /// "6.00 × 8.59 in" / "152 × 218 mm".
    pub fn fmt_size(&self, w_mm: f32, h_mm: f32) -> String {
        if self.inch {
            format!("{:.2} × {:.2} in", w_mm / 25.4, h_mm / 25.4)
        } else {
            format!("{w_mm:.0} × {h_mm:.0} mm")
        }
    }

    pub fn export_prefs(&self) -> ExportPrefs {
        self.prefs.prefs.export
    }

    /// The designs the dialog exports (sheet indices).
    pub fn export_indices(&self) -> Vec<usize> {
        match self.export_prefs().mode {
            Mode::Gang => (0..self.items.len()).collect(),
            Mode::Design => {
                let mut v: Vec<usize> = self
                    .selection
                    .iter()
                    .copied()
                    .filter(|&i| i < self.items.len())
                    .collect();
                v.sort_unstable();
                v.dedup();
                v
            }
        }
    }

    /// Each selected design gets its own file (more than one selected).
    pub fn export_each(&self) -> bool {
        let p = self.export_prefs();
        p.mode == Mode::Design && p.each_file && self.export_indices().len() > 1
    }

    /// File › Export…: open the dialog (Gang sheet when nothing is selected).
    pub fn open_export(&mut self) {
        if self.items.is_empty() {
            self.message = Some("Add artwork first: there's nothing to export.".into());
            return;
        }
        self.export.open = true;
        self.export.done = None;
        if self.export_indices().is_empty() {
            self.set_export(|p| p.mode = Mode::Gang);
        }
        self.sync_export_field();
        self.refresh_export();
    }

    /// The layers panel's Export…: that design alone.
    pub fn export_item(&mut self, i: usize) {
        if i >= self.items.len() {
            return;
        }
        self.export.menu = None;
        self.select(Some(i));
        self.set_export(|p| p.mode = Mode::Design);
        self.open_export();
    }

    pub fn close_export(&mut self) {
        self.cancel_export();
        self.export.open = false;
        self.export.done = None;
    }

    /// Change the export settings (saved), and plan again.
    pub fn set_export(&mut self, f: impl FnOnce(&mut ExportPrefs)) {
        let before = self.prefs.prefs.export;
        let mut p = before;
        f(&mut p);
        if p != before {
            self.set_prefs(|q| q.export = p);
        }
        self.export.done = None;
        self.refresh_export();
    }

    pub fn sync_export_field(&mut self) {
        let v = self.to_unit(self.export_prefs().custom_mm) as f64;
        if !self.export.custom_field.is_focused() {
            self.export.custom_field.set_value(Some(v));
        }
    }

    pub fn commit_export_width(&mut self, v: Option<f64>) {
        if let Some(v) = v {
            let mm = self.from_unit(v as f32).clamp(25.4, 120.0 * 25.4);
            self.set_export(|p| {
                p.sheet = Sheet::Custom;
                p.custom_mm = mm;
            });
        }
        self.sync_export_field();
    }

    pub(crate) fn export_key(&self) -> PlanKey {
        let p = self.export_prefs();
        PlanKey {
            mode: p.mode,
            each_file: self.export_each(),
            sheet_mm: p.sheet_mm().to_bits(),
            gap_mm: p.gap_mm.to_bits(),
            turns: self.gang.turns,
            items: self
                .export_indices()
                .into_iter()
                .map(|i| {
                    let it = &self.items[i];
                    (
                        i,
                        Arc::as_ptr(&it.source) as usize,
                        it.w_mm.to_bits(),
                        it.h_mm().to_bits(),
                        it.x_mm.to_bits(),
                        it.y_mm.to_bits(),
                        it.stale(),
                    )
                })
                .collect(),
        }
    }

    /// The default file name stem (without the extension).
    pub fn export_stem(&self) -> String {
        let p = self.export_prefs();
        let idx = self.export_indices();
        match p.mode {
            Mode::Design if idx.len() == 1 => design_stem(&self.items[idx[0]]),
            Mode::Design => {
                let proj = self.project_name();
                if proj == "Untitled" {
                    format!("{}-designs", idx.len())
                } else {
                    sanitize(&format!("{proj} designs"))
                }
            }
            Mode::Gang => {
                let w = p.sheet_mm() / 25.4;
                let w = if (w - w.round()).abs() < 0.01 {
                    format!("{:.0}in", w)
                } else {
                    format!("{w:.1}in")
                };
                let proj = self.project_name();
                if proj == "Untitled" {
                    format!("gang-sheet-{w}")
                } else {
                    sanitize(&format!("{proj} gang {w}"))
                }
            }
        }
    }

    /// The designs at sheet indices `idx`, as the print path has them.
    fn export_designs(&self, idx: &[usize]) -> Vec<Design> {
        let jobs = self.sheet_jobs();
        idx.iter()
            .map(|&i| {
                let it = &self.items[i];
                let (item, pending) = jobs[i].clone();
                Design {
                    idx: i,
                    name: it.name.clone(),
                    item,
                    pending,
                    screened: it.halftone.is_some() || it.edits.knockout.is_some(),
                }
            })
            .collect()
    }

    /// The whole sheet for a printer on the computer's own driver: every
    /// design as it sits, cropped to their bounds, with the same images
    /// and baking as File › Export (`None` on an empty sheet). Finish it
    /// off the UI thread ([`SheetArtwork::finish`]): pending edits run there.
    pub fn system_print_artwork(&self) -> Option<SheetArtwork> {
        if self.items.is_empty() {
            return None;
        }
        let idx: Vec<usize> = (0..self.items.len()).collect();
        let stem = match self.project_name() {
            n if n == "Untitled" && idx.len() == 1 => design_stem(&self.items[0]),
            n if n == "Untitled" => format!("{}-designs", idx.len()),
            n => sanitize(&n),
        };
        Some(SheetArtwork(PlanInput {
            key: self.export_key(),
            mode: Mode::Design,
            each_file: false,
            designs: self.export_designs(&idx),
            sheet_mm: self.export_prefs().sheet_mm(),
            stem,
            nest: None,
        }))
    }

    fn export_input(&self) -> PlanInput {
        let p = self.export_prefs();
        let idx = self.export_indices();
        let designs = self.export_designs(&idx);
        let nest = (p.mode == Mode::Gang).then(|| {
            crate::gang::NestInput::for_export(&self.items, p.sheet_mm(), p.gap_mm, self.gang.turns)
        });
        PlanInput {
            key: self.export_key(),
            mode: p.mode,
            each_file: self.export_each(),
            designs,
            sheet_mm: p.sheet_mm(),
            stem: self.export_stem(),
            nest,
        }
    }

    /// Plan again if the settings or the designs changed (off the UI thread).
    pub fn refresh_export(&mut self) {
        if !self.export.open {
            return;
        }
        let key = self.export_key();
        if self.export.asked.as_ref() == Some(&key) {
            return;
        }
        if key.items.is_empty() {
            self.export.asked = Some(key);
            self.export.plan = None;
            self.export.preview = None;
            return;
        }
        let input = self.export_input();
        self.export.asked = Some(key);
        if crate::headless() {
            let plan = input.run();
            self.install_plan(plan);
        } else {
            self.export.plan_job.request(input, PlanInput::run);
        }
    }

    /// Plan now, on this thread (tests, headless scenes).
    #[cfg(test)]
    pub fn export_plan_now(&mut self) {
        self.export.asked = None;
        self.export.plan_job.cancel();
        let input = self.export_input();
        self.export.asked = Some(input.key.clone());
        let plan = input.run();
        self.install_plan(plan);
    }

    fn install_plan(&mut self, plan: Plan) {
        let pv = &plan.preview;
        self.export.preview = Some(Pixels::from_rgba(
            pv.width(),
            pv.height(),
            pv.as_raw().to_vec(),
        ));
        self.export.plan = Some(plan);
    }

    /// The plan, if it is for the current settings.
    pub fn export_plan(&self) -> Option<&Plan> {
        self.export
            .plan
            .as_ref()
            .filter(|p| Some(&p.key) == self.export.asked.as_ref())
    }

    /// Pick up a finished plan or export. True when something changed.
    pub fn poll_export(&mut self) -> bool {
        let mut changed = false;
        if let Some(p) = self.export.plan_job.take() {
            self.install_plan(p);
            changed = true;
        }
        if self.export.open && self.export.asked.as_ref() != Some(&self.export_key()) {
            self.refresh_export();
            changed = true;
        }
        if let Some(r) = self.export.write_job.take() {
            self.export.running = None;
            self.export_done(r);
            changed = true;
        } else if let Some(run) = self.export.running.as_mut() {
            let now = run.progress.load(Ordering::Relaxed);
            changed |= now != run.shown;
            run.shown = now;
        }
        changed
    }

    fn export_done(&mut self, r: Result<Vec<PathBuf>, String>) {
        self.message = Some(match &r {
            Ok(p) if p.len() == 1 => format!("Exported {}.", p[0].display()),
            Ok(p) => format!(
                "Exported {} files to {}.",
                p.len(),
                p.first()
                    .and_then(|f| f.parent())
                    .map(|d| d.display().to_string())
                    .unwrap_or_default()
            ),
            Err(e) => e.clone(),
        });
        self.export.done = Some(r);
    }

    /// The vendor check's lines for the current plan.
    pub fn export_checks(&self) -> Vec<Check> {
        let p = self.export_prefs();
        let idx = self.export_indices();
        let mut out = Vec::new();
        if idx.is_empty() {
            return out;
        }
        let name = |i: usize| self.items[i].name.clone();
        // Resolution at the print size.
        let low: Vec<usize> = idx
            .iter()
            .copied()
            .filter(|&i| self.items[i].dpi() < MIN_DPI - 0.5)
            .collect();
        if low.is_empty() {
            out.push(Check::ok(format!(
                "Every design is {MIN_DPI:.0} ppi or more at its print size"
            )));
        }
        let low = self.distinct_names(low);
        for &i in low.iter().take(3) {
            let it = &self.items[i];
            let dpi = it.dpi();
            let k = dpi / MIN_DPI;
            out.push(Check::warn(
                format!(
                    "{} is {dpi:.0} ppi at {}",
                    name(i),
                    self.fmt_size(it.w_mm, it.h_mm())
                ),
                format!(
                    "At {MIN_DPI:.0} ppi it would be {}. Or upscale it.",
                    self.fmt_size(it.w_mm * k, it.h_mm() * k)
                ),
                (it.vector.is_none()).then_some(Fix::Upscale(i)),
            ));
        }
        if low.len() > 3 {
            out.push(Check::warn(
                format!("{} more designs below {MIN_DPI:.0} ppi", low.len() - 3),
                "Select each one and upscale it, or print it smaller.",
                None,
            ));
        }
        // Semi-transparent (ghost) pixels.
        let semi: Vec<usize> = idx
            .iter()
            .copied()
            .filter(|&i| self.items[i].semi_px > 0)
            .collect();
        let n: u64 = semi.iter().map(|&i| self.items[i].semi_px).sum();
        out.push(if semi.is_empty() {
            Check::ok("No semi-transparent pixels")
        } else {
            Check::warn(
                format!(
                    "{} semi-transparent pixels in {}",
                    crate::thousands(n),
                    if semi.len() == 1 {
                        name(semi[0])
                    } else {
                        format!("{} designs", semi.len())
                    }
                ),
                "They export as solid ink. Make each pixel solid or clear first.",
                Some(Fix::SolidEdges),
            )
        });
        // The checks that need pixels.
        match self.export_plan() {
            None => {
                out.push(Check::pending("Looking for white boxes…"));
                out.push(Check::pending("Looking for thin lines…"));
            }
            Some(plan) => {
                let hit = |f: fn(&Pixelcheck) -> bool| -> Vec<usize> {
                    plan.designs
                        .iter()
                        .zip(&plan.checks)
                        .filter(|(_, c)| f(c))
                        .map(|(d, _)| d.0)
                        .collect()
                };
                let boxed = hit(|c| c.white_box);
                if boxed.is_empty() {
                    out.push(Check::ok("No white box behind a design"));
                }
                let boxed = self.distinct_names(boxed);
                for &i in boxed.iter().take(3) {
                    out.push(Check::warn(
                        format!("{} has a white box behind it", name(i)),
                        "It would print as a white rectangle. Remove the background.",
                        Some(Fix::RemoveBg(i)),
                    ));
                }
                let thin = hit(|c| c.thin);
                if thin.is_empty() {
                    out.push(Check::ok(format!("Nothing thinner than {MIN_LINE_MM} mm")));
                }
                let thin = self.distinct_names(thin);
                for &i in thin.iter().take(3) {
                    out.push(Check::warn(
                        format!("{} has lines thinner than {MIN_LINE_MM} mm", name(i)),
                        "They may not transfer or last in the wash. Thicken them in the design.",
                        None,
                    ));
                }
                if p.mode == Mode::Gang {
                    let gap = gap_name(p.gap_mm);
                    if plan.too_wide.is_empty() {
                        out.push(Check::ok(format!("Designs are at least {gap} apart")));
                    } else {
                        for &i in plan.too_wide.iter().take(3) {
                            out.push(Check::warn(
                                format!(
                                    "{} is wider than the {} sheet",
                                    name(i),
                                    self.fmt_len(p.sheet_mm())
                                ),
                                "Pick a wider sheet or make the design smaller.",
                                None,
                            ));
                        }
                    }
                }
            }
        }
        out
    }

    /// One design per name (copies of a design are one line).
    fn distinct_names(&self, v: Vec<usize>) -> Vec<usize> {
        let mut out: Vec<usize> = Vec::new();
        for i in v {
            if !out
                .iter()
                .any(|&j| self.items[j].name == self.items[i].name)
            {
                out.push(i);
            }
        }
        out
    }

    /// The lines that need a look.
    pub fn export_warnings(&self) -> usize {
        self.export_checks()
            .iter()
            .filter(|c| c.ok == Some(false))
            .count()
    }

    /// The footer's "Saves as tiger.png · about 3 MB".
    pub fn export_summary(&self) -> String {
        let p = self.export_prefs();
        let Some(plan) = self.export_plan() else {
            return "Preparing…".into();
        };
        let dpi = p.dpi();
        let bytes: u64 = plan
            .files
            .iter()
            .map(|f| {
                let (w, h) = f.px(dpi);
                rip_export::estimate_bytes(w, h, plan.ink, p.format)
            })
            .sum();
        let size = fmt_bytes(bytes);
        if plan.files.len() > 1 {
            format!(
                "Saves {} files into a folder · about {size}",
                plan.files.len()
            )
        } else {
            format!(
                "Saves as {}.{} · about {size}",
                self.export_stem(),
                p.format.ext()
            )
        }
    }

    /// A vendor-check fix.
    pub fn export_fix(&mut self, f: Fix) {
        match f {
            Fix::SolidEdges => {
                let idx = self.export_indices();
                self.make_edges_solid_on(&idx);
                self.export.done = None;
            }
            Fix::Upscale(i) => {
                self.close_export();
                self.select(Some(i));
                self.set_tool(Tool::Adjust);
                self.folded.retain(|g| *g != "Resolution");
                self.message = Some(format!(
                    "Upscale {} under Resolution, then export again.",
                    self.items[i].name
                ));
            }
            Fix::RemoveBg(i) => {
                self.close_export();
                self.select(Some(i));
                self.set_tool(Tool::RemoveBg);
                self.message = Some(format!(
                    "Remove the background of {}, then export again.",
                    self.items[i].name
                ));
            }
        }
    }

    /// Export… / Export anyway: ask where, then write in the background.
    pub fn request_export(&mut self, tx: &mut rune::Tx) {
        if self.export.running.is_some() || self.export_plan().is_none() {
            return;
        }
        let p = self.export_prefs();
        let files = self.export_plan().map_or(0, |pl| pl.files.len());
        if files > 1 {
            let options = rune::FileDialogOptions {
                title: "Export designs to a folder".into(),
                ..Default::default()
            };
            tx.open_folder(options, |s: &mut State, result, _| match result {
                Ok(Some(dir)) => s.export_to(&dir, None),
                Ok(None) => {}
                Err(e) => s.message = Some(format!("Folder dialog failed: {e}")),
            });
        } else {
            let ext = p.format.ext();
            let options = rune::FileDialogOptions {
                title: "Export".into(),
                file_name: Some(format!("{}.{ext}", self.export_stem())),
                filters: vec![(
                    format!("{} image", p.format.name()),
                    match p.format {
                        Format::Png => vec!["png".into()],
                        Format::Tiff => vec!["tif".into(), "tiff".into()],
                    },
                )],
                ..Default::default()
            };
            tx.save_file(options, move |s: &mut State, result, _| match result {
                Ok(Some(path)) => {
                    let ok = path.extension().is_some_and(|e| {
                        let e = e.to_string_lossy().to_ascii_lowercase();
                        match p.format {
                            Format::Png => e == "png",
                            Format::Tiff => e == "tif" || e == "tiff",
                        }
                    });
                    let path = if ok { path } else { path.with_extension(ext) };
                    let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
                    s.export_to(&dir, Some(path));
                }
                Ok(None) => {}
                Err(e) => s.message = Some(format!("Save dialog failed: {e}")),
            });
        }
    }

    /// The paths the plan's files go to in `dir` (`single`: the one file's
    /// chosen path).
    pub fn export_paths(&self, dir: &Path, single: Option<PathBuf>) -> Vec<PathBuf> {
        let Some(plan) = self.export_plan() else {
            return Vec::new();
        };
        if let Some(p) = single {
            return vec![p];
        }
        let ext = self.export_prefs().format.ext();
        let mut out: Vec<PathBuf> = Vec::new();
        for (f, (i, _)) in plan.files.iter().zip(&plan.designs) {
            let stem = if f.stem.is_empty() {
                design_stem(&self.items[*i])
            } else {
                f.stem.clone()
            };
            let p = unique_path(dir, &stem, ext, &out);
            out.push(p);
        }
        out
    }

    /// Write the plan's files into `dir` on a worker.
    pub fn export_to(&mut self, dir: &Path, single: Option<PathBuf>) {
        let paths = self.export_paths(dir, single);
        let Some(plan) = self.export_plan() else {
            return;
        };
        let p = self.export_prefs();
        let jobs: Vec<(Canvas, PathBuf)> = plan
            .files
            .iter()
            .zip(paths)
            .map(|(f, path)| (f.canvas(p.dpi() as f32), path))
            .collect();
        let progress = Arc::new(AtomicU32::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        self.export.done = None;
        self.export.running = Some(Running {
            progress: progress.clone(),
            cancel: cancel.clone(),
            shown: 0,
        });
        let wake = self.waker.clone();
        let format = p.format;
        let work = move |jobs: Vec<(Canvas, PathBuf)>| {
            let last = std::sync::Mutex::new(Instant::now());
            let report = |f: f32| {
                progress.store((f * 1000.0) as u32, Ordering::Relaxed);
                if let Some(w) = &wake
                    && let Ok(mut t) = last.lock()
                    && t.elapsed() >= REDRAW
                {
                    *t = Instant::now();
                    w();
                }
                !cancel.load(Ordering::Relaxed)
            };
            write_all(&jobs, format, &report)
        };
        if crate::headless() || cfg!(test) {
            let r = work(jobs);
            self.export.running = None;
            self.export_done(r);
        } else {
            self.export.write_job.request(jobs, work);
        }
    }

    pub fn cancel_export(&mut self) {
        if let Some(r) = self.export.running.take() {
            r.cancel.store(true, Ordering::Relaxed);
            self.export.write_job.cancel();
            self.export.done = Some(Err("Export canceled: nothing was saved.".into()));
        }
    }
}

/// Write every file (atomically), reporting progress over all of them.
pub fn write_all(
    jobs: &[(Canvas, PathBuf)],
    format: Format,
    progress: &dyn Fn(f32) -> bool,
) -> Result<Vec<PathBuf>, String> {
    let total: u64 = jobs.iter().map(|(c, _)| c.raw_bytes()).sum::<u64>().max(1);
    let mut before = 0u64;
    let mut saved = Vec::new();
    for (c, path) in jobs {
        let share = c.raw_bytes();
        let at = before;
        let r = crate::safety::catching(|| {
            crate::project::write_atomic_with(path, |w| {
                rip_export::write(c, format, w, &|f| {
                    progress((at as f64 + f as f64 * share as f64) as f32 / total as f32)
                })
            })
        })
        .unwrap_or_else(|m| Err(format!("The export crashed: {m}")));
        if let Err(e) = r {
            return Err(if progress(before as f32 / total as f32) {
                if saved.is_empty() {
                    e
                } else {
                    format!("{e} ({} files were saved before it.)", saved.len())
                }
            } else {
                "Export canceled: the file being written was not saved.".into()
            });
        }
        saved.push(path.clone());
        before += share;
    }
    Ok(saved)
}

pub fn gap_name(mm: f32) -> String {
    GAPS_IN
        .iter()
        .position(|g| (g * 25.4 - mm).abs() < 0.05)
        .map(|i| GAP_NAMES[i].to_string())
        .unwrap_or_else(|| format!("{:.2} in", mm / 25.4))
}

pub fn fmt_bytes(b: u64) -> String {
    let mb = b as f64 / 1e6;
    if mb < 1.0 {
        "1 MB".into()
    } else if mb < 10.0 {
        format!("{mb:.1} MB")
    } else if mb < 1000.0 {
        format!("{mb:.0} MB")
    } else {
        format!("{:.1} GB", mb / 1000.0)
    }
}

/// Show a saved file in Finder / Explorer / the file manager.
pub fn reveal(path: &Path) {
    let r = if cfg!(target_os = "macos") {
        std::process::Command::new("open")
            .arg("-R")
            .arg(path)
            .spawn()
    } else if cfg!(windows) {
        std::process::Command::new("explorer")
            .arg(format!("/select,{}", path.display()))
            .spawn()
    } else {
        std::process::Command::new("xdg-open")
            .arg(path.parent().unwrap_or(path))
            .spawn()
    };
    if let Err(e) = r {
        crate::support::info(format!("export: couldn't show the file: {e}"));
    }
}

/// "Show in Finder" on macOS, "Show in Explorer" on Windows.
pub fn reveal_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "Show in Finder"
    } else if cfg!(windows) {
        "Show in Explorer"
    } else {
        "Show in folder"
    }
}

/// The caption under the Selected design choice.
pub fn design_caption(s: &State) -> String {
    let idx = s.export_indices();
    match idx.as_slice() {
        [] => "Select a design on the sheet first.".into(),
        [i] => {
            let it = &s.items[*i];
            let words = edit_words(it);
            let head = if words.is_empty() {
                format!("{} as placed.", it.name)
            } else {
                format!("{} with its edits: {}.", it.name, words.join(", "))
            };
            format!(
                "{head} Exports at its sheet size, {}.",
                s.fmt_size(it.w_mm, it.h_mm())
            )
        }
        v if s.export_each() => format!(
            "{} designs, each in its own file at its sheet size, named after the design.",
            v.len()
        ),
        v => format!("{} designs in one file, as they sit on the sheet.", v.len()),
    }
}

// ── headless scenes ──────────────────────────────────────────────────

/// The export dialog on the real order (or the test sheet), Gang sheet.
pub fn scene_gang(s: &mut State) {
    if !crate::scenes::order_sheet(s, true) {
        crate::scenes::scene_sheet_pub(s);
    }
    s.prefs.prefs.export = ExportPrefs {
        mode: Mode::Gang,
        ..Default::default()
    };
    s.select(None);
    crate::scenes::render_all_now(s);
    s.open_export();
    // Render-only: with `OPENDTF_EXPORT_DIR` set, also write the real file.
    if let Some(dir) = std::env::var_os("OPENDTF_EXPORT_DIR") {
        s.export_to(Path::new(&dir), None);
        s.export.done = None;
        s.message = None;
    }
}

/// Selected design, one warning: the macaw at 12 in wide (288 dpi), with
/// Upscale… on its line.
pub fn scene_low_dpi(s: &mut State) {
    if !crate::scenes::order_sheet(s, true) {
        crate::scenes::scene_sheet_pub(s);
    }
    let i = s
        .items
        .iter()
        .position(|it| it.name.starts_with("macaw"))
        .unwrap_or(0);
    // 12 in wide on its own below the rest of the sheet: nothing overlaps.
    let bottom = s
        .items
        .iter()
        .enumerate()
        .filter(|(j, _)| *j != i)
        .map(|(_, it)| it.y_mm + it.h_mm())
        .fold(0.0f32, f32::max);
    s.items[i].w_mm = 12.0 * 25.4;
    s.items[i].x_mm = 0.0;
    s.items[i].y_mm = bottom + s.spacing_mm;
    crate::scenes::render_all_now(s);
    s.select(Some(i));
    s.prefs.prefs.export = ExportPrefs::default();
    s.message = None;
    s.open_export();
}

/// The same in the light theme.
pub fn scene_gang_light(s: &mut State) {
    scene_gang(s);
    s.prefs.prefs.theme = crate::theme::Theme::Light;
}

/// One design with a knockout and a halftone, too low in dpi and on a
/// white box: the vendor check's warnings.
pub fn scene_design_warning(s: &mut State) {
    let art = crate::scenes::scene_art("white");
    let added = art.first().is_some_and(|p| {
        s.add(std::slice::from_ref(p));
        !s.items.is_empty()
    });
    if !added {
        crate::scenes::scene_sheet_pub(s);
        s.items.truncate(1);
    }
    // A logo on a white box, as customers send them.
    let boxed = RgbaImage::from_fn(600, 420, |x, y| {
        let (dx, dy) = (x as f32 - 300.0, y as f32 - 210.0);
        if dx * dx / 220.0f32.powi(2) + dy * dy / 150.0f32.powi(2) < 1.0 {
            image::Rgba([0xd8, 0x3a, 0x2e, 255])
        } else {
            image::Rgba([0xfb, 0xfb, 0xf9, 255])
        }
    });
    let mut it = crate::Item::new("logo.png", boxed, 6.0 * 25.4);
    it.x_mm = 180.0;
    s.items.push(it);
    s.items[0].w_mm = 6.0 * 25.4;
    s.select(Some(0));
    s.items[0].edits.knockout = Some(opendtf_rip::knockout::Knockout::for_garment(
        opendtf_rip::knockout::BLACK,
        s.items[0].edit_dpi(),
    ));
    let mut h = opendtf_rip::art_halftone::ArtHalftone {
        lpi: 35.0,
        px_per_inch: s.items[0].edit_dpi(),
        ..Default::default()
    };
    h.from_light = true;
    s.items[0].halftone = Some(h);
    crate::scenes::render_all_now(s);
    s.set_selection(vec![0, 1]);
    s.prefs.prefs.export = ExportPrefs {
        mode: Mode::Design,
        each_file: true,
        ..Default::default()
    };
    s.open_export();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Item;
    use image::Rgba;
    use opendtf_rip::job::ArtworkStage;
    use std::io::Cursor;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("opendtf-export-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A photo-like design: a colored gradient on near-black, `w_in` wide.
    fn photo(name: &str, w_in: f32) -> Item {
        let img = RgbaImage::from_fn(600, 400, |x, y| {
            let (dx, dy) = (x as f32 - 300.0, y as f32 - 200.0);
            if (dx * dx + dy * dy).sqrt() < 170.0 {
                Rgba([(x / 3) as u8, (y / 2) as u8, 200, 255])
            } else {
                Rgba([8, 8, 10, 255])
            }
        });
        Item::new(name, img, w_in * 25.4)
    }

    /// An opaque rectangle design (ink fills its box), `w × h` mm at 300 dpi.
    fn block(name: &str, w_mm: f32, h_mm: f32) -> Item {
        let px = |mm: f32| (mm / 25.4 * 300.0).round() as u32;
        Item::new(
            name,
            RgbaImage::from_pixel(px(w_mm), px(h_mm), Rgba([30, 120, 220, 255])),
            w_mm,
        )
    }

    /// Knockout to black with a 35 lpi round halftone, as the panel sets them.
    fn knock_and_screen(it: &mut Item) {
        let dpi = it.edit_dpi();
        it.edits.knockout = Some(opendtf_rip::knockout::Knockout::for_garment(
            opendtf_rip::knockout::BLACK,
            dpi,
        ));
        it.halftone = Some(opendtf_rip::art_halftone::ArtHalftone {
            lpi: 35.0,
            px_per_inch: dpi,
            ..Default::default()
        });
    }

    fn decode_png(p: &Path) -> (png::Info<'static>, RgbaImage) {
        let bytes = std::fs::read(p).unwrap();
        let mut r = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
        let mut buf = vec![0; r.output_buffer_size().unwrap()];
        r.next_frame(&mut buf).unwrap();
        let info = r.info().clone();
        let img = RgbaImage::from_raw(info.width, info.height, buf).unwrap();
        (info, img)
    }

    fn opaque(p: [u8; 4]) -> [u8; 4] {
        if p[3] == 0 {
            [0; 4]
        } else {
            [p[0], p[1], p[2], 255]
        }
    }

    /// A design with a knockout and a halftone exports at its size × dpi,
    /// tagged 300 dpi and sRGB, clear around it, only solid or clear pixels,
    /// and exactly the RIP artwork stage's pixels for the print path's image.
    #[test]
    fn a_knockout_halftone_design_exports_as_the_rip_artwork_stage() {
        let mut s = State::default();
        let mut it = photo("tiger.png", 4.0);
        knock_and_screen(&mut it);
        s.items.push(it);
        // Selecting it first: the preview follows its knockout shirt, and
        // its Dots from follows that shirt.
        s.select(Some(0));
        crate::scenes::render_all_now(&mut s);
        s.prefs.prefs.export = ExportPrefs::default();
        s.export.open = true;
        s.export_plan_now();
        assert_eq!(s.export_stem(), "tiger-knockout-black-round-35lpi");
        assert!(design_caption(&s).starts_with(
            "tiger.png with its edits: knockout to black, Round 35 lpi. Exports at its sheet size, 4.00 × 2.67 in"
        ), "{}", design_caption(&s));
        let dir = temp("design");
        s.export_to(&dir, None);
        let Some(Ok(paths)) = &s.export.done else {
            panic!("{:?}", s.export.done)
        };
        assert_eq!(paths[0], dir.join("tiger-knockout-black-round-35lpi.png"));
        let (info, img) = decode_png(&paths[0]);
        let it = &s.items[0];
        let (w, h) = (
            (it.w_mm / 25.4 * 300.0).round() as u32,
            (it.h_mm() / 25.4 * 300.0).round() as u32,
        );
        assert_eq!((info.width, info.height), (w, h));
        assert_eq!((w, h), (1200, 800));
        let d = info.pixel_dims.unwrap();
        assert_eq!(d.unit, png::Unit::Meter);
        assert_eq!((d.xppu as f64 * 0.0254).round(), 300.0);
        assert_eq!(d.xppu, d.yppu);
        assert!(info.srgb.is_some(), "tagged sRGB");
        // The black surround is knocked out: clear.
        assert_eq!(img.get_pixel(0, 0)[3], 0);
        assert_eq!(img.get_pixel(w - 1, h - 1)[3], 0);
        assert!(img.pixels().all(|p| p[3] == 0 || p[3] == 255));
        let solid = img.pixels().filter(|p| p[3] == 255).count();
        assert!(solid > 1000, "the circle prints as dots");
        // The print path's input for this design, through the RIP's stage.
        let sheet = s.sheet_items();
        let fitted = print::fit_image(&sheet[0].image, sheet[0].w_mm, sheet[0].h_mm);
        let st = ArtworkStage::new(&fitted, w, h, false, rip_export::DOT_THRESHOLD);
        let mut rows = vec![0u8; (w * h * 4) as usize];
        st.rows(0, &mut rows);
        for (a, b) in img
            .as_raw()
            .as_chunks::<4>()
            .0
            .iter()
            .zip(rows.as_chunks::<4>().0)
        {
            assert_eq!(*a, opaque(*b));
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A 50 % flat tone, halftoned with clear between the dots, exports
    /// with 50 % of its area inked at 300 and at 600 dpi: the dot edges
    /// are cut at half coverage, so the dots don't grow on the way.
    #[test]
    fn a_halftoned_half_tone_exports_at_half_coverage() {
        for (lpi, dpi) in [(35.0, 300u32), (35.0, 600), (55.0, 300), (25.0, 600)] {
            let mut s = State::default();
            // 2 × 2 in at 500 px/in.
            let img = RgbaImage::from_pixel(1000, 1000, Rgba([128, 128, 128, 255]));
            let mut it = Item::new("gray.png", img, 50.8);
            it.halftone = Some(opendtf_rip::art_halftone::ArtHalftone {
                lpi,
                px_per_inch: it.edit_dpi(),
                knockout: true,
                ..Default::default()
            });
            s.items.push(it);
            crate::scenes::render_all_now(&mut s);
            s.select(Some(0));
            s.prefs.prefs.export = ExportPrefs {
                dpi,
                ..Default::default()
            };
            s.export.open = true;
            s.export_plan_now();
            let f = &s.export_plan().unwrap().files[0];
            let c = f.canvas(dpi as f32);
            assert!(c.items[0].dots);
            let out = c.render();
            // The middle, away from the edges of the design.
            let (w, h) = out.dimensions();
            let (mut on, mut n) = (0u64, 0u64);
            for y in h / 8..h * 7 / 8 {
                for x in w / 8..w * 7 / 8 {
                    n += 1;
                    on += (out.get_pixel(x, y)[3] == 255) as u64;
                }
            }
            let cov = on as f64 / n as f64;
            assert!((cov - 0.5).abs() <= 0.05, "{lpi} lpi at {dpi} dpi: {cov}");
        }
    }

    #[test]
    fn tiff_export_has_the_size_resolution_and_alpha() {
        let mut s = State::default();
        s.items.push(photo("photo.png", 3.0));
        crate::scenes::render_all_now(&mut s);
        s.select(Some(0));
        s.prefs.prefs.export = ExportPrefs {
            format: Format::Tiff,
            dpi: 150,
            ..Default::default()
        };
        s.export.open = true;
        s.export_plan_now();
        let dir = temp("tiff");
        s.export_to(&dir, None);
        let Some(Ok(paths)) = &s.export.done else {
            panic!("{:?}", s.export.done)
        };
        assert_eq!(paths[0].extension().unwrap(), "tif");
        let f = std::fs::File::open(&paths[0]).unwrap();
        let mut dec = tiff::decoder::Decoder::new(std::io::BufReader::new(f)).unwrap();
        assert_eq!(dec.dimensions().unwrap(), (450, 300));
        assert_eq!(dec.colortype().unwrap(), tiff::ColorType::RGBA(8));
        use tiff::tags::Tag;
        assert_eq!(dec.get_tag_u32(Tag::ResolutionUnit).unwrap(), 2);
        let xr = dec.get_tag_u32_vec(Tag::XResolution).unwrap();
        assert_eq!(xr[0] / xr[1], 150);
        assert_eq!(dec.get_tag_u32(Tag::ExtraSamples).unwrap(), 2);
        let tiff::decoder::DecodingResult::U8(px) = dec.read_image().unwrap() else {
            panic!()
        };
        // An opaque photo: solid everywhere, its own colors.
        assert!(px.chunks(4).all(|p| p[3] == 255));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The system printer gets the whole sheet as it sits, at physical
    /// size, through the engine: a 4 × 2 in design is 1200 × 600 px at
    /// 300 dpi, on one mirrored Letter page.
    #[test]
    fn the_system_printer_gets_the_sheet_at_physical_size() {
        use opendtf_rip::sysprint::{self, PageSetup};
        let mut s = State::default();
        assert!(s.system_print_artwork().is_none());
        let mut a = block("a", 4.0 * 25.4, 2.0 * 25.4);
        a.x_mm = 30.0;
        a.y_mm = 40.0;
        s.items.push(a);
        crate::scenes::render_all_now(&mut s);
        let spec = s.system_print_artwork().unwrap().finish().unwrap();
        let setup = PageSetup::sublimation();
        let c = spec.canvas(setup.dpi as f32);
        assert_eq!((c.width, c.height), (1200, 600));
        let dir = temp("sysprint");
        let files = sysprint::write_job(&c, &setup, &dir, &spec.stem).unwrap();
        assert_eq!(files.pages, 1);
        assert!(files.pdf.exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Gang sheet: exactly 22 in at 300 dpi, nothing overlapping, at least
    /// the gap apart, and the print sheet and its undo history untouched.
    #[test]
    fn the_gang_sheet_renests_without_touching_the_print_sheet() {
        let mut s = State::default();
        for (i, (w, h)) in [
            (150.0, 100.0),
            (120.0, 80.0),
            (90.0, 90.0),
            (200.0, 60.0),
            (60.0, 60.0),
        ]
        .into_iter()
        .enumerate()
        {
            let mut it = block(&format!("b{i}.png"), w, h);
            it.x_mm = 0.0;
            it.y_mm = i as f32 * 110.0;
            s.items.push(it);
        }
        s.items.push(s.items[4].clone());
        crate::scenes::render_all_now(&mut s);
        s.checkpoint();
        let before: Vec<_> = s
            .items
            .iter()
            .map(|it| (it.x_mm, it.y_mm, it.w_mm, it.h_mm(), it.edits))
            .collect();
        let undo = s.undo.len();
        let dirty = s.dirty_shown();
        s.prefs.prefs.export = ExportPrefs {
            mode: Mode::Gang,
            ..Default::default()
        };
        s.export.open = true;
        s.export_plan_now();
        let plan = s.export_plan().unwrap();
        let f = &plan.files[0];
        assert_eq!(f.px(300).0, 6600, "22 in at 300 dpi");
        assert_eq!(f.canvas(300.0).width, 6600);
        let gap = 0.25 * 25.4;
        for (a, pa) in f.items.iter().enumerate() {
            assert!(pa.x_mm >= -0.01 && pa.x_mm + pa.w_mm <= 22.0 * 25.4 + 0.01);
            for pb in &f.items[a + 1..] {
                let dx = (pb.x_mm - (pa.x_mm + pa.w_mm)).max(pa.x_mm - (pb.x_mm + pb.w_mm));
                let dy = (pb.y_mm - (pa.y_mm + pa.h_mm)).max(pa.y_mm - (pb.y_mm + pb.h_mm));
                assert!(
                    dx.max(dy) >= gap - 0.01,
                    "too close: {dx} {dy} ({}, {}) ({}, {})",
                    pa.x_mm,
                    pa.y_mm,
                    pb.x_mm,
                    pb.y_mm
                );
            }
        }
        assert!(f.h_mm < 400.0, "nested, not one per row: {}", f.h_mm);
        let dir = temp("gang");
        s.export_to(&dir, None);
        let Some(Ok(paths)) = &s.export.done else {
            panic!("{:?}", s.export.done)
        };
        assert_eq!(paths[0], dir.join("gang-sheet-22in.png"));
        let (info, img) = decode_png(&paths[0]);
        assert_eq!(info.width, 6600);
        assert_eq!(img.get_pixel(6599, 0)[3], 0, "clear background");
        // Every design's ink, and nothing else.
        let ink = img.pixels().filter(|p| p[3] == 255).count() as f64;
        let want: f64 = s
            .items
            .iter()
            .map(|it| (it.w_mm / 25.4 * 300.0) as f64 * (it.h_mm() / 25.4 * 300.0) as f64)
            .sum();
        assert!((ink / want - 1.0).abs() < 0.01, "{ink} vs {want}");
        let after: Vec<_> = s
            .items
            .iter()
            .map(|it| (it.x_mm, it.y_mm, it.w_mm, it.h_mm(), it.edits))
            .collect();
        assert_eq!(before, after, "the print sheet is unchanged");
        assert_eq!(s.undo.len(), undo, "no undo step");
        assert_eq!(s.dirty_shown(), dirty);
        std::fs::remove_dir_all(&dir).ok();
    }

    fn check_state(items: Vec<Item>) -> State {
        let mut s = State::default();
        for mut it in items {
            it.x_mm = s.items.len() as f32 * 200.0;
            s.items.push(it);
        }
        crate::scenes::render_all_now(&mut s);
        s.set_selection((0..s.items.len()).collect());
        s.prefs.prefs.export = ExportPrefs::default();
        s.export.open = true;
        s.export_plan_now();
        s
    }

    fn warned(s: &State, needle: &str) -> bool {
        s.export_checks()
            .iter()
            .any(|c| c.ok == Some(false) && c.text.contains(needle))
    }

    #[test]
    fn check_resolution_warns_below_300_dpi_and_offers_upscale() {
        // 600 px across 4 in: 150 dpi.
        let s = check_state(vec![photo("low.png", 4.0)]);
        let c = s.export_checks();
        let l = c
            .iter()
            .find(|c| c.text.contains("low.png is 150 ppi"))
            .unwrap();
        assert_eq!(l.ok, Some(false));
        assert_eq!(l.fix, Some(Fix::Upscale(0)));
        assert_eq!(
            l.hint.as_deref(),
            Some("At 300 ppi it would be 2.00 × 1.33 in. Or upscale it.")
        );
        // 600 px across 2 in: 300 dpi.
        let s = check_state(vec![photo("ok.png", 2.0)]);
        assert!(!warned(&s, "dpi"));
        assert!(
            s.export_checks()[0]
                .text
                .starts_with("Every design is 300 ppi")
        );
        // The fix opens the upscale tool for that design.
        let mut s = check_state(vec![photo("a.png", 2.0), photo("low.png", 4.0)]);
        s.folded.push("Resolution");
        s.export_fix(Fix::Upscale(1));
        assert!(!s.export.open);
        assert_eq!((s.tool, s.primary()), (Tool::Adjust, Some(1)));
        assert!(!s.folded.contains(&"Resolution"));
    }

    #[test]
    fn check_semi_transparency_and_its_one_click_fix() {
        let soft = RgbaImage::from_fn(300, 300, |x, _| Rgba([200, 30, 30, (x % 256) as u8]));
        let mut s = check_state(vec![Item::new("glow.png", soft, 25.4)]);
        assert!(warned(&s, "semi-transparent pixels in glow.png"));
        let fix = s
            .export_checks()
            .into_iter()
            .find_map(|c| c.fix.filter(|f| *f == Fix::SolidEdges));
        s.export_fix(fix.unwrap());
        crate::scenes::render_all_now(&mut s);
        assert!(!warned(&s, "semi-transparent"));
        let s = check_state(vec![block("solid.png", 25.4, 25.4)]);
        assert!(!warned(&s, "semi-transparent"));
    }

    #[test]
    fn check_white_box_and_its_fix() {
        let boxed = RgbaImage::from_fn(600, 400, |x, y| {
            if (200..400).contains(&x) && (100..300).contains(&y) {
                Rgba([10, 60, 200, 255])
            } else {
                Rgba([250, 250, 250, 255])
            }
        });
        let mut s = check_state(vec![Item::new("logo.png", boxed, 50.8)]);
        assert!(warned(&s, "logo.png has a white box"));
        s.export_fix(Fix::RemoveBg(0));
        assert_eq!(s.tool, Tool::RemoveBg);
        let s = check_state(vec![photo("photo.png", 2.0)]);
        assert!(!warned(&s, "white box"));
    }

    #[test]
    fn check_thin_lines_warns_only_on_hairlines() {
        // 2 in at 300 dpi; a 1 px (0.08 mm) line beside a bold bar.
        let art = |line_px: u32| {
            RgbaImage::from_fn(600, 600, move |x, y| {
                let bar = (50..250).contains(&x) && (50..550).contains(&y);
                let line = (400..400 + line_px).contains(&x) && (50..550).contains(&y);
                Rgba([0, 0, 0, if bar || line { 255 } else { 0 }])
            })
        };
        let s = check_state(vec![Item::new("hair.png", art(1), 50.8)]);
        assert!(warned(&s, "hair.png has lines thinner than 0.3 mm"));
        let l = s
            .export_checks()
            .into_iter()
            .find(|c| c.text.contains("thinner"))
            .unwrap();
        assert_eq!(l.fix, None, "warn only");
        // 24 px = 2 mm.
        let s = check_state(vec![Item::new("bold.png", art(24), 50.8)]);
        assert!(!warned(&s, "thinner"));
    }

    /// The sample order sheet (tiger fur, butterfly antennae, cactus spines,
    /// photos and text): nothing to warn about. Needs the scene art
    /// (`OPENDTF_SCENE_ART`); skipped without it.
    #[test]
    fn check_thin_lines_passes_the_sample_order_sheet() {
        let mut s = State::default();
        if !crate::scenes::order_sheet(&mut s, true) {
            eprintln!("skipped: OPENDTF_SCENE_ART is not set");
            return;
        }
        crate::scenes::render_all_now(&mut s);
        s.set_selection((0..s.items.len()).collect());
        s.prefs.prefs.export = ExportPrefs::default();
        s.export.open = true;
        s.export_plan_now();
        let thin: Vec<String> = s
            .export_checks()
            .into_iter()
            .filter(|c| c.ok == Some(false) && c.text.contains("thinner"))
            .map(|c| c.text)
            .collect();
        assert!(thin.is_empty(), "{thin:?}");
        assert!(
            s.export_checks()
                .iter()
                .any(|c| c.ok == Some(true) && c.text == "Nothing thinner than 0.3 mm")
        );
    }

    #[test]
    fn check_spacing_on_the_gang_sheet() {
        let mut s = check_state(vec![
            block("a.png", 100.0, 50.0),
            block("b.png", 80.0, 50.0),
        ]);
        s.set_export(|p| p.mode = Mode::Gang);
        s.export_plan_now();
        let c = s.export_checks();
        assert!(
            c.iter()
                .any(|c| c.ok == Some(true) && c.text == "Designs are at least ¼ in apart")
        );
        // A 16 in design on a 13 in sheet.
        let mut s = check_state(vec![
            block("wide.png", 16.0 * 25.4, 50.0),
            block("b.png", 80.0, 50.0),
        ]);
        s.set_export(|p| {
            p.mode = Mode::Gang;
            p.sheet = Sheet::In13;
        });
        s.export_plan_now();
        assert!(warned(&s, "wide.png is wider than the 13.00 in sheet"));
        // With any warning the button reads Export anyway.
        assert!(s.export_warnings() > 0);
    }

    #[test]
    fn every_selected_design_gets_its_own_safely_named_file() {
        let mut a = photo("Tiger: Final/v2.PNG", 2.0);
        knock_and_screen(&mut a);
        let b = a.clone();
        let c = photo("con.png", 2.0);
        let mut s = check_state(vec![a, b, c]);
        s.set_export(|p| p.each_file = true);
        s.export_plan_now();
        assert!(s.export_each());
        assert_eq!(s.export_plan().unwrap().files.len(), 3);
        let dir = temp("each");
        // A file already there keeps its name.
        std::fs::write(dir.join("con-design.png"), b"keep").unwrap();
        let paths = s.export_paths(&dir, None);
        let names: Vec<String> = paths
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            [
                "tiger-final-v2-knockout-black-round-35lpi.png",
                "tiger-final-v2-knockout-black-round-35lpi-2.png",
                "con-design-2.png"
            ]
        );
        s.export_to(&dir, None);
        assert!(
            matches!(&s.export.done, Some(Ok(p)) if p.len() == 3),
            "{:?}",
            s.export.done
        );
        assert_eq!(std::fs::read(dir.join("con-design.png")).unwrap(), b"keep");
        for p in &paths {
            assert!(p.exists());
        }
        assert!(
            s.export_summary()
                .starts_with("Saves 3 files into a folder · about ")
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn names_are_sanitized() {
        assert_eq!(sanitize("  Hello, World!.."), "hello-world");
        assert_eq!(sanitize("///"), "design");
        assert_eq!(sanitize("NUL"), "nul-design");
        assert_eq!(sanitize(&"x".repeat(90)).len(), 60);
        assert_eq!(sanitize("ünï cødé"), "n-c-d");
    }

    /// An error part-way leaves no file and no temporary file behind; so
    /// does a cancel.
    #[test]
    fn writes_are_atomic() {
        let dir = temp("atomic");
        let p = dir.join("out.png");
        let r = crate::project::write_atomic_with(&p, |w| {
            use std::io::Write;
            w.write_all(&[1u8; 100_000])?;
            Err(std::io::Error::other("disk full"))
        });
        assert!(r.is_err());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "nothing left");
        // A canceled export: the same.
        let mut c = Canvas::new(500, 2000, 300);
        c.items.push(Placement {
            image: Arc::new(RgbaImage::from_pixel(8, 8, Rgba([1, 2, 3, 255]))),
            x: 0,
            y: 0,
            w: 500,
            h: 2000,
            dots: false,
        });
        let r = write_all(&[(c.clone(), p.clone())], Format::Png, &|f| f < 0.5);
        assert!(r.unwrap_err().contains("canceled"));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        // And an old file stays as it was.
        std::fs::write(&p, b"old").unwrap();
        let r = write_all(&[(c, p.clone())], Format::Tiff, &|f| f < 0.5);
        assert!(r.is_err());
        assert_eq!(std::fs::read(&p).unwrap(), b"old");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn settings_are_remembered_with_defaults_for_old_preferences() {
        let p: crate::prefs::Prefs = serde_json::from_str("{}").unwrap();
        assert_eq!(p.export, ExportPrefs::default());
        assert_eq!((p.export.dpi(), p.export.sheet_mm()), (300, 22.0 * 25.4));
        let mut s = State::default();
        s.set_export(|p| {
            p.format = Format::Tiff;
            p.sheet = Sheet::In13;
        });
        let json = serde_json::to_string(&s.prefs.prefs).unwrap();
        let back: crate::prefs::Prefs = serde_json::from_str(&json).unwrap();
        assert_eq!(back.export.format, Format::Tiff);
        assert_eq!(back.export.sheet, Sheet::In13);
        let old: ExportPrefs = serde_json::from_str(r#"{"dpi": 72}"#).unwrap();
        assert_eq!(old.dpi(), 300, "only offered resolutions");
    }

    #[test]
    fn the_export_scenes_set_up_the_dialog() {
        for f in [
            scene_gang,
            scene_gang_light,
            scene_design_warning,
            scene_low_dpi,
        ] {
            let mut s = State::default();
            f(&mut s);
            assert!(s.export.open);
            s.export_plan_now();
            assert!(s.export_plan().is_some());
        }
        let mut s = State::default();
        scene_design_warning(&mut s);
        s.export_plan_now();
        assert!(s.export_warnings() >= 2, "{:?}", s.export_checks());
        assert!(s.export_each());
        // One design below 300 dpi, overlapping nothing.
        let mut s = State::default();
        scene_low_dpi(&mut s);
        s.export_plan_now();
        let i = s.primary().unwrap();
        let r = |it: &crate::Item| (it.x_mm, it.y_mm, it.x_mm + it.w_mm, it.y_mm + it.h_mm());
        let m = r(&s.items[i]);
        for (j, it) in s.items.iter().enumerate() {
            let o = r(it);
            assert!(
                j == i || o.2 <= m.0 || o.0 >= m.2 || o.3 <= m.1 || o.1 >= m.3,
                "{} overlaps the macaw",
                it.name
            );
        }
    }

    /// Peak resident memory of this process, bytes (macOS and Linux `ps`).
    fn rss() -> u64 {
        std::process::Command::new("ps")
            .args(["-o", "rss=", "-p", &std::process::id().to_string()])
            .output()
            .ok()
            .and_then(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .trim()
                    .parse::<u64>()
                    .ok()
            })
            .map_or(0, |kb| kb * 1024)
    }

    /// A 22 × 40 in gang sheet at 300 dpi (6 600 × 12 000 px, 317 MB as
    /// raw RGBA) streams to disk well under that and in reasonable time.
    #[test]
    #[ignore = "slow: a full-size sheet (run with --ignored)"]
    fn a_big_gang_sheet_streams_in_bands() {
        let mut c = Canvas::new(6600, 12000, 300);
        let art = Arc::new(RgbaImage::from_fn(1500, 1500, |x, y| {
            Rgba([
                (x % 256) as u8,
                (y % 256) as u8,
                128,
                if (x / 50 + y / 50) % 2 == 0 { 255 } else { 0 },
            ])
        }));
        for r in 0..8 {
            for k in 0..4 {
                c.items.push(Placement {
                    image: art.clone(),
                    x: k * 1650,
                    y: r * 1500,
                    w: 1500,
                    h: 1450,
                    dots: false,
                });
            }
        }
        let dir = temp("big");
        let peak = Arc::new(AtomicU32::new(0));
        let (stop, p2) = (Arc::new(AtomicBool::new(false)), peak.clone());
        let base = rss();
        let st = stop.clone();
        let watch = std::thread::spawn(move || {
            while !st.load(Ordering::Relaxed) {
                p2.fetch_max((rss() >> 20) as u32, Ordering::Relaxed);
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        });
        for format in [Format::Png, Format::Tiff] {
            let t = Instant::now();
            let p = dir.join(format!("big.{}", format.ext()));
            let r = write_all(&[(c.clone(), p.clone())], format, &|_| true);
            assert!(r.is_ok(), "{r:?}");
            let secs = t.elapsed().as_secs_f32();
            let size = std::fs::metadata(&p).unwrap().len();
            eprintln!("{format:?}: {secs:.1} s, {:.0} MB", size as f64 / 1e6);
            assert!(secs < 120.0, "{secs} s");
        }
        stop.store(true, Ordering::Relaxed);
        watch.join().unwrap();
        let grew = (peak.load(Ordering::Relaxed) as u64).saturating_sub(base >> 20);
        eprintln!("memory: {} MB at start, peak +{grew} MB", base >> 20);
        assert!(
            grew < 200,
            "+{grew} MB: the canvas must not be held whole (317 MB)"
        );
        // The PNG reads back at full size.
        let f = std::fs::File::open(dir.join("big.png")).unwrap();
        let r = png::Decoder::new(std::io::BufReader::new(f))
            .read_info()
            .unwrap();
        assert_eq!((r.info().width, r.info().height), (6600, 12000));
        std::fs::remove_dir_all(&dir).ok();
    }
}
