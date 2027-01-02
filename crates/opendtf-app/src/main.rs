//! OpenDTF desktop app (Rune + rune-kit): a sheet-based DTF RIP workspace,
//! laid out like the classic RIP (menu bar · toolbar · tools · layers ·
//! canvas · inspector · status bar) with design-app tools on top.
//!
//! The print unit is a **sheet** on the film roll (or a cut sheet): many
//! artworks placed at X/Y with a width (height follows aspect). Each item
//! keeps its loaded artwork and a non-destructive edit stack (`edit.rs`).
//! While a slider moves, the stack runs on a display-size proxy (≤ 1600 px)
//! and the canvas shows that at once; when the drag ends (or pauses for
//! 250 ms) the full-resolution working image is made off the UI thread, then
//! renders its own preview through the real job encoder. Moving an item never re-renders, resizing,
//! editing or changing ink settings does. "Print sheet" composes the sheet
//! (with every edit applied) into one job, weaves it and prints it through
//! the direct USB driver (see `print.rs`).
//!
//! `cargo run -p opendtf-app` opens the window.
//! `cargo run -p opendtf-app -- --snap app.png --scene sheet` renders headless.
//! `rune dev` (in crates/opendtf-app) hot-reloads src/view.rs.

// No console window behind the app on Windows (release builds).
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
#![forbid(unsafe_code)]

mod align;
#[cfg(test)]
mod bg_tests;
mod choke;
mod color;
mod colorpick;
mod compare;
mod cost;
mod daily;
mod device;
mod driver;
mod driver_helper;
mod edit;
mod escp_ui;
mod export;
mod fontpick;
mod gang;
mod garment_ui;
#[cfg(test)]
mod halftone_sim_tests;
mod hotfolder;
mod https;
mod icons;
mod import;
mod importer;
mod keep_awake;
mod keys;
mod knockout_ui;
mod look;
mod lpi;
mod media;
mod menus;
mod onboard;
mod overlap;
mod pan;
mod panel;
mod pdf;
#[cfg(test)]
mod perf_tests;
mod picker;
mod ppi;
mod prefs;
mod presets;
mod pricing;
mod print;
mod printer_model;
mod printer_tools;
mod project;
mod proof;
mod queue;
mod render;
mod safety;
mod scenes;
mod schedule;
mod scope;
mod shirt;
mod snap;
mod status_bar;
mod store;
mod support;
mod sysprint;
mod textart;
mod textedit;
mod theme;
mod tools;
mod travel_ui;
mod udev;
#[cfg(test)]
mod undo_tests;
mod update;
mod update_install;
mod update_verify;
mod updater;
mod usb_ports;
mod view;
mod view_align;
mod view_choke;
mod view_details;
mod view_edit;
mod view_escp;
mod view_export;
mod view_gang;
mod view_halftone;
mod view_kit;
mod view_lpi;
mod view_m1630;
mod view_model;
mod view_onboard;
mod view_options;
mod view_picker;
mod view_prefs;
mod view_preview;
mod view_pricing;
mod view_printer_tools;
mod view_project;
mod view_proof;
mod view_queue;
mod view_sched;
mod view_shirt;
mod view_tools;
mod view_travel;
mod view_update;
mod view_usb_ports;
mod view_waste;
mod waste;
mod win_install;
mod window_fit;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use image::RgbaImage;
use rune::{AppSpec, Latest, Pixels, TextEdit, Tx};
use rune_kit::{MenubarState, NumberFieldState};

use edit::{BgArea, Edits, RemoveBg};
use media::{Media, MediaKind};
use opendtf_protocol::pass::PrintSpeed;
use opendtf_protocol::weave::{PrintDirection, WeaveParams, WeaveStep, WhiteVolume};
use opendtf_rip::art_halftone::{self, ArtHalftone, Pattern};
use opendtf_rip::histogram::Histogram;
use opendtf_rip::underbase::{SpotPlane, WhiteMode};
use render::{Rendered, Settings};
use textart::TextSpec;

/// Canvas points per millimetre shown as "100 %".
pub const ZOOM_100: f32 = 1.6;
pub const ZOOM_MIN: f32 = 0.1;
/// 3200 % (like common design apps): edges can be judged pixel by pixel.
pub const ZOOM_MAX: f32 = ZOOM_100 * 32.0;
/// White underbase modes (vendor parity), in [`WhiteMode::ALL`] order.
pub const WHITE_MODES: [&str; 6] = [
    "Under any colored pixel",
    "Fill all area",
    "Gradient (positive)",
    "Gradient (negative)",
    "Spot channel (TIFF W1 / White)",
    "White inverse",
];
/// One line per white mode: what it does.
pub const WHITE_MODE_HINTS: [&str; 6] = [
    "White under every colored pixel.",
    "Solid white over the whole rectangle.",
    "Darker colors get more white.",
    "Lighter colors get more white.",
    "White from the “W1” / “White” channel.",
    "White only where the art is 100% white.",
];
/// Undo depth.
const UNDO_MAX: usize = 100;
/// Memory undo and redo may keep alive on their own (images the sheet no
/// longer uses), at most: 1 GiB, or 15 % of the RAM when that is less.
fn undo_bytes_max() -> u64 {
    static MAX: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *MAX.get_or_init(|| {
        let gib = 1 << 30;
        ram_bytes().map_or(gib, |r| (r / 100 * 15).clamp(256 << 20, gib))
    })
}

/// Physical memory, where it is cheap to ask (Linux).
fn ram_bytes() -> Option<u64> {
    let t = std::fs::read_to_string("/proc/meminfo").ok()?;
    let kb: u64 = t
        .lines()
        .find_map(|l| l.strip_prefix("MemTotal:"))?
        .trim()
        .trim_end_matches("kB")
        .trim()
        .parse()
        .ok()?;
    Some(kb * 1024)
}

/// Garment proofs kept over all items, bytes (the least recently made
/// go first; the shown color's always stay).
const PROOF_BYTES_MAX: u64 = 256 << 20;

/// Orders garment proofs by when they were made.
static PROOF_CLOCK: AtomicU64 = AtomicU64::new(0);

#[derive(Clone)]
pub struct Preview {
    /// The film look (no garment chosen).
    pub garment: Pixels,
    pub layers: [Pixels; 5],
    pub coverage: [f32; 5],
    /// Ink use in separation terms (the Preview panel's ink bars).
    pub ink: render::Ink,
    /// What the garment proofs are composited from.
    pub cells: Arc<render::ProofCells>,
    /// Soft proofs on garment colors, most recently made first (at most
    /// [`PROOF_CACHE`]). Stale ones came from the previous render and show
    /// only until a fresh one for the color is ready.
    pub proofs: Vec<GarmentProof>,
}

#[derive(Clone)]
pub struct GarmentProof {
    pub garment: [u8; 3],
    pub px: Pixels,
    pub fresh: bool,
    /// When it was made ([`PROOF_CLOCK`]).
    made: u64,
}

/// A shirt dark enough (CIE L* below 50) that halftone dots should come
/// from the art's light areas.
pub fn dark_shirt(g: [u8; 3]) -> bool {
    opendtf_rip::filters::lab(g)[0] < 50.0
}

/// Garment proofs kept per item (switching back and forth is instant).
const PROOF_CACHE: usize = 4;
/// Quiet time after a garment color change before proofs are made: a
/// quick run through the swatches only makes the last one.
const PROOF_DEBOUNCE: Duration = Duration::from_millis(200);

impl Preview {
    /// The garment view for `garment`: its proof (fresh, else the stale one
    /// from the last render), else the last proof made while a new one is
    /// on its way, else the film look.
    pub fn garment_px(&self, garment: Option<[u8; 3]>) -> &Pixels {
        let Some(g) = garment else {
            return &self.garment;
        };
        let mut hit = self.proofs.iter().filter(|p| p.garment == g);
        hit.clone()
            .find(|p| p.fresh)
            .or_else(|| hit.next())
            .or(self.proofs.first())
            .map_or(&self.garment, |p| &p.px)
    }

    /// Needs a fresh proof for `garment`.
    pub fn wants_proof(&self, garment: [u8; 3]) -> bool {
        !self.proofs.iter().any(|p| p.fresh && p.garment == garment)
    }

    fn add_proof(&mut self, garment: [u8; 3], px: Pixels) {
        self.proofs.retain(|p| p.garment != garment);
        self.proofs.insert(
            0,
            GarmentProof {
                garment,
                px,
                fresh: true,
                made: PROOF_CLOCK.fetch_add(1, Ordering::Relaxed),
            },
        );
        self.proofs.truncate(PROOF_CACHE);
    }
}

/// Finished garment proofs: the color and, per item, the cells they were
/// made from with the result.
type ProofDone = ([u8; 3], Vec<(Arc<render::ProofCells>, render::Rgba)>);

/// A spot white channel loaded with the artwork (TIFF "W1" / "White").
#[derive(Clone)]
pub struct ItemSpot {
    /// The channel's name in the file.
    pub name: String,
    /// White amount at the source's resolution (255 = full white).
    pub source: Arc<image::GrayImage>,
    /// The plane under the last geometry it was asked for (rotation, flips,
    /// crop), so it stays registered with the working image.
    oriented: Arc<Mutex<Option<(Geometry, SpotPlane)>>>,
}

/// The parts of an edit stack that move pixels.
type Geometry = (u8, bool, bool, Option<[f32; 4]>);

impl ItemSpot {
    pub fn new(name: String, plane: image::GrayImage) -> Self {
        Self {
            name,
            source: Arc::new(plane),
            oriented: Arc::default(),
        }
    }

    /// The plane registered with a working image made with `e`.
    pub fn plane_for(&self, e: &Edits) -> SpotPlane {
        let g: Geometry = (e.quarter_turns, e.flip_h, e.flip_v, e.crop);
        let mut cache = self.oriented.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((k, p)) = cache.as_ref()
            && *k == g
        {
            return p.clone();
        }
        let p = if g == (0, false, false, None) {
            SpotPlane(self.source.clone())
        } else {
            SpotPlane(Arc::new(opendtf_rip::edit::apply_geometry_gray(
                &self.source,
                e,
            )))
        };
        *cache = Some((g, p.clone()));
        p
    }
}

#[derive(Clone)]
pub struct Item {
    pub name: String,
    /// The file the artwork was loaded from (`None`: drawn by the text tool
    /// or made in memory). Project files link to it.
    pub path: Option<PathBuf>,
    /// Spot white channel from the file, if it had one.
    pub spot: Option<ItemSpot>,
    /// The artwork as loaded (or as the text tool drew it). Never changed.
    pub source: Arc<RgbaImage>,
    /// Non-destructive edits on top of `source`.
    pub edits: Edits,
    /// Artistic halftone applied after the edits.
    pub halftone: Option<ArtHalftone>,
    /// The halftone's Dots from was chosen by hand: it no longer follows
    /// the shirt (see [`State::auto_dots`]).
    pub dots_pinned: bool,
    /// The working image (`source` → edits → halftone): what previews and prints.
    pub image: Arc<RgbaImage>,
    /// Width of the edited artwork before the halftone (the halftone may
    /// render at a multiple of it): the resolution halftone and knockout
    /// screens are sized for.
    edited_w: u32,
    /// The edits and halftone `image` was made with; differs while an edit
    /// is being applied off-thread.
    made: (Edits, Option<ArtHalftone>),
    pub thumb: Pixels,
    /// The edited artwork at display size: what the canvas shows while an
    /// editing tool is active (and in the "Image" view). Made from `proxy`
    /// during a drag, from the full-resolution image once that's ready.
    pub art: Pixels,
    /// `source` at display size (longest side ≤ [`ART_PX`]): live edits run on this.
    pub proxy: Arc<RgbaImage>,
    /// `proxy` as pixels: the canvas's "Before" view.
    pub before: Pixels,
    /// Histogram of `art` (made with it, off the UI thread).
    pub hist: Arc<Histogram>,
    /// Histogram of `before` (the untouched artwork).
    pub src_hist: Arc<Histogram>,
    /// The edits and halftone `art` shows.
    live_made: (Edits, Option<ArtHalftone>),
    /// Request number `art` came from (newer results only replace it).
    art_seq: u64,
    /// `semi_px` of the untouched source.
    src_semi: u64,
    /// The source has few colors and hard edges (pixel art, a flat logo):
    /// Automatic resamples it with Nearest neighbor.
    pub src_few_colors: bool,
    pub x_mm: f32,
    pub y_mm: f32,
    pub w_mm: f32,
    /// Freeform size: `Some(h)` = proportions unlocked, the item is exactly
    /// `w_mm` × `h` (images get a stretch edit, text is redrawn to fit).
    /// `None` = locked: the height follows the artwork's proportions.
    pub h_free: Option<f32>,
    /// Pixels that are neither fully opaque nor fully clear: they print as
    /// partial ink and full white, a classic DTF fringe problem.
    pub semi_px: u64,
    pub preview: Option<Preview>,
    /// The width the preview was rendered at.
    preview_w: f32,
    /// Made by the text tool (re-editable).
    pub text: Option<TextSpec>,
    /// Vector artwork (SVG / PDF page) `source` was rasterized from; it is
    /// re-rasterized when the item is resized (see `tools.rs`).
    pub vector: Option<Arc<opendtf_rip::vector::VectorArt>>,
}

impl Item {
    pub fn new(name: impl Into<String>, img: RgbaImage, w_mm: f32) -> Self {
        let source = Arc::new(img);
        // Small artwork is its own proxy (no copy).
        let proxy = if source.width().max(source.height()) <= ART_PX {
            source.clone()
        } else {
            Arc::new(art_img(&source))
        };
        let before = Pixels::from_rgba(proxy.width(), proxy.height(), proxy.as_raw().to_vec());
        let semi = semi_px_of(&source);
        let few = opendtf_rip::resample::hard_edged_few_colors(&source);
        let src_hist = Arc::new(Histogram::compute(&proxy));
        Self {
            name: name.into(),
            path: None,
            spot: None,
            hist: src_hist.clone(),
            src_hist,
            thumb: thumb_of(&proxy),
            art: before.clone(),
            before,
            proxy,
            live_made: (Edits::default(), None),
            art_seq: 0,
            src_semi: semi,
            src_few_colors: few,
            semi_px: semi,
            image: source.clone(),
            edited_w: source.width(),
            source,
            edits: Edits::default(),
            halftone: None,
            dots_pinned: false,
            made: (Edits::default(), None),
            x_mm: 0.0,
            y_mm: 0.0,
            w_mm,
            h_free: None,
            preview: None,
            preview_w: 0.0,
            text: None,
            vector: None,
        }
    }
    pub fn h_mm(&self) -> f32 {
        if let Some(h) = self.h_free {
            return h;
        }
        let (w, h) = self.out_px();
        self.w_mm * h as f32 / w.max(1) as f32
    }
    /// The proportions are locked (the height follows the width).
    /// The resampling method in use: Automatic decided by the source
    /// (Nearest neighbor for few colors with hard edges, else Preserve
    /// details).
    pub fn method(&self) -> opendtf_rip::resample::Method {
        use opendtf_rip::resample::Method;
        match self.edits.method {
            Method::Automatic if self.src_few_colors => Method::Nearest,
            Method::Automatic => Method::PreserveDetails,
            m => m,
        }
    }

    pub fn aspect_locked(&self) -> bool {
        self.h_free.is_none()
    }
    /// The artwork's size before any freeform stretch (and upscale): the
    /// source, turned and cropped as the edits say. Its proportions are the
    /// artwork's own.
    pub fn base_px(&self) -> (u32, u32) {
        let (mut w, mut h) = self.source.dimensions();
        if self.edits.quarter_turns % 2 == 1 {
            std::mem::swap(&mut w, &mut h);
        }
        match self.edits.crop {
            Some(r) if w > 0 && h > 0 => {
                let c = edit::crop_px(w, h, r);
                (c[2].max(1), c[3].max(1))
            }
            _ => (w.max(1), h.max(1)),
        }
    }
    /// The working image's size in pixels, or (while it is still being
    /// made after a rotation or crop) the size it will have, so layout
    /// math never sees the old orientation.
    pub fn out_px(&self) -> (u32, u32) {
        let g = |e: &Edits| (e.quarter_turns % 4, e.crop, e.stretch.map(f32::to_bits));
        if g(&self.made.0) == g(&self.edits) {
            return self.image.dimensions();
        }
        let (mut w, mut h) = self.source.dimensions();
        if self.edits.quarter_turns % 2 == 1 {
            std::mem::swap(&mut w, &mut h);
        }
        let (w, h) = match self.edits.crop {
            Some(r) if w > 0 && h > 0 => {
                let c = edit::crop_px(w, h, r);
                (c[2], c[3])
            }
            _ => (w, h),
        };
        match self.edits.stretch {
            Some(r) if (r - 1.0).abs() >= 1e-3 => (w, ((h as f32 * r).round() as u32).max(1)),
            _ => (w, h),
        }
    }
    /// Turn the artwork `turns` quarter turns clockwise through the edit
    /// stack (like Transform → Rotate 90°), keeping its scale.
    pub fn turn(&mut self, turns: u8) {
        for _ in 0..turns % 4 {
            let (w, h) = (self.w_mm, self.h_mm());
            self.w_mm = h;
            if self.h_free.is_some() {
                self.h_free = Some(w);
            }
            // The stretch is the height relative to the width: a quarter
            // turn swaps them.
            self.edits.stretch = self.edits.stretch.map(|r| 1.0 / r);
            self.edits.rotate_cw();
        }
    }
    /// Print resolution of the artwork: the lower of the two axes, counting
    /// only real detail (a stretch that enlarges one axis adds none).
    pub fn dpi(&self) -> f32 {
        let (bw, bh) = self.base_px();
        let w = self.image.width();
        // The working image may be upscaled: scale the base size alike.
        let k = w as f32 / bw.max(1) as f32;
        let x = w as f32 / (self.w_mm / 25.4);
        let y = bh as f32 * k / (self.h_mm().max(0.01) / 25.4);
        x.min(y)
    }
    /// Resolution of the edited artwork before the halftone: what the
    /// halftone and knockout screens are sized for.
    pub fn edit_dpi(&self) -> f32 {
        self.edited_w as f32 / (self.w_mm / 25.4)
    }
    /// Keep the halftone and knockout screens at their set lines per inch on
    /// the garment: they're stored at the artwork's resolution, which changes
    /// when the item is resized (a 35 lpi screen would otherwise become 17 lpi
    /// at twice the size). True if a screen changed (the item is then stale).
    pub fn sync_screen_dpi(&mut self) -> bool {
        let dpi = self.edit_dpi();
        if !dpi.is_finite() || dpi <= 0.0 {
            return false;
        }
        let off = |v: f32| v.is_finite() && ((v - dpi) / dpi).abs() > 0.005;
        let mut changed = false;
        if let Some(h) = self.halftone.as_mut()
            && off(h.px_per_inch)
        {
            h.px_per_inch = dpi;
            changed = true;
        }
        if let Some(k) = self.edits.knockout.as_mut()
            && off(k.px_per_inch)
        {
            k.px_per_inch = dpi;
            changed = true;
        }
        changed
    }
    /// The working image doesn't reflect the edit stack yet.
    pub fn stale(&self) -> bool {
        self.made != (self.edits, self.halftone)
    }
    /// The on-screen `art` doesn't reflect the edit stack yet.
    pub fn live_stale(&self) -> bool {
        self.live_made != (self.edits, self.halftone)
    }
    /// Proxy pixels per source pixel.
    pub fn proxy_scale(&self) -> f32 {
        self.proxy.width() as f32 / self.source.width().max(1) as f32
    }
    /// Replace the artwork itself (the text tool re-drew it).
    fn set_source(&mut self, img: RgbaImage) {
        let fresh = Item::new(self.name.clone(), img, self.w_mm);
        self.source = fresh.source;
        self.proxy = fresh.proxy;
        self.before = fresh.before;
        self.src_hist = fresh.src_hist;
        self.src_semi = fresh.src_semi;
        self.src_few_colors = fresh.src_few_colors;
        // A NaN halftone never equals anything, so the item is stale until re-made.
        let never = Some(ArtHalftone {
            lpi: f32::NAN,
            px_per_inch: f32::NAN,
            ..Default::default()
        });
        self.made.1 = never;
        self.live_made.1 = never;
    }
    /// No edits: the source is the working image (nothing to compute).
    fn use_source(&mut self, seq: u64) {
        self.made = (self.edits, None);
        self.live_made = self.made;
        self.art_seq = seq;
        self.image = self.source.clone();
        self.edited_w = self.source.width();
        self.art = self.before.clone();
        self.hist = self.src_hist.clone();
        self.thumb = thumb_of(&self.proxy);
        self.semi_px = self.src_semi;
    }
    fn install(&mut self, p: Processed) {
        self.made = (p.edits, p.halftone);
        self.semi_px = p.semi_px;
        self.image = p.out;
        self.edited_w = p.edited_w;
        if p.seq >= self.art_seq {
            self.art_seq = p.seq;
            self.live_made = self.made;
            self.thumb = Pixels::from_rgba(p.thumb.width(), p.thumb.height(), p.thumb.into_raw());
            self.art = Pixels::from_rgba(p.art.width(), p.art.height(), p.art.into_raw());
            self.hist = p.hist;
        }
    }
    /// Make the working image now, on this thread (headless scenes, tests).
    fn process_now(&mut self) {
        if self.stale() {
            let mut p = process(self.source.clone(), self.edits, self.halftone);
            p.seq = self.art_seq;
            self.install(p);
        }
    }
}

/// A live (proxy) edit request: what to run and on which item.
struct LiveJob {
    index: usize,
    source: Arc<RgbaImage>,
    proxy: Arc<RgbaImage>,
    scale: f32,
    edits: Edits,
    halftone: Option<ArtHalftone>,
    seq: u64,
}

/// The proxy with the edit stack applied, ready for the canvas.
pub struct LiveDone {
    index: usize,
    source: Arc<RgbaImage>,
    edits: Edits,
    halftone: Option<ArtHalftone>,
    seq: u64,
    art: RgbaImage,
    thumb: RgbaImage,
    /// The histogram of `art`.
    hist: Arc<Histogram>,
    /// How long the proxy took, ms.
    ms: f32,
    /// How long its histogram took, ms.
    hist_ms: f32,
}

/// The edit stack on the display proxy (pixel sizes scaled to match).
fn live_process(j: LiveJob) -> LiveDone {
    let t = Instant::now();
    let art = if j.edits.is_identity() && j.halftone.is_none() {
        (*j.proxy).clone()
    } else {
        let img = edit::apply_scaled(&j.proxy, &screened_edits(j.edits, j.halftone), j.scale);
        match j.halftone {
            Some(mut o) => {
                // Same dots per inch as the full-resolution result.
                o.px_per_inch *= edit::proxy_factor(&j.proxy, &j.edits, j.scale);
                art_halftone::apply_with(&img, &o, j.edits.knockout.as_ref())
            }
            None => img,
        }
    };
    let ms = t.elapsed().as_secs_f32() * 1000.0;
    let t = Instant::now();
    let hist = Arc::new(Histogram::compute(&art));
    LiveDone {
        thumb: thumb_img(&art),
        hist,
        hist_ms: t.elapsed().as_secs_f32() * 1000.0,
        ms,
        art,
        index: j.index,
        source: j.source,
        edits: j.edits,
        halftone: j.halftone,
        seq: j.seq,
    }
}

fn fit_img(img: &RgbaImage, max: u32) -> RgbaImage {
    edit::fit(img, max)
}

fn thumb_img(img: &RgbaImage) -> RgbaImage {
    fit_img(img, 96)
}

fn thumb_of(img: &RgbaImage) -> Pixels {
    let t = thumb_img(img);
    Pixels::from_rgba(t.width(), t.height(), t.into_raw())
}

/// Longest side of the "Original" view image; plenty for on-screen zoom.
const ART_PX: u32 = 1600;

fn art_img(img: &RgbaImage) -> RgbaImage {
    fit_img(img, ART_PX)
}

fn semi_px_of(img: &RgbaImage) -> u64 {
    edit::semi_transparent(img)
}

/// A working image made off-thread, with its display copies.
#[derive(Clone)]
pub struct Processed {
    source: Arc<RgbaImage>,
    /// The live request number when this was asked for (see `Item::art_seq`).
    seq: u64,
    edits: Edits,
    halftone: Option<ArtHalftone>,
    out: Arc<RgbaImage>,
    /// Width of the edited image before the halftone.
    edited_w: u32,
    thumb: RgbaImage,
    art: RgbaImage,
    hist: Arc<Histogram>,
    semi_px: u64,
}

/// The edits the edit stack runs before the halftone: with a halftone, a
/// knockout shares its one screen (the halftone drops the shirt color and
/// screens the fade with the rest), so the stack leaves it out.
pub fn screened_edits(edits: Edits, halftone: Option<ArtHalftone>) -> Edits {
    if halftone.is_some() && edits.knockout.is_some() {
        Edits {
            knockout: None,
            ..edits
        }
    } else {
        edits
    }
}

/// `source` → edits → halftone (full resolution: what prints).
fn process(source: Arc<RgbaImage>, edits: Edits, halftone: Option<ArtHalftone>) -> Processed {
    process_until(source, edits, halftone, &|| false).expect("never canceled")
}

/// [`process`], giving up between stages once `canceled` says so (the
/// user moved the slider again, so this result would be thrown away).
fn process_until(
    source: Arc<RgbaImage>,
    edits: Edits,
    halftone: Option<ArtHalftone>,
    canceled: &dyn Fn() -> bool,
) -> Option<Processed> {
    let (out, edited_w) = if edits.is_identity() && halftone.is_none() {
        (source.clone(), source.width())
    } else {
        let img = edit::apply(&source, &screened_edits(edits, halftone));
        if canceled() {
            return None;
        }
        let w = img.width();
        (
            Arc::new(match &halftone {
                Some(o) => art_halftone::apply_with(&img, o, edits.knockout.as_ref()),
                None => img,
            }),
            w,
        )
    };
    if canceled() {
        return None;
    }
    let art = art_img(&out);
    Some(Processed {
        thumb: thumb_img(&out),
        hist: Arc::new(Histogram::compute(&art)),
        art,
        semi_px: semi_px_of(&out),
        seq: 0,
        source,
        edits,
        halftone,
        out,
        edited_w,
    })
}

/// Full-resolution work waits this long after the last slider step.
const SETTLE: Duration = Duration::from_millis(250);

/// Output › Quality › Drop sizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drops {
    /// Only the small drop.
    SmallOnly,
    /// Small and large drops.
    Two,
    /// Adds the smallest drop (720 × 1080 on both M1630s).
    Three,
}

/// Settings that apply to the whole sheet (saved in projects and presets).
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Print {
    pub mirror: bool,
    pub dot_max: f32,
    /// White inflation in device pixels (720 dpi): negative chokes the
    /// underbase (shrinks it inside the color edge), positive spreads it.
    pub inflate_px: i32,
    /// Per channel K C M Y, percent.
    pub ink_volume: [i32; 4],
    /// Index into [`WHITE_MODES`] / [`WhiteMode::ALL`].
    pub white_mode: usize,
    /// Read spot white channels the other way round (dark = white).
    pub spot_invert: bool,
    /// Feather (Colorbox "Feather Size"): the weave step, Standard (70,
    /// 40-row step) or Fine (100, 16-row step, ≈ 2.5× the passes). Only
    /// the two decoded values exist (CAPTURE009 §1). Saved as 70 / 100, so
    /// older files (a 0–100 number) still load.
    #[serde(with = "project::feather")]
    pub feather: WeaveStep,
    /// Print direction: bidirectional (default) or unidirectional (every
    /// pass away from home, ≈ 1.75× the printing time).
    #[serde(with = "project::print_direction")]
    pub direction: PrintDirection,
    /// Print speed (Colorbox "Speed"): High (default), Medium or Low. Only
    /// the print move slows down; the weave is the same (CAPTURE011/012).
    #[serde(with = "project::print_speed")]
    pub speed: PrintSpeed,
    /// Cut the film after printing (CAPTURE009 §3: feed 100 mm, cut,
    /// pull back 60 mm).
    pub auto_cut: bool,
    /// CMYK drops: small + large (true) or small only (vendor-like).
    pub large_drops: bool,
    /// Dark-shirt mode: how much to reduce white under dark color, 0..=1.
    pub dark_reduce: f32,
    /// Luma (0..=1) at or below which dark-shirt mode prints no white.
    pub black_knockout: f32,
    /// Print start margin from the home end, mm (Colorbox "Margin", 105 mm).
    pub margin_mm: f32,
    /// White ink volume (Colorbox parity): Double prints every white pixel
    /// twice per white head row with a finer weave (≈ 2.5× the passes).
    /// Weave-only: previews don't change.
    #[serde(with = "project::white_volume")]
    pub white_volume: WhiteVolume,
    /// Print no white at all (light garments): the white mode is ignored.
    pub white_off: bool,
    /// Halftoned white underbase: under solid color only part of the area
    /// gets white, as dots (lighter, softer large prints). `None` = solid.
    pub white_screen: Option<opendtf_rip::underbase::WhiteScreen>,
    /// Preview the artwork on this garment color (canvas and Preview panel:
    /// the Image view, and the Print view as a soft proof); `None` = the film
    /// look. View only: prints don't change.
    pub garment: Option<[u8; 3]>,
    /// Resolution along the film, dpi (1080 or 1440): `None` = the printer
    /// profile's default mode. A value the printer doesn't offer is ignored.
    pub resolution: Option<u32>,
    /// Drop sizes 3 (Output › Drop sizes): the 2.5 pl drop added on K C M Y
    /// where the printer offers it (720 × 1080 on both M1630s); else 2.
    pub three_drops: bool,
    /// Output › Drop sizes as chosen (2 or 3); `None` until chosen: the
    /// printer profile's default (3 on the original M1630, else 2). Files
    /// from before 1.12.8 have only `three_drops`: true means 3 was chosen.
    #[serde(default)]
    pub drop_sizes: Option<u8>,
    /// Pure colors (Color section): exact primaries print as solid ink
    /// instead of through the color profile. Off by default.
    #[serde(default)]
    pub pure_colors: bool,
}

impl Print {
    /// The weave this sheet prints with: feather step, white volume,
    /// direction.
    pub fn weave(&self) -> WeaveParams {
        WeaveParams::new(self.feather, self.white_volume, self.direction).with_speed(self.speed)
    }
}

impl Default for Print {
    fn default() -> Self {
        Self {
            mirror: true,
            // Ink cap in large-drop units (small + large drops); see
            // JobOptions::dot_max. Both the built-in M1630 profile and a
            // loaded package limit ink themselves, so the cap is open.
            dot_max: view::PROFILE_DOT_MAX,
            inflate_px: 0,
            ink_volume: [0; 4],
            white_mode: 0,
            spot_invert: false,
            feather: WeaveStep::Standard,
            direction: PrintDirection::Bidirectional,
            speed: PrintSpeed::High,
            auto_cut: false,
            large_drops: true,
            dark_reduce: 0.0,
            black_knockout: 0.1,
            margin_mm: 105.0,
            white_volume: WhiteVolume::Normal,
            white_off: false,
            white_screen: None,
            garment: None,
            resolution: None,
            three_drops: false,
            drop_sizes: None,
            pure_colors: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Select,
    Pan,
    Crop,
    RemoveBg,
    Wand,
    Adjust,
    Halftone,
    Text,
    Eyedropper,
}

impl Tool {
    pub const ALL: [Tool; 9] = [
        Tool::Select,
        Tool::Pan,
        Tool::Crop,
        Tool::RemoveBg,
        Tool::Wand,
        Tool::Adjust,
        Tool::Halftone,
        Tool::Text,
        Tool::Eyedropper,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Tool::Select => "Select and move",
            Tool::Pan => "Pan",
            Tool::Crop => "Crop",
            Tool::RemoveBg => "Remove background",
            Tool::Wand => "Magic wand",
            Tool::Adjust => "Adjust colors",
            Tool::Halftone => "Halftone",
            Tool::Text => "Text",
            Tool::Eyedropper => "Eyedropper",
        }
    }
    /// Tools that edit the selected artwork: the right panel shows their
    /// controls and the canvas shows the edited image (not the print preview).
    pub fn edits(self) -> bool {
        !matches!(self, Tool::Select | Tool::Pan)
    }
    /// The single-key shortcut shown in tooltips.
    pub fn key(self) -> &'static str {
        match self {
            Tool::Select => "V",
            Tool::Pan => "H",
            Tool::Crop => "C",
            Tool::RemoveBg => "B",
            Tool::Wand => "W",
            Tool::Adjust => "A",
            Tool::Halftone => "⌘K",
            Tool::Text => "T",
            Tool::Eyedropper => "I",
        }
    }
}

/// The screen the Halftone & knockout panel sets once for both the
/// halftone and the knockout's fade: shape, frequency, angle, the fade
/// curve, and the halftone's own Dots from and what shows between the dots.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Halftone {
    /// Index into [`SHAPES`]: the AM shapes of [`Pattern::ALL`], then FM.
    pub pattern: usize,
    pub lpi: f32,
    pub angle: f32,
    /// Off areas are clear (the shirt shows between the dots), not white.
    pub knockout: bool,
    /// Dots from the light areas (dark shirts) instead of the dark ones.
    pub from_light: bool,
    /// Tone → dot size, before screening.
    pub curve: art_halftone::FadeCurve,
}

/// The panel's dot shapes: the AM patterns, then FM (error diffusion).
pub const SHAPES: [&str; 8] = [
    "Round", "Ellipse", "Diamond", "Square", "Line", "Cross", "Grid", "FM",
];
/// [`SHAPES`] index of FM.
pub const FM: usize = 7;

impl Halftone {
    /// The panel settings of an item's halftone.
    pub fn of(h: &ArtHalftone) -> Self {
        Self {
            pattern: if h.fm { FM } else { h.pattern.index() },
            lpi: h.lpi,
            angle: h.angle_deg,
            knockout: h.knockout,
            from_light: h.from_light,
            curve: h.curve,
        }
    }

    /// These settings with the screen of knockout `k` (its fade's shape,
    /// frequency, angle and curve); the halftone-only parts stay.
    pub fn with_knockout(self, k: &opendtf_rip::knockout::Knockout) -> Self {
        use opendtf_rip::knockout::Screen;
        let (pattern, lpi, angle) = match k.screen {
            Screen::Halftone {
                pattern,
                lpi,
                angle_deg,
            } => (pattern.index(), lpi, angle_deg),
            Screen::Diffusion => (FM, self.lpi, self.angle),
        };
        Self {
            pattern,
            lpi,
            angle,
            curve: k.curve,
            ..self
        }
    }

    /// The knockout fade's screen for these settings.
    pub fn knockout_screen(&self) -> opendtf_rip::knockout::Screen {
        use opendtf_rip::knockout::Screen;
        if self.pattern == FM {
            Screen::Diffusion
        } else {
            Screen::Halftone {
                pattern: Pattern::from_index(self.pattern),
                lpi: self.lpi,
                angle_deg: self.angle,
            }
        }
    }

    /// Write the shared screen into knockout `k`.
    pub fn set_knockout(&self, k: &mut opendtf_rip::knockout::Knockout) {
        k.screen = self.knockout_screen();
        k.curve = self.curve;
    }

    /// Engine options for an item whose source is `px_per_inch`.
    pub fn options(&self, px_per_inch: f32) -> ArtHalftone {
        ArtHalftone {
            pattern: Pattern::from_index(self.pattern.min(FM - 1)),
            lpi: self.lpi,
            angle_deg: self.angle,
            knockout: self.knockout,
            px_per_inch,
            from_light: self.from_light,
            fm: self.pattern == FM,
            curve: self.curve,
        }
    }
}

impl Default for Halftone {
    fn default() -> Self {
        Self {
            pattern: 0,
            lpi: opendtf_rip::knockout::DEFAULT_LPI,
            angle: opendtf_rip::knockout::DEFAULT_ANGLE,
            knockout: true,
            from_light: false,
            curve: art_halftone::FadeCurve::LINEAR,
        }
    }
}

/// An in-progress pointer gesture on the canvas.
#[derive(Clone, Copy)]
pub enum Gesture {
    /// Moving the selection: the group's top-left at the press, and the
    /// item to pick alone if the press ends without moving (a plain click
    /// inside a group).
    Move {
        x: f32,
        y: f32,
        collapse: Option<usize>,
    },
    Resize {
        w: f32,
        h: f32,
    },
    /// Dragging a crop handle (0..8 clockwise from top-left, 8 = the box).
    Crop {
        start: [f32; 4],
        handle: u8,
    },
    /// Panning the view (hand, Space or middle button): the pan at the press.
    Pan {
        x: f32,
        y: f32,
    },
    /// Dragging the Split compare divider: where it was at the press.
    Split {
        start: f32,
    },
    /// Dragging a cleared area's pin (Remove background, Magic wand): the
    /// area and its point at the press, normalized to the item.
    BgPin {
        area: usize,
        start: [f32; 2],
    },
}

/// A rubber-band selection on the canvas, in sheet mm.
#[derive(Clone, Debug, PartialEq)]
pub struct Marquee {
    pub start: [f32; 2],
    pub now: [f32; 2],
    /// The selection it adds to (⇧ held), or empty.
    pub base: Vec<usize>,
    /// The pointer moved since the press (a plain click just deselects).
    pub moved: bool,
}

impl Marquee {
    /// x, y, w, h in mm.
    pub fn rect(&self) -> [f32; 4] {
        let (x0, x1) = (
            self.start[0].min(self.now[0]),
            self.start[0].max(self.now[0]),
        );
        let (y0, y1) = (
            self.start[1].min(self.now[1]),
            self.start[1].max(self.now[1]),
        );
        [x0, y0, x1 - x0, y1 - y0]
    }
}

/// The items a marquee rectangle (x, y, w, h mm) touches, in list order.
pub fn marquee_hits(items: &[Item], r: [f32; 4]) -> Vec<usize> {
    items
        .iter()
        .enumerate()
        .filter(|(_, it)| {
            it.x_mm < r[0] + r[2]
                && it.x_mm + it.w_mm > r[0]
                && it.y_mm < r[1] + r[3]
                && it.y_mm + it.h_mm() > r[1]
        })
        .map(|(i, _)| i)
        .collect()
}

/// Align and distribute (Arrange section).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    HCenter,
    Right,
    Top,
    VMiddle,
    Bottom,
}

impl Align {
    pub const ALL: [Align; 6] = [
        Align::Left,
        Align::HCenter,
        Align::Right,
        Align::Top,
        Align::VMiddle,
        Align::Bottom,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Align::Left => "Align left",
            Align::HCenter => "Align center",
            Align::Right => "Align right",
            Align::Top => "Align top",
            Align::VMiddle => "Align middle",
            Align::Bottom => "Align bottom",
        }
    }
    /// Along x (left/center/right) rather than y.
    pub fn horizontal(self) -> bool {
        matches!(self, Align::Left | Align::HCenter | Align::Right)
    }
    /// Where a box of size `size` starts to sit at this alignment inside
    /// `lo..lo + span`.
    fn place(self, lo: f32, span: f32, size: f32) -> f32 {
        match self {
            Align::Left | Align::Top => lo,
            Align::HCenter | Align::VMiddle => lo + (span - size) / 2.0,
            Align::Right | Align::Bottom => lo + span - size,
        }
    }
}

/// The print button's flow: plan in a confirmation dialog, then a job on a
/// worker thread. (One value per app; the Printing variant's size doesn't
/// matter.)
#[allow(clippy::large_enum_variant)]
pub enum PrintFlow {
    Idle,
    /// Composing and weaving the sheet off-thread; the dialog is open.
    Preparing,
    /// Plan ready: the dialog asks for confirmation (or says why it can't print).
    Confirm(Box<print::Prepared>),
    /// The sheet couldn't be prepared (empty sheet, ...): the dialog says why.
    Refused(String),
    /// A job is running on the print worker.
    Printing {
        plan: print::Plan,
        progress: print::Progress,
    },
    /// Maintenance chosen: the dialog explains it and asks for confirmation.
    MaintConfirm(print::MaintOp),
    /// A maintenance operation is running on the print worker.
    Maintaining {
        op: print::MaintOp,
        progress: print::Progress,
    },
    /// A jog, film feed or home & cap runs on the print worker.
    Manual {
        op: print::ManualOp,
        progress: print::Progress,
    },
}

impl PrintFlow {
    pub fn dialog_open(&self) -> bool {
        matches!(
            self,
            PrintFlow::Preparing | PrintFlow::Confirm(_) | PrintFlow::Refused(_)
        )
    }
    /// A maintenance operation runs.
    pub fn maintaining(&self) -> Option<(print::MaintOp, &print::Progress)> {
        match self {
            PrintFlow::Maintaining { op, progress } => Some((*op, progress)),
            _ => None,
        }
    }
    /// Something runs on the print worker (a job, maintenance or a manual
    /// action).
    pub fn running(&self) -> bool {
        matches!(
            self,
            PrintFlow::Printing { .. } | PrintFlow::Maintaining { .. } | PrintFlow::Manual { .. }
        )
    }
    /// A jog / feed / home & cap runs.
    pub fn manual(&self) -> Option<print::ManualOp> {
        match self {
            PrintFlow::Manual { op, .. } => Some(*op),
            _ => None,
        }
    }
    /// The running print job's phase (running, paused, canceling, …).
    pub fn phase(&self) -> Option<print::Phase> {
        self.printing().map(|p| p.control.phase())
    }
    pub fn printing(&self) -> Option<&print::Progress> {
        match self {
            PrintFlow::Printing { progress, .. } => Some(progress),
            _ => None,
        }
    }
}

/// Help sheets (Help menu).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Help {
    Shortcuts,
    About,
    GettingStarted,
    /// Help → Check for Updates…: the manual check's result.
    Updates,
}

/// What the canvas can show (the preview strip): the edited artwork, the
/// print simulation, the white underbase and each ink.
pub const PREVIEWS: [&str; 7] = ["Image", "Print", "White", "K", "C", "M", "Y"];

/// What the Preview panel's histogram plots in Image mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HistMode {
    /// R, G and B overlaid, with the luminance outline.
    #[default]
    Rgb,
    /// Luminance alone.
    Luma,
}

/// Inspector sections, in order; `true` = collapsed.
pub const SECTIONS: [&str; 6] = ["Layout", "Ink volume", "White", "Color", "Output", "Media"];

/// Each pixel buffer an item holds: (identity, bytes).
fn item_buffers(it: &Item, f: &mut dyn FnMut((u8, usize), u64)) {
    let img = |f: &mut dyn FnMut((u8, usize), u64), a: &Arc<RgbaImage>| {
        f((0, Arc::as_ptr(a) as usize), a.as_raw().len() as u64)
    };
    let px = |f: &mut dyn FnMut((u8, usize), u64), p: &Pixels| {
        let (w, h) = p.size();
        f((1, p.signature().0 as usize), w as u64 * h as u64 * 4)
    };
    img(f, &it.source);
    img(f, &it.image);
    img(f, &it.proxy);
    px(f, &it.art);
    px(f, &it.before);
    if let Some(sp) = &it.spot {
        f(
            (2, Arc::as_ptr(&sp.source) as usize),
            sp.source.as_raw().len() as u64,
        );
    }
    if let Some(p) = &it.preview {
        px(f, &p.garment);
        for l in &p.layers {
            px(f, l);
        }
        for g in &p.proofs {
            px(f, &g.px);
        }
        let c = &p.cells;
        f(
            (3, Arc::as_ptr(c) as usize),
            c.cells.len() as u64 * 20 + c.proof.as_ref().map_or(0, |v| v.len() as u64),
        );
    }
}

/// What undo restores: the items (with their edits, images and previews),
/// the selection and the sheet's settings. `label` names the change that
/// made it ("Undo White mode").
#[derive(Clone)]
struct Snapshot {
    items: Vec<Item>,
    selection: Vec<usize>,
    ink_gen: u64,
    sheet: SheetSettings,
    label: Option<&'static str>,
}

/// The sheet-level settings undo covers: what the inspector and the Print
/// dialog change and a project saves (not app preferences or printer
/// calibration).
#[derive(Clone, Debug, PartialEq)]
pub struct SheetSettings {
    pub print: Print,
    pub media: Media,
    pub spacing_mm: f32,
    pub color: project::ColorFile,
}

impl SheetSettings {
    /// The undo step's name for going from `a` to `b` (one group changed),
    /// or "Print settings" when several did.
    pub fn label(a: &Self, b: &Self) -> &'static str {
        let (p, q) = (&a.print, &b.print);
        let mut v: Vec<&'static str> = Vec::new();
        let mut add = |changed: bool, name: &'static str| {
            if changed && !v.contains(&name) {
                v.push(name)
            }
        };
        add(p.white_off != q.white_off, "White underbase");
        add(p.white_mode != q.white_mode, "White mode");
        add(p.spot_invert != q.spot_invert, "Invert spot channel");
        add(p.inflate_px != q.inflate_px, "White inflation");
        add(p.dark_reduce != q.dark_reduce, "Less white under darks");
        add(p.black_knockout != q.black_knockout, "Black knockout");
        add(p.white_volume != q.white_volume, "White volume");
        add(p.white_screen != q.white_screen, "Halftone white");
        add(p.ink_volume != q.ink_volume, "Ink volume");
        add(p.dot_max != q.dot_max, "Ink cap");
        add(
            (p.large_drops, p.drop_sizes, p.three_drops)
                != (q.large_drops, q.drop_sizes, q.three_drops),
            "Drop sizes",
        );
        add(p.mirror != q.mirror, "Mirror");
        add(p.feather != q.feather, "Feathering");
        add(p.direction != q.direction, "Print direction");
        add(p.speed != q.speed, "Print speed");
        add(p.auto_cut != q.auto_cut, "Auto cut");
        add(p.margin_mm != q.margin_mm, "Start margin");
        add(p.garment != q.garment, "Garment color");
        add(a.media != b.media, "Media");
        add(a.spacing_mm != b.spacing_mm, "Gap");
        add(a.color != b.color, "Color management");
        match v.as_slice() {
            [one] => one,
            _ => "Print settings",
        }
    }
}

/// Changes to the same sheet setting this close together are one undo step
/// (a slider or color drag that applies as it moves).
const SHEET_COALESCE: Duration = Duration::from_millis(1000);

pub struct State {
    /// Media width across the carriage, mm (follows `media`).
    pub roll_mm: f32,
    pub media: Media,
    /// Custom roll width, fixed roll length, custom sheet W, custom sheet H.
    pub media_fields: [NumberFieldState; 4],
    /// Gap between items (auto-nest, new items), mm.
    pub spacing_mm: f32,
    /// Gang sheets: copies, step and repeat, auto-nest (`gang.rs`).
    pub gang: gang::Gang,
    pub items: Vec<Item>,
    /// The selected items, in the order they were picked; the last one is
    /// the *primary* item (the one editing tools and the inspector name use).
    /// Delete, duplicate, nudge, drag and align act on all of them.
    pub selection: Vec<usize>,
    /// A marquee (rubber-band) selection being dragged on the canvas.
    pub marquee: Option<Marquee>,
    /// Align with several items selected: to their bounds (false) or to the media.
    pub align_media: bool,
    pub print: Print,
    /// ICC color management (Color section).
    pub color: color::ColorSettings,
    pub tool: Tool,
    pub halftone: Halftone,
    /// 0 = composite, 1 = white, 2..=5 = K C M Y.
    pub layer: usize,
    /// Canvas shows the edited artwork ("Image") instead of the print
    /// preview. On by default: Print is one click (or ⌘Y) away.
    pub original_view: bool,
    /// The Preview panel (mode, navigator, histogram) is folded.
    pub preview_folded: bool,
    /// The histogram's Image-mode plot.
    pub hist_mode: HistMode,
    /// The last histogram's compute time (with a live edit), ms.
    pub hist_ms: Option<f32>,
    /// Display units: inches (true) or millimeters.
    pub inch: bool,
    pub rulers: bool,
    /// Canvas points per millimetre.
    pub zoom: f32,
    /// The canvas viewport size (for Fit, zoom about its center, pan limits).
    pub view_size: [f32; 2],
    /// How far the sheet is panned from its home spot, in canvas points
    /// (see `pan.rs`). Hand tool, Space + drag, middle drag and scrolling
    /// change it; the rulers are drawn from the same origin.
    pub pan: [f32; 2],
    /// Space is held: the hand tool until it's released, whatever the tool.
    pub space_hand: bool,
    /// A navigator drag: the pan at the press.
    pub nav_grab: Option<[f32; 2]>,
    pub collapsed: [bool; 6],
    /// Open overlay (select menu) key.
    pub open: Option<&'static str>,
    /// The inspector slider whose value is being typed (its key), and the
    /// field it's typed in (presentation only: commits go through the
    /// slider's own setter).
    pub value_edit: Option<String>,
    pub value_field: NumberFieldState,
    /// The open color picker.
    pub picker: Option<colorpick::Picker>,
    /// Its H S B R G B fields.
    pub picker_fields: [NumberFieldState; 6],
    /// Its hex field, and whether that's being typed in.
    pub picker_hex: TextEdit,
    pub picker_hex_focused: bool,
    /// The in-window menu bar (when the OS has no native one).
    pub menubar: MenubarState,
    pub help: Option<Help>,
    /// The status bar's zoom % field and its presets menu.
    pub zoom_field: NumberFieldState,
    pub zoom_menu: bool,
    /// The full-resolution crops shown at high zoom, one per item on screen
    /// (filled while drawing; see `view::hires_crop`).
    pub hires: std::sync::Mutex<std::collections::HashMap<usize, crate::view::HiresCrop>>,
    /// Files dragged over the window from another app: how many (the
    /// canvas shows "Drop to add to the sheet").
    pub drop_over: Option<usize>,
    /// X, Y, W, H fields for the selected item, in display units.
    pub fields: [NumberFieldState; 4],
    pub gesture: Option<Gesture>,
    /// Smart guides of the drag in progress (`snap.rs`).
    pub snap_guides: Vec<snap::Guide>,
    pub message: Option<String>,
    /// The status bar's message timing and list (`status_bar.rs`).
    pub msg_seen: Option<status_bar::Seen>,
    pub msg_log: Vec<(i64, String)>,
    pub msg_unread: bool,
    pub msg_log_open: bool,
    /// The status bar's folded notices: open, and the one picked from them.
    pub notices_open: bool,
    pub notice_pick: Option<status_bar::Notice>,
    /// The status bar's width (for its narrow layout).
    pub bar_w: f32,
    pub usb: Option<String>,
    /// Printer state from the service thread (start-up, ready, ...).
    pub link: device::Link,
    /// Crop tool: the box, normalized to the selected item's working image.
    pub crop: [f32; 4],
    /// Crop X, Y, W, H fields (display units, from the item's top-left).
    pub crop_fields: [NumberFieldState; 4],
    /// Remove-background tool settings: the eyedropper's color and the
    /// tolerance and mode a new area starts with (the last ones set).
    pub bg: BgArea,
    /// Remove background: the selected area of the selected item (clamped
    /// to its list; see [`State::bg_selected`]).
    pub bg_area: usize,
    /// "Add area" is armed: the next click on the artwork adds an area
    /// (as a Shift-click does).
    pub bg_adding: bool,
    /// Text tool settings and the text being typed.
    pub text: TextSpec,
    pub text_edit: TextEdit,
    /// On-canvas text editing with the Text tool: the item, caret and
    /// selection (Photoshop-style; see [`textedit`]).
    pub text_editing: Option<TextEditing>,
    /// The caret's blink phase, stepped by the poll.
    pub caret_on: bool,
    /// A Text tool drag on the sheet, `[x0, y0, x1, y1]` mm: a text box
    /// being drawn out.
    pub text_draft: Option<[f32; 4]>,
    /// Text tool font picker: the search typed, and recently used fonts
    /// (file and face), newest first.
    pub font_query: TextEdit,
    pub recent_fonts: Vec<(PathBuf, u32)>,
    /// Open font picker: the highlighted row, and the font before it
    /// opened (Esc puts it back).
    pub font_hi: Option<usize>,
    font_before: Option<(Option<PathBuf>, u32, usize)>,
    /// The text control a live edit is changing, while its gesture lasts
    /// (typing, a slider drag, a picker session): one undo step per gesture.
    text_gesture: Option<&'static str>,
    /// Text drawn off the UI thread: the running job, the newest one
    /// waiting for it, and an epoch that drops answers to cancelled work.
    text_job: Latest<TextDone>,
    text_inflight: bool,
    text_next: Option<TextJob>,
    text_epoch: u64,
    /// Text tool "Fit box" W and H fields (display units).
    pub fit_fields: [NumberFieldState; 2],
    /// The options bar's own field widgets (the values are the same as the
    /// right panel's; separate widgets so the two never share focus):
    /// X, Y, W, H; text size and outline width (pt); crop ratio W : H.
    pub bar_fields: [NumberFieldState; 4],
    pub bar_text_size: NumberFieldState,
    pub bar_stroke: NumberFieldState,
    pub crop_ratio_fields: [NumberFieldState; 2],
    /// A crop ratio typed in the options bar (width : height on the
    /// artwork), in place of the preset `crop_aspect`.
    pub crop_custom: Option<[f32; 2]>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// [`undo_bytes_max`] (tests lower it).
    undo_bytes_max: u64,
    /// Before a gesture: committed to undo if the gesture changed something.
    pending: Option<Snapshot>,
    /// The sheet settings as of the last undo step (a change from these is
    /// the next step), and the last setting step's name and time
    /// (coalescing).
    sheet_base: SheetSettings,
    last_sheet: Option<(&'static str, Instant)>,
    /// > 0: setting changes are gathered into one step (`sheet_batch`).
    sheet_hold: u32,
    /// A slider drag is in progress (one undo step for the whole drag).
    editing: bool,
    /// Coalesce repeated nudges into one undo step.
    last_nudge: Option<Instant>,
    /// Bumped whenever ink settings change (previews must re-render).
    ink_gen: u64,
    queue: VecDeque<usize>,
    inflight: bool,
    latest: Latest<RenderDone>,
    /// Edit / halftone processing off-thread (one item at a time).
    processing: bool,
    proc_job: Latest<Option<Processed>>,
    /// Bumped to cancel a running full-resolution job (a newer drag step).
    proc_epoch: Arc<AtomicU64>,
    /// Live edits on the display proxy (one job at a time, newest wins).
    live_inflight: bool,
    live_job: Latest<LiveDone>,
    /// Fires [`SETTLE`] after the last live step: time for full resolution.
    settle: Latest<()>,
    /// Garment soft proofs (debounced; newest color wins).
    proof_job: Latest<ProofDone>,
    /// Numbers live and full-resolution requests (see `Item::art_seq`).
    seq: u64,
    /// Time the last proxy update took, ms.
    pub live_ms: Option<f32>,
    /// Editing: Before / Split / After (view only, never printed or saved).
    pub compare: compare::CompareState,
    /// Edit-panel groups the user folded (by name).
    pub folded: Vec<&'static str>,
    /// Crop aspect preset (index into `CROP_ASPECTS`).
    pub crop_aspect: usize,
    pub print_flow: PrintFlow,
    /// A print error, shown verbatim in a dismissable banner.
    pub banner: Option<String>,
    /// The banner's title ("Print failed", "Head cleaning failed").
    pub banner_title: String,
    /// The maintenance panel (tool rail) is open.
    pub maint_open: bool,
    /// Scheduled maintenance: waiting, heads-up or running ([`schedule`]).
    pub sched: schedule::Phase,
    /// The print worker's result for the scheduled step that ran.
    pub sched_result: Option<Result<(), String>>,
    /// Settings › Maintenance: the schedule whose editor is open.
    pub sched_edit: Option<usize>,
    /// Printer menu › Full maintenance…: its confirmation is open.
    pub full_maint_confirm: bool,
    /// "Start the day with Full maintenance?" is open (`daily.rs`).
    pub daily_open: bool,
    /// The printer was ready at the last tick (the offer waits for the
    /// moment it becomes ready).
    pub daily_was_ready: bool,
    /// The window's last placement, saved to the preferences once it has
    /// stayed put for a moment (window_fit::SavedWindow).
    pub placement_pending: Option<(window_fit::SavedWindow, std::time::Instant)>,
    /// The sleep block while a scheduled run is near (`keep_awake.rs`).
    pub awake: Option<keep_awake::Awake>,
    pub awake_checked: Option<Instant>,
    /// On battery with a scheduled run due at this time (a notice).
    pub battery_warn: Option<i64>,
    /// "How full was the bottle?" is open, with the answer picked so far
    /// (an index into `waste::ANSWERS`).
    pub waste_answer: Option<Option<usize>>,
    /// A scheduled run was skipped for the waste bottle (its % then): the
    /// "Maintenance paused" banner, until emptied or dismissed.
    pub waste_paused: Option<f64>,
    /// Run now on a schedule that would overfill the bottle: asked first.
    pub waste_run_confirm: Option<usize>,
    /// Settings › Calibration › Measure… (`travel_ui.rs`).
    pub travel_ui: Option<travel_ui::TravelUi>,
    /// "Which block's lines are straight?" after the alignment strip.
    pub align_pick: Option<align::AlignPick>,
    pub choke_pick: Option<choke::ChokePick>,
    /// "Which printer is this?" put off this session ("Not now").
    pub model_ask_dismissed: bool,
    /// "Try this profile on the printer?" before a loaded profile's first
    /// move.
    pub profile_confirm_open: bool,
    /// The model question's current choice.
    pub model_pick: Option<printer_model::Pick>,
    /// A run's next step has waited for a busy printer since then.
    pub sched_wait: Option<std::time::Instant>,
    /// Settings › M1630 › USB driver › Ports…: the new port to ask about.
    pub port_prompt: Option<String>,
    /// Ports answered "Decide later" this session.
    pub port_prompt_later: Vec<String>,
    /// Ports whose changed driver was already mentioned this session.
    pub port_drift_told: Vec<String>,
    /// "Cancel printing?" is asked (the job keeps running meanwhile).
    pub cancel_confirm: bool,
    /// "Close Colorbox?" (before the switch to OpenDTF's driver) is up.
    pub driver_close_confirm: bool,
    /// The printer's panel asked "Cancel print?" (RETURN during a job).
    panel_cancel_asked: bool,
    /// The jog & feed panel (toolbar) is open.
    pub jog_open: bool,
    /// "Print on another printer ›": the chosen printer to go back to.
    pub one_off_from: Option<Option<String>>,
    /// Printer Details…: the last tab per printer kind, this session.
    pub details_tabs: [usize; 3],
    /// The M1630's Details… sheet is open (Settings › Printers).
    pub m1630_details: bool,
    /// A printer-menu arrow held down: what it moves and the worker's signal
    /// (the UI refreshes its heartbeat until the arrow is released).
    pub hold: Option<(print::HoldMove, std::sync::Arc<print::HoldSignal>)>,
    /// The held arrow's move waits for a step still running (a click just
    /// before the hold): it starts the moment the printer is free, if the
    /// arrow is still held, instead of being refused.
    pub hold_queued: bool,
    /// Carriage jog step (index into `opendtf_usb::jog::JOG_STEPS_MM`).
    pub jog_step: usize,
    /// Film feed step (index into `opendtf_usb::jog::FEED_STEPS_MM`).
    pub feed_step: usize,
    /// Curves, levels and color-replace panel state.
    pub tools: tools::ToolState,
    /// The Knockout panel's steps, draft shirt color and highlight.
    pub ko: knockout_ui::KoUi,
    /// Printer › Print LPI test sheet… dialog.
    pub lpi: lpi::LpiUi,
    /// File › Export… (`export.rs`).
    pub export: export::ExportUi,
    /// Printers on the computer's own driver (`sysprint.rs`).
    pub sys: sysprint::SysUi,
    /// Printers on OpenDTF's own driver (`escp_ui.rs`).
    pub escp: escp_ui::EscpUi,
    /// The added system printer this sheet prints on (saved in the
    /// project; `escp:<id>` for a printer on OpenDTF's driver); `None` is
    /// the M1630.
    pub sheet_printer: Option<String>,
    /// File › Customer proof… (`proof.rs`).
    pub proof: proof::ProofUi,
    /// Settings › Costs & pricing's fields (`pricing.rs`).
    pub pricing_fields: pricing::Fields,
    /// Shirt size ▾, One copy per size… and Settings › Media & layout › Shirt sizes.
    pub shirt: shirt::ShirtUi,
    prepare_job: Latest<Result<print::Prepared, String>>,
    /// Artwork and projects loading on workers.
    imports: importer::Imports,
    /// The running job's progress, written by the print worker.
    print_progress: Option<Arc<Mutex<print::Progress>>>,
    /// Shared with the printer service thread (`device.rs`).
    device: device::Handle,
    waker: Option<rune::Waker>,
    /// The open project: its file, saved state, recent files, recovery.
    pub project: project::Session,
    /// Named print presets (Output section).
    pub presets: presets::Presets,
    /// Ink and film prices (cost estimates).
    pub prices: cost::Prices,
    /// The cost popover's price fields: ink (all), K C M Y W, film.
    pub price_fields: [NumberFieldState; 7],
    /// The status bar's cost popover is open.
    pub cost_open: bool,
    /// The status bar's update notice is open.
    pub update_open: bool,
    /// The update check's last finished generation this state has seen.
    pub update_seen: u64,
    /// When this run last asked GitHub on its own (seconds since 1970; 0 =
    /// not yet): every launch, then every [`update::CHECK_EVERY`].
    update_tried_at: u64,
    /// Preferences (defaults, theme, behavior) and their window.
    pub prefs: prefs::PrefsUi,
    /// [`State::ink_overlaps`] for the last layout it saw.
    pub overlap_cache: std::cell::RefCell<Option<OverlapCache>>,
    /// The overlap check's ink masks, by working image.
    ink_masks: std::cell::RefCell<overlap::MaskCache>,
    /// The status bar's Preflight popover is open.
    pub preflight_open: bool,
    /// The job queue and the print history (`queue.rs`).
    pub jobs: queue::Queue,
    /// A queued job being composed and woven for the printer.
    queue_prep: Latest<Result<print::Prepared, String>>,
    /// The hot folder's watcher (started the first time it's switched on).
    pub hot: Option<hotfolder::Watcher>,
    /// "Print sheet": the sheet as it was when the dialog opened; it joins
    /// the queue as its active job when the print is confirmed.
    pub print_now: Option<queue::QueueJob>,
    /// First launch of a new install: "Welcome to OpenDTF" asks which
    /// printer you use; the choice made so far (a printer = true, "No
    /// printer" = false). With a printer, [`Self::welcome_model`] says which.
    pub welcome: Option<bool>,
    /// The welcome dialog's printer card (M1630 Pro unless changed).
    pub welcome_model: opendtf_protocol::model::PrinterModel,
    /// The welcome dialog's "Keep OpenDTF up to date automatically".
    pub welcome_updates: bool,
    /// First-run onboarding (and Help › Set up OpenDTF again…, Quick tour).
    pub onboard: Option<onboard::Onboard>,
    /// The automatic update's download and its stage (`updater.rs`).
    pub updater: updater::Updater,
    /// The download generation this state has seen.
    pub updater_seen: u64,
    /// How this copy was installed (how it updates itself).
    pub install_kind: update_install::Kind,
    /// Restart to install: open OpenDTF again after installing.
    pub update_restart: bool,
    /// "What's new in OpenDTF X", after an update.
    pub whats_new: Option<updater::WhatsNew>,
    /// Scenes only: the version the update UI shows (never set otherwise;
    /// real version reporting is unchanged).
    pub scene_version: Option<&'static str>,
    /// Tests: act as if this build had (`Some(true)`) or lacked
    /// (`Some(false)`) an update signing key; `None` = the embedded one.
    #[cfg(test)]
    pub update_test_key: Option<bool>,
    /// Tests: the update helpers that would have been started.
    #[cfg(test)]
    pub update_helpers: Vec<update_install::Plan>,
    /// Tests: how many times the printer service thread was started (tests
    /// never start the real one).
    #[cfg(test)]
    pub service_spawns: u32,
    /// Tests: print on this simulated printer instead of USB.
    #[cfg(test)]
    pub sim_printer: Option<Box<dyn FnMut() -> opendtf_usb::printer::Printer + Send>>,
    /// Tests: the driver switch's fake (never PowerShell or UAC).
    #[cfg(test)]
    pub driver_fake: Option<driver::Fake>,
    /// Tests: pause each simulated job as it starts.
    #[cfg(test)]
    pub sim_pause_at_start: bool,
}

/// Edits still to apply to an item for printing: source, edits, halftone.
pub type Pending = (Arc<RgbaImage>, Edits, Option<ArtHalftone>);

/// A finished preview: item index, width and image it was rendered for.
type RenderDone = (usize, f32, Arc<RgbaImage>, Result<Rendered, String>);

impl Default for State {
    fn default() -> Self {
        let media = Media::default();
        let text = TextSpec::default();
        let prices = cost::Prices::default();
        let mut s = Self {
            roll_mm: media.width_mm(),
            media,
            media_fields: std::array::from_fn(|_| NumberFieldState::new(None)),
            spacing_mm: 5.0,
            gang: gang::Gang::default(),
            items: Vec::new(),
            selection: Vec::new(),
            marquee: None,
            align_media: false,
            print: Print::default(),
            color: color::ColorSettings::new(),
            tool: Tool::Select,
            halftone: Halftone::default(),
            layer: 0,
            original_view: true,
            preview_folded: false,
            hist_mode: HistMode::Rgb,
            hist_ms: None,
            inch: true,
            rulers: true,
            zoom: ZOOM_100,
            view_size: [0.0, 0.0],
            pan: [0.0, 0.0],
            space_hand: false,
            nav_grab: None,
            // Only Arrange starts open: it's what you need right after placing art.
            collapsed: [false, true, true, true, true, true],
            open: None,
            value_edit: None,
            value_field: NumberFieldState::new(None),
            menubar: MenubarState::new(),
            help: None,
            zoom_field: NumberFieldState::new(None),
            zoom_menu: false,
            hires: Default::default(),
            drop_over: None,
            msg_seen: None,
            msg_log: Vec::new(),
            msg_unread: false,
            msg_log_open: false,
            notices_open: false,
            notice_pick: None,
            bar_w: 0.0,
            fields: std::array::from_fn(|_| NumberFieldState::new(None)),
            gesture: None,
            snap_guides: Vec::new(),
            message: None,
            usb: None,
            link: device::Link::Absent,
            crop: FULL,
            crop_fields: std::array::from_fn(|_| NumberFieldState::new(None)),
            bg: BgArea::default(),
            bg_area: 0,
            bg_adding: false,
            text_edit: TextEdit::new(&text.text),
            text_editing: None,
            caret_on: true,
            text_draft: None,
            font_query: TextEdit::new(""),
            recent_fonts: Vec::new(),
            font_hi: None,
            font_before: None,
            text_gesture: None,
            text_job: Latest::default(),
            text_inflight: false,
            text_next: None,
            text_epoch: 0,
            fit_fields: std::array::from_fn(|_| NumberFieldState::new(None)),
            bar_fields: std::array::from_fn(|_| NumberFieldState::new(None)),
            bar_text_size: NumberFieldState::new(None),
            bar_stroke: NumberFieldState::new(None),
            picker: None,
            picker_fields: std::array::from_fn(|_| NumberFieldState::new(None)),
            picker_hex: TextEdit::new(""),
            picker_hex_focused: false,
            crop_ratio_fields: std::array::from_fn(|_| NumberFieldState::new(None)),
            crop_custom: None,
            text,
            undo: Vec::new(),
            redo: Vec::new(),
            undo_bytes_max: undo_bytes_max(),
            pending: None,
            sheet_base: SheetSettings {
                print: Print::default(),
                media,
                spacing_mm: 5.0,
                color: project::ColorFile::default(),
            },
            last_sheet: None,
            sheet_hold: 0,
            editing: false,
            last_nudge: None,
            ink_gen: 0,
            queue: VecDeque::new(),
            inflight: false,
            latest: Latest::default(),
            processing: false,
            proc_job: Latest::default(),
            proc_epoch: Arc::new(AtomicU64::new(0)),
            live_inflight: false,
            live_job: Latest::default(),
            settle: Latest::default().debounce(SETTLE),
            proof_job: Latest::default().debounce(PROOF_DEBOUNCE),
            seq: 0,
            live_ms: None,
            compare: compare::CompareState::default(),
            folded: Vec::new(),
            crop_aspect: 0,
            print_flow: PrintFlow::Idle,
            banner: None,
            banner_title: "Print failed".into(),
            maint_open: false,
            sched: schedule::Phase::Idle,
            sched_result: None,
            sched_edit: None,
            full_maint_confirm: false,
            daily_open: false,
            daily_was_ready: false,
            awake: None,
            placement_pending: None,
            awake_checked: None,
            battery_warn: None,
            waste_answer: None,
            waste_paused: None,
            waste_run_confirm: None,
            travel_ui: None,
            align_pick: None,
            choke_pick: None,
            model_ask_dismissed: false,
            profile_confirm_open: false,
            model_pick: None,
            sched_wait: None,
            port_prompt: None,
            port_prompt_later: Vec::new(),
            port_drift_told: Vec::new(),
            cancel_confirm: false,
            driver_close_confirm: false,
            panel_cancel_asked: false,
            jog_open: false,
            one_off_from: None,
            details_tabs: crate::view_details::Kind::OPENS_ON,
            m1630_details: false,
            hold: None,
            hold_queued: false,
            jog_step: 1,
            feed_step: 1,
            tools: tools::ToolState::default(),
            ko: knockout_ui::KoUi::default(),
            lpi: lpi::LpiUi::default(),
            export: export::ExportUi::default(),
            sys: sysprint::SysUi::default(),
            escp: escp_ui::EscpUi::default(),
            sheet_printer: None,
            proof: proof::ProofUi::default(),
            pricing_fields: pricing::Fields::default(),
            shirt: shirt::ShirtUi::default(),
            prepare_job: Latest::default(),
            imports: Default::default(),
            print_progress: None,
            device: device::Handle::default(),
            waker: None,
            project: project::Session::default(),
            presets: presets::Presets::default(),
            price_fields: cost::price_fields(&prices),
            prices,
            cost_open: false,
            update_open: false,
            update_seen: 0,
            update_tried_at: 0,
            prefs: prefs::PrefsUi::default(),
            overlap_cache: Default::default(),
            ink_masks: Default::default(),
            preflight_open: false,
            jobs: queue::Queue::default(),
            queue_prep: Latest::default(),
            hot: None,
            print_now: None,
            welcome: None,
            welcome_model: opendtf_protocol::model::PrinterModel::Pro,
            welcome_updates: true,
            onboard: None,
            updater: updater::Updater::default(),
            updater_seen: 0,
            install_kind: update_install::Kind::NoticeOnly(update_install::NOTICE_DEV),
            update_restart: false,
            whats_new: None,
            scene_version: None,
            #[cfg(test)]
            update_test_key: None,
            #[cfg(test)]
            update_helpers: Vec::new(),
            #[cfg(test)]
            service_spawns: 0,
            #[cfg(test)]
            sim_printer: None,
            #[cfg(test)]
            driver_fake: None,
            #[cfg(test)]
            sim_pause_at_start: false,
        };
        // The canvas's printable width (the film less the guard and reach).
        s.refresh_roll();
        s.settle_sheet();
        s.project.mark_saved(s.fingerprint());
        s
    }
}

/// The printer's feed calibration from printer.toml (Settings ›
/// Calibration): 0 in tests and headless renders, which never read the
/// user's settings.
/// The user's film edge adjustment for the chosen printer, tenths of a mm
/// (printer.toml; 0 in tests and headless renders).
fn film_edge_adjust() -> i32 {
    if cfg!(test) || headless() {
        0
    } else {
        opendtf_protocol::profile::PrinterProfile::load()
            .0
            .film_edge_adjust
    }
}

#[cfg(test)]
thread_local! {
    /// Tests: act as the Windows build for the driver checks.
    pub static TEST_WINDOWS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Windows (or a test standing in for it).
pub fn windows() -> bool {
    #[cfg(test)]
    if TEST_WINDOWS.with(|c| c.get()) {
        return true;
    }
    cfg!(windows)
}

/// Tooltip and message while the printer is still on the Lancelot driver.
pub const DRIVER_BLOCKED: &str = "The printer is still using the Lancelot driver, so OpenDTF \
     can't control it. Use Switch to OpenDTF driver… in the printer menu first.";

#[cfg(test)]
thread_local! {
    /// Tests: the far-guard adjustment printer.toml would hold.
    pub static TEST_FAR_ADJUST: std::cell::Cell<i32> = const { std::cell::Cell::new(0) };
}

/// The user's far-guard adjustment for the chosen printer, tenths of a mm
/// (printer.toml; 0 in tests and headless renders).
fn far_guard_adjust() -> i32 {
    #[cfg(test)]
    {
        TEST_FAR_ADJUST.with(|c| c.get())
    }
    #[cfg(not(test))]
    if headless() {
        0
    } else {
        opendtf_protocol::profile::PrinterProfile::load()
            .0
            .far_guard_adjust
    }
}

fn feed_adjust() -> i32 {
    if cfg!(test) || headless() {
        0
    } else {
        opendtf_protocol::profile::PrinterProfile::load()
            .0
            .feed_adjust
    }
}

/// The whole image as a crop box.
pub const FULL: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

impl State {
    fn new() -> Self {
        let mut s = Self::default();
        s.refresh_roll();
        // Tests never read or write the real settings folder.
        if !headless() && !cfg!(test) {
            s.color.load_saved();
            s.printer_profile_defaults();
            if let Some(dir) = project::settings_dir() {
                s.project.open_store(&dir);
                s.presets.load(&dir);
                s.prices = cost::Prices::load(&dir);
                s.price_fields = cost::price_fields(&s.prices);
                s.init_prefs(&dir);
                s.install_kind = update_install::detect();
                s.finish_previous_update();
                s.jobs = queue::Queue::load(&dir.join(queue::DIR));
                s.jobs.ui.film_field.set_value(s.jobs.film_left_m);
                // Extracted ZIP archives are temporary.
                let root = import::imports_root();
                std::thread::spawn(move || import::clean_imports(&root, import::KEEP_IMPORTS));
            }
            // Settings files that were damaged or newer: say so once.
            let warnings = store::take_warnings();
            if !warnings.is_empty() {
                s.banner_title = "Settings recovered".into();
                s.banner = Some(warnings.join("\n"));
            }
        }
        // Headless renders never touch USB (not even listing devices), and
        // neither does design-only mode (Settings › General › Printer tools off) or a
        // first launch that hasn't been answered yet.
        if !headless() && s.printer_tools() && s.welcome.is_none() {
            s.scan_usb();
        }
        s.sync_media_fields();
        s.settle_sheet();
        s.project.mark_saved(s.fingerprint());
        s
    }

    /// A printer profile is loaded: full-scale ink as when it was chosen
    /// (see view::PROFILE_DOT_MAX), and its reference chain if none was
    /// chosen yet (first launch on this machine, or a settings file from
    /// before auto-reference).
    fn printer_profile_defaults(&mut self) {
        if self.color.printer.is_some() {
            self.print.dot_max = view::PROFILE_DOT_MAX;
            if self.color.reference.is_none() {
                let dirs = self.color.reference_dirs();
                if self.color.auto_reference(&dirs) {
                    self.color.save();
                }
            }
        }
    }

    pub fn scan_usb(&mut self) {
        self.usb = device::probe_printer();
        self.link = if self.usb.is_some() {
            device::Link::Checking
        } else {
            device::Link::Absent
        };
    }

    /// Nothing runs on the print worker and no print dialog is up.
    pub fn idle(&self) -> bool {
        matches!(self.print_flow, PrintFlow::Idle) && !print::busy() && self.jobs.active.is_none()
    }

    /// A modal dialog or panel is up (shortcuts wait).
    pub fn modal_open(&self) -> bool {
        self.project.dialog_open()
            || self.print_flow.dialog_open()
            || self.sys.dialog.is_some()
            || matches!(self.print_flow, PrintFlow::MaintConfirm(_))
            || self.help.is_some()
            || self.maint_open
            || self.full_maint_confirm
            || self.daily_open
            || self.waste_answer.is_some()
            || self.travel_ui.is_some()
            || self.align_pick.is_some()
            || self.choke_pick.is_some()
            || self.model_ask_open()
            || self.profile_confirm_open
            || self.cancel_confirm
            || self.driver_close_confirm
            || self.jog_open
            || self.prefs.open
            || self.gang.dialog_open()
            || self.lpi.open
            || self.export.open
            || self.proof.open
            || self.welcome.is_some()
            || self.onboard.is_some()
            || self.whats_new.is_some()
    }

    /// "Start printer": run the saved start-up script, or (with `capture`)
    /// extract it from the user's capture, save it and run it. Runs on the
    /// printer service thread; refused there while a job prints.
    pub fn request_start(&mut self, capture: Option<PathBuf>) {
        if self.refuse_printer_off() {
            return;
        }
        if let Ok(mut d) = self.device.lock() {
            d.request = Some(match capture {
                Some(p) => device::Request::StartFrom(p),
                None => device::Request::Start,
            });
        }
        self.message = Some("Starting the printer…".into());
    }

    /// Windows: switch the printer's USB driver (Settings › M1630, Settings ›
    /// General › Printer tools). The printer service lets go of the printer while the
    /// switch runs, then looks at it again. Refused while a job prints. To
    /// OpenDTF's driver, it first checks that Colorbox isn't running (it
    /// holds the printer) and then doesn't ask Windows for permission.
    pub fn switch_driver(&mut self, to: driver::Target) {
        self.start_driver_switch(to, false);
    }

    /// "Close Colorbox and install driver…": ask first (never closed
    /// without this confirmation).
    pub fn ask_close_colorbox(&mut self) {
        if self.driver_switch_refused().is_none() {
            self.driver_close_confirm = true;
        }
    }

    /// Confirmed: close Colorbox, then switch to OpenDTF's driver. If
    /// Colorbox doesn't close, Windows isn't asked.
    pub fn confirm_close_colorbox(&mut self) {
        self.driver_close_confirm = false;
        self.start_driver_switch(driver::Target::OpenDtf, true);
    }

    pub fn dismiss_close_colorbox(&mut self) {
        self.driver_close_confirm = false;
    }

    /// Why the driver can't be switched now.
    fn driver_switch_refused(&self) -> Option<&'static str> {
        if print::busy() {
            return Some("Switch the driver after the print job has finished.");
        }
        if self.jobs.armed || self.jobs.active.is_some() {
            return Some(
                "The print queue is running. Pause the queue and let the current job finish, \
                 then switch the driver.",
            );
        }
        None
    }

    fn start_driver_switch(&mut self, to: driver::Target, close_first: bool) {
        if let Some(why) = self.driver_switch_refused() {
            self.message = Some(why.into());
            return;
        }
        let Some(ops) = self.driver_ops() else { return };
        if let Ok(mut d) = self.device.lock() {
            d.hands_off = true;
        }
        let dev = self.device.clone();
        let started = driver::switch(to, close_first, ops, move || {
            if let Ok(mut d) = dev.lock() {
                d.hands_off = false;
                d.request = Some(device::Request::Recheck);
            }
        });
        if !started {
            if let Ok(mut d) = self.device.lock() {
                d.hands_off = false;
            }
            return;
        }
        self.message = Some(
            match (to, close_first) {
                (driver::Target::OpenDtf, true) => {
                    "Closing Colorbox, then switching the printer driver (Windows asks for \
                     permission)…"
                }
                (driver::Target::OpenDtf, false) => {
                    "Checking that Colorbox is closed, then switching the printer driver \
                     (Windows asks for permission)…"
                }
                (driver::Target::Lancelot, _) => {
                    "Switching the printer driver (Windows asks for permission)…"
                }
            }
            .into(),
        );
    }

    #[cfg(not(test))]
    fn driver_ops(&self) -> Option<Box<dyn driver::Ops>> {
        driver::RealOps::boxed()
    }

    /// Tests: a fake switch when one is set (never PowerShell).
    #[cfg(test)]
    fn driver_ops(&self) -> Option<Box<dyn driver::Ops>> {
        self.driver_fake
            .clone()
            .map(|f| Box::new(f) as Box<dyn driver::Ops>)
    }

    /// Pick up a finished driver switch: its outcome in the status bar, and
    /// whether OpenDTF's driver is staged (saved in the preferences).
    fn poll_driver(&mut self) -> bool {
        let mut changed = false;
        if let Some(fin) = driver::take_finished() {
            self.message = Some(fin.note);
            changed = true;
        }
        if let Some(staged) = driver::take_staged_change()
            && staged != self.prefs.prefs.driver_staged
        {
            self.set_prefs(|p| p.driver_staged = staged);
            changed = true;
        }
        changed
    }

    /// The sheet as the print pipeline sees it, plus the edits still to
    /// apply for items whose working image isn't made yet.
    fn sheet_jobs(&self) -> Vec<(print::SheetItem, Option<Pending>)> {
        self.items
            .iter()
            .map(|it| {
                (
                    print::SheetItem {
                        image: it.image.clone(),
                        x_mm: it.x_mm,
                        y_mm: it.y_mm,
                        w_mm: it.w_mm,
                        h_mm: it.h_mm(),
                        settings: {
                            let mut st = self.settings_for(it);
                            // A stale item is finished with `edits` before it
                            // prints: register the spot plane with those.
                            if st.spot_white.is_some()
                                && let Some(sp) = &it.spot
                            {
                                st.spot_white = Some(sp.plane_for(&it.edits));
                            }
                            st
                        },
                        name: it.name.clone(),
                    },
                    it.stale()
                        .then(|| (it.source.clone(), it.edits, it.halftone)),
                )
            })
            .collect()
    }

    /// The sheet as the print pipeline sees it (working images as they are).
    pub fn sheet_items(&self) -> Vec<print::SheetItem> {
        self.sheet_jobs().into_iter().map(|(it, _)| it).collect()
    }

    /// "Print sheet": prepare the job off-thread and open the confirmation.
    /// Edits still being applied are finished on the worker first, so the
    /// print always matches the edit stacks.
    pub fn request_print(&mut self) {
        self.jobs.ui.add_menu = false;
        // Printer tools off with a desktop printer added: only desktop
        // printers (the M1630 stays hidden).
        if self.desktop_print_only()
            && self.sheet_sys_printer().is_none()
            && self.sheet_escp_printer().is_none()
        {
            self.sheet_printer = match self.escp_printers().first() {
                Some(p) => Some(format!("{}{}", escp_ui::SHEET_PREFIX, p.id)),
                None => self.sys_printers().first().map(|p| p.name.clone()),
            };
            self.refresh_roll();
            self.sync_paper_media();
        }
        // A sheet set to a printer on OpenDTF's own driver.
        if self.sheet_escp_printer().is_some() {
            if self.escp.dialog.is_none() && !self.print_flow.dialog_open() {
                self.open_escp_print();
            }
            return;
        }
        // A sheet set to a printer on the computer's own driver.
        if self.sheet_sys_printer().is_some() {
            if self.sys.dialog.is_none() && !self.print_flow.dialog_open() {
                self.open_sys_print();
            }
            return;
        }
        if self.refuse_printer_off() || !self.idle() {
            return;
        }
        self.banner = None;
        if let Some(msg) = self.fit_problem() {
            self.print_flow = PrintFlow::Refused(msg);
            return;
        }
        self.print_flow = PrintFlow::Preparing;
        // The sheet as it is now: what prints, and what the queue and the
        // history keep of this job.
        let job = self.snapshot_job();
        let input = job.input.clone().expect("a new snapshot has its input");
        let auto_cut = self.auto_cut();
        self.print_now = Some(job);
        self.prepare_job.request(
            ((*input).clone(), auto_cut),
            |(input, auto_cut): (queue::JobInput, bool)| input.prepare(auto_cut, 0.0),
        );
    }

    /// On a cut sheet, artwork past the sheet's end can't print.
    fn fit_problem(&self) -> Option<String> {
        let len = self.media.fixed_length_mm()?;
        let over = self
            .items
            .iter()
            .filter(|i| i.y_mm + i.h_mm() > len + 0.5)
            .count();
        (over > 0).then(|| {
            format!(
                "{over} item(s) run past the end of the {} ({}). Move them up, \
                 shrink them, or switch to a roll.",
                if self.media.kind == MediaKind::Sheet {
                    "sheet"
                } else {
                    "fixed roll length"
                },
                self.fmt_len(len)
            )
        })
    }

    /// "Nozzle check": no preparation needed; open the confirmation.
    pub fn request_nozzle_check(&mut self) {
        self.maint_open = false;
        if self.refuse_printer_off() || !self.idle() {
            return;
        }
        self.banner = None;
        self.print_flow = PrintFlow::Confirm(Box::new(print::nozzle_check_job()));
    }

    /// Maintenance panel → an operation: open its confirmation.
    pub fn request_maint(&mut self, op: print::MaintOp) {
        self.maint_open = false;
        if self.refuse_printer_off() || !self.idle() {
            return;
        }
        // The cut moves the film and the carriage far out: only on a
        // started, idle printer (same rule as jog and feed).
        if op == print::MaintOp::Cut
            && let Err(e) = self.manual_ready()
        {
            self.message = Some(e.into());
            return;
        }
        self.banner = None;
        self.print_flow = PrintFlow::MaintConfirm(op);
    }

    /// The user confirmed at the printer: run it on the print worker.
    pub fn confirm_maint(&mut self) {
        let PrintFlow::MaintConfirm(op) = self.print_flow else {
            return;
        };
        if self.refuse_printer_off() {
            self.print_flow = PrintFlow::Idle;
            return;
        }
        self.print_flow = PrintFlow::Idle;
        if op == print::MaintOp::Cut
            && let Err(e) = self.manual_ready()
        {
            self.message = Some(e.into());
            return;
        }
        match print::start_maint(op, self.waker.clone()) {
            Ok(shared) => {
                let progress = shared.lock().map(|p| p.clone()).unwrap_or_default();
                self.print_progress = Some(shared);
                self.print_flow = PrintFlow::Maintaining { op, progress };
            }
            Err(e) => {
                self.banner_title = format!("{} failed", op.title());
                self.banner = Some(print::explain(&e));
            }
        }
    }

    // ── pause / cancel / jog ─────────────────────────────────────────

    /// Toolbar ⏸ / ▶: pause after the current pass, or resume.
    pub fn toggle_pause(&mut self) {
        let Some(p) = self.print_flow.printing() else {
            return;
        };
        let c = p.control.clone();
        match c.phase() {
            print::Phase::Running => {
                c.pause();
                self.message = Some("Pausing after the current pass…".into());
            }
            print::Phase::Pausing | print::Phase::Paused | print::Phase::PausedCapped => {
                c.resume();
                self.message = Some("Resuming…".into());
            }
            _ => {}
        }
    }

    /// Toolbar ⊗: ask before canceling.
    /// The weave a print of this sheet uses: the sheet's settings plus the
    /// two-way alignment saved for its speed.
    pub fn job_weave(&self) -> WeaveParams {
        self.weave_for(&self.print)
    }

    /// [`Self::job_weave`] for another sheet's print settings (a queued
    /// job): this printer's model, speed rule, alignment, feed calibration
    /// and modes, that sheet's weave and resolution.
    pub fn weave_for(&self, print: &Print) -> WeaveParams {
        let model = self.printer_model();
        // The original M1630 prints at one speed for now (Wellprint's move,
        // closest to Medium: its head-row offsets and home-ward fire start).
        let speed = if model.has_speeds() {
            print.speed
        } else {
            opendtf_protocol::pass::PrintSpeed::Medium
        };
        print
            .weave()
            .with_speed(speed)
            .with_home_adjust(self.prefs.prefs.bidi_adjust_for(speed))
            .with_model(model)
            .with_feed_adjust(feed_adjust())
            .with_mode(self.mode_for(print))
    }

    /// The sheet's automatic cutter, on a printer whose cutter OpenDTF
    /// drives (never on the original M1630 yet).
    pub fn auto_cut(&self) -> bool {
        self.print.auto_cut && self.printer_model().has_cutter()
    }

    /// Passes printed since the last completed head clean: the running
    /// print's live count, else the saved one.
    pub fn passes_since_clean(&self) -> u32 {
        self.print_flow
            .printing()
            .map_or(self.prefs.prefs.passes_since_clean, |p| {
                p.control.passes_since_clean()
            })
    }

    /// Mirror the running print's pass counter into the preferences, saving
    /// at the end, after a clean (it went down), or every
    /// [`print::SAVE_COUNTER_EVERY`] passes.
    fn sync_pass_counter(&mut self, live: u32, finished: bool) {
        let saved = self.prefs.prefs.passes_since_clean;
        if live == saved {
            return;
        }
        if live < saved {
            // The count went down: the head was cleaned during the print.
            self.waste_add(print::MaintOp::Clean);
        }
        if finished || live < saved || live - saved >= print::SAVE_COUNTER_EVERY {
            self.set_prefs(|p| p.passes_since_clean = live);
        }
    }

    /// Clean the head at the next safe point of the running print.
    pub fn request_clean_during_print(&mut self) {
        let Some(p) = self.print_flow.printing() else {
            return;
        };
        p.control.request_clean();
        self.message = Some(
            "The head will be cleaned after the current pass, with the carriage at home.".into(),
        );
    }

    /// A clean was asked for and hasn't started yet.
    pub fn clean_during_print_requested(&self) -> bool {
        self.print_flow
            .printing()
            .is_some_and(|p| p.control.clean_requested())
    }

    pub fn request_cancel_print(&mut self) {
        if self
            .print_flow
            .phase()
            .is_some_and(|p| !matches!(p, print::Phase::Canceling | print::Phase::Ended))
        {
            self.cancel_confirm = true;
        }
    }

    /// Confirmed: the driver stops at the next safe point and runs the safe
    /// stop (pump off, head off, carriage home, capped).
    pub fn confirm_cancel_print(&mut self) {
        self.cancel_confirm = false;
        if let Some(p) = self.print_flow.printing() {
            p.control.cancel();
            self.message = Some("Canceling: the current pass finishes, then the carriage goes home and the head is capped…".into());
        }
    }

    pub fn dismiss_cancel_print(&mut self) {
        self.cancel_confirm = false;
        // Withdraw the panel's question too (the driver redraws the panel).
        if let Some(p) = self.print_flow.printing() {
            p.control.dismiss_cancel_prompt();
        }
        self.panel_cancel_asked = false;
    }

    /// Jog / feed / home & cap are allowed: nothing runs on the print worker
    /// (no job, maintenance or start-up) and the printer is started.
    pub fn manual_ready(&self) -> Result<(), &'static str> {
        if !self.printer_tools() {
            return Err(printer_tools::OFF);
        }
        if !self.idle() || device::starting() {
            return Err("Busy: wait for the running job or start-up to finish.");
        }
        if self.link != device::Link::Ready {
            return Err("Start the printer first (it must be ready).");
        }
        Ok(())
    }

    /// Run a jog / feed / home & cap on the print worker.
    /// A printer-menu arrow has been held past [`print::HOLD_DELAY`]: keep
    /// moving until it's released (see [`print::start_hold`]).
    pub fn begin_hold(&mut self, m: print::HoldMove) {
        self.end_hold();
        if m.film() && !print::FLUID_FILM_HOLDS {
            return;
        }
        let signal = std::sync::Arc::new(print::HoldSignal::default());
        if let Err(e) = self.manual_ready() {
            // A click's step still running (tap, then hold): wait for it,
            // then go fluid, rather than refusing the hold.
            if matches!(
                self.print_flow,
                PrintFlow::Manual {
                    op: print::ManualOp::Jog(_)
                        | print::ManualOp::Feed(_)
                        | print::ManualOp::FeedBack(_),
                    ..
                }
            ) {
                self.hold = Some((m, signal));
                self.hold_queued = true;
            } else {
                self.message = Some(e.into());
            }
            return;
        }
        self.start_hold_now(m, signal);
    }

    fn start_hold_now(&mut self, m: print::HoldMove, signal: std::sync::Arc<print::HoldSignal>) {
        self.hold_queued = false;
        self.banner = None;
        match print::start_hold(m, signal.clone(), self.waker.clone()) {
            Ok(shared) => {
                let progress = shared.lock().map(|p| p.clone()).unwrap_or_default();
                self.print_progress = Some(shared);
                self.print_flow = PrintFlow::Manual {
                    op: print::ManualOp::Hold(m),
                    progress,
                };
                self.hold = Some((m, signal));
            }
            Err(e) => self.message = Some(e),
        }
    }

    /// The held arrow was released (or the press was canceled: Escape,
    /// focus loss, the menu closing): stop after the move in flight.
    pub fn end_hold(&mut self) {
        self.hold_queued = false;
        if let Some((_, signal)) = self.hold.take() {
            signal.release();
        }
    }

    /// While an arrow is held: refresh the worker's heartbeat and ask to be
    /// polled again well inside [`print::HOLD_DEADMAN`].
    pub fn tick_hold(&mut self, tx: &mut Tx) {
        let Some((_, signal)) = &self.hold else {
            return;
        };
        if signal.released() {
            self.hold = None;
            self.hold_queued = false;
            return;
        }
        signal.beat();
        if self.hold_queued && self.manual_ready().is_ok() {
            // The click's step finished and the arrow is still held: fluid now.
            let (m, signal) = self.hold.take().expect("held");
            self.start_hold_now(m, signal);
        }
        tx.wake_after(std::time::Duration::from_millis(80));
    }

    pub fn manual(&mut self, op: print::ManualOp) {
        if let Some(m) = self.driver_blocked() {
            self.message = Some(m.into());
            return;
        }
        if let Err(e) = self.manual_ready() {
            self.message = Some(e.into());
            return;
        }
        self.banner = None;
        match print::start_manual(op, self.waker.clone()) {
            Ok(shared) => {
                let progress = shared.lock().map(|p| p.clone()).unwrap_or_default();
                self.print_progress = Some(shared);
                self.print_flow = PrintFlow::Manual { op, progress };
            }
            Err(e) => self.message = Some(e),
        }
    }

    pub fn jog_mm(&self) -> f64 {
        opendtf_usb::jog::JOG_STEPS_MM[self.jog_step.min(2)]
    }

    pub fn feed_mm(&self) -> f64 {
        opendtf_usb::jog::FEED_STEPS_MM[self.feed_step.min(2)]
    }

    pub fn cancel_maint(&mut self) {
        if matches!(self.print_flow, PrintFlow::MaintConfirm(_)) {
            self.print_flow = PrintFlow::Idle;
        }
    }

    pub fn cancel_print(&mut self) {
        if self.print_flow.dialog_open() {
            self.prepare_job.cancel();
            self.print_flow = PrintFlow::Idle;
            self.drop_print_now();
        }
    }

    /// The Print dialog closed without printing: forget its snapshot.
    fn drop_print_now(&mut self) {
        if let Some(j) = self.print_now.take() {
            self.jobs.forget_files(&[j.info.files_id()]);
        }
    }

    /// The user confirmed at the printer: start the job on the print worker.
    pub fn confirm_print(&mut self) {
        let flow = std::mem::replace(&mut self.print_flow, PrintFlow::Idle);
        let PrintFlow::Confirm(prep) = flow else {
            self.print_flow = flow;
            return;
        };
        let nozzle_check = prep.plan.nozzle_check;
        match self.start_prepared(*prep) {
            Ok(()) if !nozzle_check => self.queue_print_now_started(),
            Ok(()) => {}
            Err(e) => {
                self.drop_print_now();
                self.banner_title = "Print failed".into();
                self.banner = Some(print::explain(&e));
            }
        }
        if nozzle_check {
            self.drop_print_now();
        }
    }

    /// The support log's one line per job: how it prints.
    pub fn job_log_line(&self, plan: &print::Plan) -> String {
        let model = self.printer_model();
        let (n, d) = model.feed();
        let adj = feed_adjust();
        format!(
            "job: {} passes, {} dpi{}, mirror {}, {}, feather {}, white {}, less white under \
             darks {}, color {}, feed {n}/{d} steps per nozzle ({:.2} steps/mm){}",
            plan.passes,
            plan.mode.label(),
            match (plan.mode.drops, self.print.large_drops) {
                (3, _) => ", 3 drops",
                (_, true) => ", 2 drops",
                _ => ", small drops only",
            },
            if self.print.mirror { "on" } else { "off" },
            plan.direction.label().to_lowercase(),
            plan.feather.label().to_lowercase(),
            plan.white_volume.name(),
            if self.print.dark_reduce > 0.0 {
                format!("{:.0} %", self.print.dark_reduce * 100.0)
            } else {
                "off".into()
            },
            self.color.printer_name(self.color_builtin()),
            model.y_steps_per_mm(),
            if adj == 0 {
                String::new()
            } else {
                format!(", calibrated {:+.2} %", adj as f64 / 100.0)
            }
        )
    }

    /// Start a prepared job on the print worker (the Print dialog's and the
    /// queue's): the clean during long prints with the pass counter carried
    /// over from earlier jobs.
    fn start_prepared(&mut self, prep: print::Prepared) -> Result<(), String> {
        if !self.printer_tools() {
            return Err(printer_tools::OFF.into());
        }
        let plan = prep.plan.clone();
        let nozzle_check = plan.nozzle_check;
        if !nozzle_check && plan.align.is_none() {
            support::info(self.job_log_line(&plan));
        }
        let shared = self.spawn_print(prep)?;
        let progress = shared.lock().map(|p| p.clone()).unwrap_or_default();
        // Clean during long prints (Preferences → Printer → Maintenance): the
        // saved pass counter carries over from earlier jobs.
        let every = self.prefs.prefs.clean_every_passes;
        progress
            .control
            .set_clean_interval((every > 0 && !nozzle_check).then_some(every));
        progress
            .control
            .set_passes_since_clean(self.prefs.prefs.passes_since_clean);
        self.print_progress = Some(shared);
        self.print_flow = PrintFlow::Printing { plan, progress };
        Ok(())
    }

    #[cfg(not(test))]
    fn spawn_print(
        &mut self,
        prep: print::Prepared,
    ) -> Result<Arc<Mutex<print::Progress>>, String> {
        print::start(prep, self.waker.clone())
    }

    /// Tests: the simulated printer when one is set (never USB).
    #[cfg(test)]
    fn spawn_print(
        &mut self,
        prep: print::Prepared,
    ) -> Result<Arc<Mutex<print::Progress>>, String> {
        let Some(open) = self.sim_printer.as_mut() else {
            return Err("tests never print over USB".into());
        };
        let shared = print::start_on(prep, open())?;
        if self.sim_pause_at_start
            && let Ok(p) = shared.lock()
        {
            p.control.pause();
        }
        Ok(shared)
    }

    /// Pick up a finished preparation and the print worker's progress.
    fn poll_print(&mut self) -> bool {
        let mut changed = false;
        if let Some(r) = self.prepare_job.take()
            && matches!(self.print_flow, PrintFlow::Preparing)
        {
            self.print_flow = match r {
                Ok(p) => PrintFlow::Confirm(Box::new(p)),
                Err(e) => PrintFlow::Refused(e),
            };
            changed = true;
        }
        if let Some(shared) = &self.print_progress {
            let now = shared.lock().map(|p| p.clone()).unwrap_or_default();
            let printing = self.print_flow.printing().is_some();
            if printing {
                self.sync_pass_counter(now.control.passes_since_clean(), now.finished.is_some());
            }
            if let Some(done) = now.finished.clone() {
                self.print_progress = None;
                self.worker_finished(&done);
                let maint = self.print_flow.maintaining().map(|(op, _)| op);
                let manual = self.print_flow.manual();
                let sheet_plan = match &self.print_flow {
                    PrintFlow::Printing { plan, .. } if !plan.nozzle_check => Some(plan.clone()),
                    _ => None,
                };
                // The alignment strip printed: ask which block lined up.
                if let PrintFlow::Printing { plan, .. } = &self.print_flow
                    && let Some(speed) = plan.align
                    && done.is_ok()
                {
                    let current = plan.home_adjust;
                    self.align_printed(speed, current);
                }
                // The white choke test printed: ask which block is cleanest.
                if let PrintFlow::Printing { plan, .. } = &self.print_flow
                    && let Some(current) = plan.choke_test
                    && done.is_ok()
                {
                    self.choke_printed(current);
                }
                // Ink into the waste bottle.
                if let Some(op) = maint
                    && done.is_ok()
                {
                    self.waste_add(op);
                }
                // Any completed head clean starts the count again.
                if matches!(
                    maint,
                    Some(print::MaintOp::Clean | print::MaintOp::PowerFlush)
                ) && done.is_ok()
                {
                    self.set_prefs(|p| p.passes_since_clean = 0);
                }
                self.print_flow = PrintFlow::Idle;
                self.cancel_confirm = false;
                if let Some(op) = manual {
                    match done {
                        Ok(_) => {
                            self.message = Some(match op {
                                print::ManualOp::HomeAndCap => {
                                    "Carriage home; head capped.".to_string()
                                }
                                print::ManualOp::Feed(mm) => format!("Fed the film {mm:.0} mm."),
                                print::ManualOp::FeedBack(mm) => {
                                    format!("Pulled the film back {mm:.0} mm.")
                                }
                                print::ManualOp::ManualCut => {
                                    "Film cut (manual cutter); head capped.".to_string()
                                }
                                print::ManualOp::Jog(_) => format!(
                                    "{} · the head is uncapped: Home & cap when done.",
                                    now.last
                                ),
                                print::ManualOp::Hold(m) | print::ManualOp::PanelHold(m)
                                    if m.carriage() && !now.last.contains("capped") =>
                                {
                                    format!(
                                        "{} · the head is uncapped: Home & cap when done.",
                                        now.last
                                    )
                                }
                                print::ManualOp::Hold(_) | print::ManualOp::PanelHold(_) => {
                                    now.last.clone()
                                }
                                print::ManualOp::MeasureTravel => {
                                    // The dialog says whether it measured.
                                    "Carriage travel walk ended; head capped.".to_string()
                                }
                            })
                        }
                        Err(e) => {
                            self.banner_title = format!("{} failed", op.title());
                            self.banner = Some(print::explain(&e));
                        }
                    }
                    return true;
                }
                // A sheet job: the queue records it, and stops on an error
                // or a cancel (its banner then says why).
                let queue_stopped = sheet_plan
                    .as_ref()
                    .is_some_and(|plan| self.queue_job_ended(plan, &now, &done));
                if matches!(&done, Err(e) if e == print::CANCELED) {
                    self.message = Some(format!(
                        "Print canceled after {} of {} passes; carriage home, head capped.",
                        now.done, now.total
                    ));
                    return true;
                }
                match (done, maint) {
                    (Ok(secs), Some(op)) => {
                        self.message =
                            Some(format!("{} done in {secs:.0} s; head capped.", op.title()))
                    }
                    (Ok(secs), None) => {
                        self.message = Some(format!(
                            "Printed {} passes in {secs:.0} s; carriage parked.",
                            now.total
                        ))
                    }
                    (Err(_), None) if queue_stopped => {}
                    (Err(e), op) => {
                        self.banner_title = match op {
                            Some(op) => format!("{} failed", op.title()),
                            None => "Print failed".into(),
                        };
                        self.banner = Some(print::explain(&e));
                    }
                }
            } else if let PrintFlow::Printing { progress, .. }
            | PrintFlow::Maintaining { progress, .. }
            | PrintFlow::Manual { progress, .. } = &mut self.print_flow
            {
                *progress = now;
            }
            changed = true;
        }
        // "Cancel print?" asked from the printer's panel (RETURN): mirror it
        // in the app's dialog; withdrawn there (RETURN again), close it.
        if let Some(asked) = self
            .print_flow
            .printing()
            .map(|p| p.control.cancel_prompt())
            && asked != self.panel_cancel_asked
        {
            self.panel_cancel_asked = asked;
            self.cancel_confirm = asked;
            if asked {
                self.message = Some("Front panel: cancel print? ENTER = yes, RETURN = no.".into());
            }
            changed = true;
        }
        let request = if let Ok(mut d) = self.device.lock() {
            d.jog_mm = self.jog_mm();
            d.feed_mm = self.feed_mm();
            d.manual_cutter = self.prefs.prefs.manual_cutter;
            // Design only: whatever the service last said is ignored (it
            // has been asked to stop), and so are the panel's keys.
            if !self.printer_tools() {
                d.changed = false;
                d.panel_request = None;
            }
            if d.changed {
                d.changed = false;
                self.usb = d.name.clone();
                self.link = d.link.clone();
                if let Some(n) = d.note.take() {
                    self.message = Some(n);
                }
                changed = true;
            }
            d.panel_request.take()
        } else {
            None
        };
        if let Some(a) = request {
            self.panel_action(a);
            changed = true;
        }
        if self.take_fast_startup_failure() {
            changed = true;
        }
        changed
    }

    /// A front-panel key or the Film Cutting Switch asked for `a`: run it
    /// through the same checked action as the toolbar / menus (the panel
    /// had its own confirm screen for anything that moves or uses ink).
    pub fn panel_action(&mut self, a: panel::PanelAction) {
        use panel::PanelAction as A;
        if let Err(e) = self.manual_ready() {
            self.message = Some(format!("Front panel: {e}"));
            if let Ok(mut d) = self.device.lock() {
                d.panel_note = Some("Busy".into());
            }
            return;
        }
        let what = match a {
            A::Jog(mm) => {
                self.manual(print::ManualOp::Jog(mm));
                print::ManualOp::Jog(mm).running()
            }
            A::Feed(mm) => {
                self.manual(print::ManualOp::Feed(mm));
                print::ManualOp::Feed(mm).running()
            }
            A::FeedBack(mm) => {
                self.manual(print::ManualOp::FeedBack(mm));
                print::ManualOp::FeedBack(mm).running()
            }
            A::HomeAndCap => {
                self.manual(print::ManualOp::HomeAndCap);
                print::ManualOp::HomeAndCap.running()
            }
            A::Hold(m) => {
                self.manual(print::ManualOp::PanelHold(m));
                print::ManualOp::PanelHold(m).running()
            }
            A::ManualCut => {
                self.manual(print::ManualOp::ManualCut);
                print::ManualOp::ManualCut.running()
            }
            A::NozzleCheck => {
                self.banner = None;
                self.print_flow = PrintFlow::Confirm(Box::new(print::nozzle_check_job()));
                self.confirm_print();
                "Nozzle check".to_string()
            }
            A::Clean | A::Cut => {
                let op = if a == A::Clean {
                    print::MaintOp::Clean
                } else {
                    print::MaintOp::Cut
                };
                self.banner = None;
                self.print_flow = PrintFlow::MaintConfirm(op);
                self.confirm_maint();
                op.running().to_string()
            }
        };
        if self.print_flow.running() {
            self.message = Some(format!("Front panel: {what}"));
        }
    }

    // ── units ─────────────────────────────────────────────────────────

    /// mm → display units.
    pub fn to_unit(&self, mm: f32) -> f32 {
        if self.inch { mm / 25.4 } else { mm }
    }
    pub fn from_unit(&self, v: f32) -> f32 {
        if self.inch { v * 25.4 } else { v }
    }
    pub fn unit(&self) -> &'static str {
        if self.inch { "in" } else { "mm" }
    }
    pub fn fmt_len(&self, mm: f32) -> String {
        if self.inch {
            format!("{:.2} in", mm / 25.4)
        } else {
            format!("{mm:.0} mm")
        }
    }
    pub fn set_inch(&mut self, inch: bool) {
        self.inch = inch;
        self.sync_fields();
        self.sync_media_fields();
        self.sync_shirt_fields(false);
    }

    // ── fields ────────────────────────────────────────────────────────

    fn set_field(f: &mut NumberFieldState, v: Option<f64>) {
        if !f.is_focused() && !f.is_scrubbing() {
            f.set_value(v.map(|v| (v * 100.0).round() / 100.0));
        }
    }

    /// Refresh the X/Y/W/H fields from the selection (unless being typed
    /// in): the item's box, or the group's bounds with several selected.
    pub fn sync_fields(&mut self) {
        let vals = match self.selection_bounds() {
            Some(b) => b.map(|mm| Some(self.to_unit(mm) as f64)),
            None => [None; 4],
        };
        for (f, v) in self.fields.iter_mut().zip(vals) {
            Self::set_field(f, v);
        }
        for (f, v) in self.bar_fields.iter_mut().zip(vals) {
            Self::set_field(f, v);
        }
        self.sync_crop_fields();
        self.sync_fit_fields();
        self.sync_text_bar();
    }

    /// The options bar's text size and outline width, from the text tool.
    pub fn sync_text_bar(&mut self) {
        Self::set_field(&mut self.bar_text_size, Some(self.text.size_pt as f64));
        Self::set_field(&mut self.bar_stroke, Some(self.text.stroke_pt as f64));
    }

    /// Options bar → text size (pt), live on the selected text.
    pub fn set_text_size(&mut self, pt: f32) {
        if self.text.fit_mm.is_some() {
            self.set_text_fit(false);
        }
        self.text.size_pt = pt.clamp(4.0, 2000.0);
        self.text_live("size", true);
        self.sync_text_bar();
    }

    /// Options bar → paragraph alignment, live on the selected text.
    pub fn set_text_align(&mut self, a: textart::TextAlign) {
        self.text.align = a;
        self.text_live("align", true);
    }

    /// Options bar → outline width (pt; 0 = none), live on the selected text.
    pub fn set_text_stroke(&mut self, pt: f32) {
        self.text.stroke_pt = pt.clamp(0.0, 12.0);
        self.text_live("stroke", true);
        self.sync_text_bar();
    }

    /// Apply a committed field value (index 0..4 = X, Y, W, H). With several
    /// items X/Y move the group (W/H are read-only then).
    pub fn commit_field(&mut self, i: usize, v: Option<f64>) {
        let (Some(sel), Some(v), Some(b)) = (self.primary(), v, self.selection_bounds()) else {
            self.sync_fields();
            return;
        };
        let mm = self.from_unit(v as f32);
        if self.is_multi() && i >= 2 {
            self.sync_fields();
            return;
        }
        self.checkpoint();
        match i {
            0 => self.move_selection(mm - b[0], 0.0),
            1 => self.move_selection(0.0, mm - b[1]),
            2 => self.set_width(mm, true),
            _ => {
                let _ = sel;
                self.set_height(mm, true);
            }
        }
        self.sync_fields();
    }

    // ── selection ─────────────────────────────────────────────────────

    /// The primary selected item: the last one picked.
    pub fn primary(&self) -> Option<usize> {
        self.selection
            .last()
            .copied()
            .filter(|&i| i < self.items.len())
    }

    /// The primary item (editing tools act on it).
    pub fn item(&self) -> Option<&Item> {
        self.primary().and_then(|i| self.items.get(i))
    }

    /// Select one item (or nothing).
    pub fn select(&mut self, i: Option<usize>) {
        self.set_selection(i.into_iter().collect());
    }

    /// Replace the selection (order kept, duplicates and stale indices dropped).
    pub fn set_selection(&mut self, v: Vec<usize>) {
        let n = self.items.len();
        let mut out: Vec<usize> = Vec::with_capacity(v.len());
        for i in v {
            if i < n && !out.contains(&i) {
                out.push(i);
            }
        }
        let primary_changed = out.last() != self.selection.last();
        self.selection = out;
        if primary_changed {
            self.crop = FULL;
            self.reset_compare();
            self.text_gesture = None;
            // A text item's settings fill the Text tool, so its controls
            // edit it live.
            self.pick_text_item();
            self.follow_knockout_shirt();
        }
        self.sync_fields();
    }

    /// ⇧/⌘-click: add the item (as the primary) or take it out.
    pub fn toggle_select(&mut self, i: usize) {
        let mut v = self.selection.clone();
        match v.iter().position(|&j| j == i) {
            Some(p) => {
                v.remove(p);
            }
            None => v.push(i),
        }
        self.set_selection(v);
    }

    /// ⇧-click in the list: everything from the primary (the anchor) to `i`.
    /// The anchor stays primary, so further ⇧-clicks pivot around it.
    pub fn select_range(&mut self, i: usize) {
        let Some(a) = self.primary() else {
            self.select(Some(i));
            return;
        };
        let (lo, hi) = (a.min(i), a.max(i));
        let mut v: Vec<usize> = (lo..=hi).filter(|&j| j != a).collect();
        v.push(a);
        self.set_selection(v);
    }

    /// A click on item `i` with the modifiers held: plain picks it alone,
    /// ⌘ (Ctrl) toggles it; ⇧ toggles on the canvas and extends a range in
    /// the list (`list`).
    pub fn click_item(&mut self, i: usize, mods: rune::Mods, list: bool) {
        if mods.cmd || mods.ctrl {
            self.toggle_select(i);
        } else if mods.shift && list {
            self.select_range(i);
        } else if mods.shift {
            self.toggle_select(i);
        } else {
            self.select(Some(i));
        }
    }

    pub fn has_selection(&self) -> bool {
        self.primary().is_some()
    }

    /// More than one item is selected.
    pub fn is_multi(&self) -> bool {
        self.selection.len() > 1
    }

    pub fn is_selected(&self, i: usize) -> bool {
        self.selection.contains(&i)
    }

    pub fn select_all(&mut self) {
        // Keep the primary the primary (last).
        let p = self.primary();
        let mut v: Vec<usize> = (0..self.items.len()).filter(|&i| Some(i) != p).collect();
        v.extend(p);
        self.set_selection(v);
    }

    /// The bounds of `idx` in mm: x, y, w, h.
    pub fn bounds_of(&self, idx: &[usize]) -> Option<[f32; 4]> {
        let mut it = idx.iter().filter_map(|&i| self.items.get(i));
        let f = it.next()?;
        let mut b = [f.x_mm, f.y_mm, f.x_mm + f.w_mm, f.y_mm + f.h_mm()];
        for i in it {
            b[0] = b[0].min(i.x_mm);
            b[1] = b[1].min(i.y_mm);
            b[2] = b[2].max(i.x_mm + i.w_mm);
            b[3] = b[3].max(i.y_mm + i.h_mm());
        }
        Some([b[0], b[1], b[2] - b[0], b[3] - b[1]])
    }

    /// The selection's bounds (the item's box with one selected).
    pub fn selection_bounds(&self) -> Option<[f32; 4]> {
        self.bounds_of(&self.selection)
    }

    /// Move every selected item by (dx, dy) mm together, keeping their
    /// layout: the group stops at the media's left and right edges and the top.
    pub fn move_selection(&mut self, dx: f32, dy: f32) {
        let Some(b) = self.selection_bounds() else {
            return;
        };
        let dx = dx.clamp(-b[0], (self.roll_mm - b[0] - b[2]).max(-b[0]));
        let dy = dy.max(-b[1]);
        for &i in &self.selection {
            let it = &mut self.items[i];
            it.x_mm += dx;
            it.y_mm += dy;
        }
        self.sync_fields();
    }

    // ── marquee ───────────────────────────────────────────────────────

    /// A marquee drag on the empty canvas, in sheet mm. `add` (⇧ / ⌘ held at
    /// the press) adds what it touches to the selection it started with.
    pub fn marquee_drag(&mut self, phase: rune::Phase, start: [f32; 2], now: [f32; 2], add: bool) {
        match phase {
            rune::Phase::Down => {
                let base = if add {
                    self.selection.clone()
                } else {
                    Vec::new()
                };
                self.marquee = Some(Marquee {
                    start,
                    now: start,
                    base,
                    moved: false,
                });
                if !add {
                    self.select(None);
                }
            }
            rune::Phase::Move => {
                let Some(m) = &mut self.marquee else { return };
                m.now = now;
                m.moved = true;
                let r = m.rect();
                let mut v = m.base.clone();
                v.extend(marquee_hits(&self.items, r));
                self.set_selection(v);
            }
            rune::Phase::Up => {
                self.marquee = None;
            }
        }
    }

    /// Esc: stop picking, close the color picker, cancel the crop, then
    /// leave the tool, then deselect.
    pub fn escape(&mut self) {
        // Any armed eyedropper (the color picker's, the knockout's shirt
        // color, color replace) stops picking first.
        if self.tools.pick != tools::Pick::None {
            self.tools.pick = tools::Pick::None;
        } else if self.picker.is_some() {
            self.close_picker();
        } else if self.tool == Tool::Crop && self.crop != FULL {
            self.crop = FULL;
            self.sync_crop_fields();
        } else if self.tool != Tool::Select {
            self.set_tool(Tool::Select);
        } else {
            self.select(None);
        }
    }

    pub fn set_tool(&mut self, t: Tool) {
        if t != Tool::Text {
            self.commit_text_edit();
        }
        self.tool = t;
        self.tools.pick = tools::Pick::None;
        self.bg_adding = false;
        self.maint_open = false;
        self.reset_compare();
        self.crop = FULL;
        self.crop_aspect = 0;
        self.sync_crop_fields();
    }

    /// Fold or unfold an edit-panel group.
    pub fn toggle_group(&mut self, name: &'static str) {
        if let Some(i) = self.folded.iter().position(|g| *g == name) {
            self.folded.remove(i);
        } else {
            self.folded.push(name);
        }
    }

    /// The tool bar's Reset applies to something now.
    pub fn can_reset_tool(&self) -> bool {
        let Some(it) = self.item() else { return false };
        match self.tool {
            Tool::Crop => it.edits.crop.is_some() || self.crop != FULL,
            Tool::Adjust | Tool::RemoveBg | Tool::Wand | Tool::Halftone => {
                compare::without_tool(self.tool, it.edits, it.halftone) != (it.edits, it.halftone)
            }
            _ => false,
        }
    }

    /// The tool bar's Reset: undo this tool's edits on the selection (one
    /// undo step); the other tools' edits stay.
    pub fn reset_tool(&mut self) {
        if !self.can_reset_tool() {
            return;
        }
        match self.tool {
            // An unapplied box goes first (no edit, so no undo step); then
            // the applied crop (one undo step).
            Tool::Crop if self.crop != FULL => {
                self.crop = FULL;
                self.crop_custom = None;
                self.crop_aspect = 0;
                self.sync_crop_fields();
            }
            Tool::Crop => {
                self.clear_crop();
                self.sync_crop_fields();
            }
            t => {
                let Some(i) = self.primary() else { return };
                self.checkpoint();
                let it = &mut self.items[i];
                (it.edits, it.halftone) = compare::without_tool(t, it.edits, it.halftone);
                self.pump_proc();
            }
        }
    }

    /// Crop aspect (width / height) in normalized crop units for the
    /// selected item, oriented like the artwork; None = free.
    pub fn crop_ratio(&self) -> Option<f32> {
        let it = self.item()?;
        if let Some([w, h]) = self.crop_custom {
            if w <= 0.0 || h <= 0.0 {
                return None;
            }
            return Some(w / h * it.h_mm() / it.w_mm.max(1e-3));
        }
        let a = view_edit::CROP_ASPECTS.get(self.crop_aspect)?.1;
        if a <= 0.0 {
            return None;
        }
        let (w, h) = (it.w_mm, it.h_mm());
        // A portrait photo gets the portrait version (4:3 → 3:4).
        let a = if h > w { 1.0 / a } else { a };
        Some(a * h / w.max(1e-3))
    }

    /// Crop tool → aspect preset: the largest centered box of that shape.
    pub fn set_crop_aspect(&mut self, i: usize) {
        self.crop_aspect = i.min(view_edit::CROP_ASPECTS.len() - 1);
        self.crop_custom = None;
        self.apply_crop_shape();
    }

    /// The crop ratio as width : height on the artwork (the preset turned
    /// to the artwork's orientation, or the typed one); None = free.
    pub fn crop_ratio_wh(&self) -> Option<[f32; 2]> {
        if let Some(r) = self.crop_custom {
            return Some(r);
        }
        let it = self.item()?;
        let r = view_edit::preset_ratio(view_edit::CROP_ASPECTS.get(self.crop_aspect)?.0)?;
        Some(if it.h_mm() > it.w_mm && r[0] != r[1] {
            view_edit::swap_ratio(r)
        } else {
            r
        })
    }

    /// Options bar → crop to the artwork's own proportions.
    pub fn set_crop_original(&mut self) {
        let Some(it) = self.item() else { return };
        self.crop_custom = Some([it.w_mm, it.h_mm()]);
        self.apply_crop_shape();
    }

    /// Options bar ⇄: swap the crop ratio's width and height (a free box
    /// swaps its own proportions).
    pub fn swap_crop_ratio(&mut self) {
        let cur = self.crop_ratio_wh().or_else(|| {
            let c = self.crop_mm()?;
            (c[2] > 0.0 && c[3] > 0.0).then_some([c[2], c[3]])
        });
        if let Some(r) = cur {
            self.crop_custom = Some(view_edit::swap_ratio(r));
            self.apply_crop_shape();
        }
    }

    /// Options bar → a typed crop ratio (field 0 = W, 1 = H).
    pub fn commit_crop_ratio(&mut self, k: usize, v: Option<f64>) {
        let mut r = self.crop_ratio_wh().unwrap_or([1.0, 1.0]);
        match v {
            Some(v) if v > 0.0 && k < 2 => {
                r[k] = v as f32;
                self.crop_custom = Some(r);
                self.apply_crop_shape();
            }
            _ => self.sync_crop_fields(),
        }
    }

    /// The largest centered crop box of the current ratio (free: unchanged).
    fn apply_crop_shape(&mut self) {
        if let Some(r) = self.crop_ratio() {
            // r = normalized width / normalized height.
            let (w, h) = if r >= 1.0 { (1.0, 1.0 / r) } else { (r, 1.0) };
            self.crop = clamp_crop([(1.0 - w) / 2.0, (1.0 - h) / 2.0, w, h]);
        }
        self.sync_crop_fields();
    }

    /// Editing tools show the edited image on the canvas, not the print preview.
    pub fn shows_image(&self) -> bool {
        self.original_view || self.tool.edits()
    }

    // ── undo ──────────────────────────────────────────────────────────

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            items: self.items.clone(),
            selection: self.selection.clone(),
            ink_gen: self.ink_gen,
            sheet: self.sheet_now(),
            label: None,
        }
    }

    /// The sheet settings as they are now.
    pub fn sheet_now(&self) -> SheetSettings {
        SheetSettings {
            print: self.print,
            media: self.media,
            spacing_mm: self.spacing_mm,
            color: project::ColorFile::of(&self.color),
        }
    }

    /// Remember the sheet before a change (one undo step).
    pub fn checkpoint(&mut self) {
        self.sheet_changed();
        let snap = self.snapshot();
        self.push_undo(snap);
    }

    /// [`Self::checkpoint`], naming the step ("Undo Align").
    pub fn checkpoint_as(&mut self, label: &'static str) {
        self.checkpoint();
        if let Some(u) = self.undo.last_mut() {
            u.label = Some(label);
        }
    }

    fn push_undo(&mut self, snap: Snapshot) {
        self.undo.push(snap);
        if self.undo.len() > UNDO_MAX {
            self.undo.remove(0);
        }
        // Full-resolution images only the history holds: drop the oldest
        // steps while they add up to more than the budget.
        while self.undo.len() > 1 && self.history_bytes() > self.undo_bytes_max {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.last_nudge = None;
        self.text_gesture = None;
        self.last_sheet = None;
    }

    /// A sheet setting may have changed (the setters call this): one undo
    /// step per change, named after the setting. Repeats of the same
    /// setting within [`SHEET_COALESCE`] are one step; a repeat that lands
    /// back where the step started drops it.
    pub fn sheet_changed(&mut self) {
        if self.sheet_hold > 0 {
            return;
        }
        let now = self.sheet_now();
        if now == self.sheet_base {
            return;
        }
        let label = SheetSettings::label(&self.sheet_base, &now);
        self.sheet_step(now, label);
    }

    fn sheet_step(&mut self, now: SheetSettings, label: &'static str) {
        let coalesce = self
            .last_sheet
            .is_some_and(|(l, t)| l == label && t.elapsed() < SHEET_COALESCE)
            && self.undo.last().is_some_and(|u| u.label == Some(label));
        if coalesce {
            if self.undo.last().is_some_and(|u| u.sheet == now) {
                self.undo.pop();
            }
        } else {
            let base = std::mem::replace(&mut self.sheet_base, now.clone());
            let snap = Snapshot {
                sheet: base,
                label: Some(label),
                ..self.snapshot()
            };
            self.push_undo(snap);
        }
        self.sheet_base = now;
        self.last_sheet = Some((label, Instant::now()));
    }

    /// Several setting changes as one undo step called `label` (a preset,
    /// the Preferences' defaults).
    pub fn sheet_batch(&mut self, label: &'static str, f: impl FnOnce(&mut Self)) {
        self.sheet_changed();
        let before = (self.sheet_hold == 0).then(|| (self.items.clone(), self.selection.clone()));
        self.sheet_hold += 1;
        f(self);
        self.sheet_hold -= 1;
        if let Some((items, selection)) = before {
            let now = self.sheet_now();
            if now != self.sheet_base {
                self.last_sheet = None;
                self.sheet_step(now, label);
                // The items as they were (a narrower media clamps them).
                if let Some(u) = self.undo.last_mut() {
                    u.items = items;
                    u.selection = selection;
                }
            }
        }
    }

    /// The settings as they are now start the history (a project was
    /// loaded or created): no undo step for getting here.
    pub fn settle_sheet(&mut self) {
        self.sheet_base = self.sheet_now();
        self.last_sheet = None;
        self.undo.clear();
        self.redo.clear();
    }

    /// End the current setting step: the next change is a step of its own.
    pub fn sheet_break(&mut self) {
        self.last_sheet = None;
    }

    /// Bytes of images undo and redo keep alive that the sheet itself no
    /// longer uses (each image counted once).
    fn history_bytes(&self) -> u64 {
        let mut live = std::collections::HashSet::new();
        for it in &self.items {
            item_buffers(it, &mut |k, _| {
                live.insert(k);
            });
        }
        let mut seen = std::collections::HashSet::new();
        let mut total = 0;
        for snap in self.undo.iter().chain(&self.redo) {
            for it in &snap.items {
                item_buffers(it, &mut |k, b| {
                    if !live.contains(&k) && seen.insert(k) {
                        total += b;
                    }
                });
            }
        }
        total
    }

    /// Start of a pointer gesture: undoable if it changes something.
    pub fn begin_gesture(&mut self) {
        self.sheet_changed();
        self.pending = Some(self.snapshot());
    }

    /// End of a pointer gesture: `changed` = it moved or resized something.
    pub fn end_gesture(&mut self, changed: bool) {
        if let Some(snap) = self.pending.take()
            && changed
        {
            self.push_undo(snap);
        }
    }

    /// [`Self::end_gesture`], naming the step.
    pub fn end_gesture_as(&mut self, changed: bool, label: &'static str) {
        if let Some(p) = self.pending.as_mut() {
            p.label = Some(label);
        }
        self.end_gesture(changed);
    }

    /// One undo step for a whole slider drag: call on every change.
    pub fn slide(&mut self, done: bool) {
        if !self.editing {
            self.checkpoint();
        }
        self.editing = !done;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Edit menu: "Undo White mode" (or plain "Undo").
    pub fn undo_title(&self) -> String {
        match self.undo.last().and_then(|u| u.label) {
            Some(l) => format!("Undo {l}"),
            None => "Undo".into(),
        }
    }

    /// Edit menu: "Redo White mode" (or plain "Redo").
    pub fn redo_title(&self) -> String {
        match self.redo.last().and_then(|u| u.label) {
            Some(l) => format!("Redo {l}"),
            None => "Redo".into(),
        }
    }

    pub fn undo(&mut self) -> bool {
        // A setting changed in place (mid-drag) is a step of its own first.
        self.sheet_changed();
        let Some(snap) = self.undo.pop() else {
            return false;
        };
        let label = snap.label;
        let now = Snapshot {
            label,
            ..self.snapshot()
        };
        self.redo.push(now);
        self.restore(snap);
        self.message = Some(match label {
            Some(l) => format!("Undone: {l}."),
            None => "Undone.".into(),
        });
        true
    }

    pub fn redo(&mut self) -> bool {
        self.sheet_changed();
        let Some(snap) = self.redo.pop() else {
            return false;
        };
        let label = snap.label;
        let now = Snapshot {
            label,
            ..self.snapshot()
        };
        self.undo.push(now);
        self.restore(snap);
        self.message = Some(match label {
            Some(l) => format!("Redone: {l}."),
            None => "Redone.".into(),
        });
        true
    }

    /// Put the sheet settings back (undo / redo): no undo step of their own.
    /// Returns (every preview must re-render, the garment changed).
    fn restore_sheet(&mut self, sh: SheetSettings) -> (bool, bool) {
        let mut all = false;
        let garment = self.print.garment != sh.print.garment;
        self.apply_print(|p| *p = sh.print);
        if self.media != sh.media {
            self.media = sh.media;
            self.refresh_roll();
            self.sync_media_fields();
        }
        self.spacing_mm = sh.spacing_mm;
        if project::ColorFile::of(&self.color) != sh.color {
            self.apply_color_settings(|c| sh.color.apply(c));
            all = true;
        }
        self.sheet_base = self.sheet_now();
        self.last_sheet = None;
        (all, garment)
    }

    fn restore(&mut self, snap: Snapshot) {
        let (rerender, garment) = self.restore_sheet(snap.sheet);
        self.items = snap.items;
        let n = self.items.len();
        self.selection = snap.selection.into_iter().filter(|&i| i < n).collect();
        self.marquee = None;
        self.editing = false;
        self.last_nudge = None;
        self.crop = FULL;
        self.queue.clear();
        for i in 0..self.items.len() {
            let it = &self.items[i];
            if rerender
                || snap.ink_gen != self.ink_gen
                || it.preview.is_none()
                || (it.preview_w - it.w_mm).abs() >= 0.5
            {
                self.enqueue(i);
            }
        }
        self.pump_proc();
        if garment {
            self.request_proofs();
        }
        self.sync_fields();
    }

    // ── sheet & items ─────────────────────────────────────────────────

    /// Sheet length: the media's fixed length, or (auto) the bottom of the
    /// lowest item plus spacing, at least 100 mm. Rolls have no length cap.
    pub fn length_mm(&self) -> f32 {
        if let Some(l) = self.media.fixed_length_mm() {
            return l.max(10.0);
        }
        self.content_bottom().max(100.0)
    }

    fn content_bottom(&self) -> f32 {
        self.items
            .iter()
            .map(|i| i.y_mm + i.h_mm())
            .fold(0.0, f32::max)
    }

    fn next_spot(&self) -> (f32, f32) {
        // Like Colorbox: the first item sits at the printable area's corner
        // (0, 0 on the M1630, beside its film guard; inside a paper's
        // margins); later ones below the content, the gap apart.
        let [ox, oy] = self.gang_origin();
        (
            ox,
            if self.items.is_empty() {
                oy
            } else {
                (self.content_bottom() + self.spacing_mm).max(oy)
            },
        )
    }

    /// Place a new item at the next free spot and select it.
    fn push_item(&mut self, mut it: Item) {
        let (x, y) = self.next_spot();
        it.x_mm = x;
        it.y_mm = y;
        let room = if self.sheet_margins().is_some() {
            self.gang_width()
        } else {
            self.roll_mm
        };
        it.w_mm = it.w_mm.clamp(5.0, room.max(5.0));
        self.items.push(it);
        self.enqueue(self.items.len() - 1);
    }

    /// Pack items `start..` (just added) by bounding box with the sheet's
    /// gap, rotations and order, below the items that were there before.
    fn lay_out_new(&mut self, start: usize) {
        let sizes: Vec<[f32; 2]> = self.items[start..]
            .iter()
            .map(|it| [it.w_mm, it.h_mm()])
            .collect();
        if sizes.is_empty() {
            return;
        }
        let top = self.items[..start]
            .iter()
            .map(|it| it.y_mm + it.h_mm())
            .fold(None, |a: Option<f32>, b| Some(a.map_or(b, |a| a.max(b))))
            .map_or(0.0, |b| b + self.spacing_mm);
        // On a paper: inside its margins.
        let [ox, oy] = self.gang_origin();
        let top = top.max(oy);
        // The Auto-nest settings: shape-aware when that mode is chosen
        // (it keeps the box layout when that comes out shorter), packed as a
        // group below the existing content, which doesn't move.
        let l = self.nest_group(start).unwrap_or_else(|| {
            gang::nest_boxes(
                &sizes,
                self.gang_width(),
                self.spacing_mm,
                self.gang.turns,
                self.gang.order,
            )
        });
        for (it, p) in self.items[start..].iter_mut().zip(&l.at) {
            if p.turn % 4 != 0 {
                it.turn(p.turn);
            }
            it.x_mm = ox + p.x;
            it.y_mm = top + p.y;
        }
        self.sync_fields();
    }

    /// Text tool: add the typed text as a new item.
    pub fn add_text(&mut self) {
        if self.text_edit.text.trim().is_empty() {
            self.message = Some("Type some text first.".into());
            return;
        }
        let mut spec = TextSpec {
            text: self.text_edit.text.clone(),
            ..self.text.clone()
        };
        let fit = self.text_fit_box();
        if let Some([w, h]) = fit {
            match textart::fit_scale_x(&spec, w, h) {
                Ok(k) => spec.scale_x = k,
                Err(e) => {
                    self.message = Some(e);
                    return;
                }
            }
        }
        spec.dpi = textart::TEXT_DPI;
        match textart::render(&spec) {
            Ok(img) => {
                self.checkpoint();
                let w_mm = img.width() as f32 / textart::TEXT_DPI * 25.4;
                let mut it = Item::new(format!("Text · {}", first_line(&spec.text)), img, w_mm);
                if let Some([w, h]) = fit {
                    it.w_mm = w;
                    it.h_free = Some(h);
                }
                it.text = Some(spec.clone());
                self.push_item(it);
                let i = self.items.len() - 1;
                self.select(Some(i));
                self.remember_font(&spec);
                self.message = None;
                // Redraw at print resolution for its size.
                self.enqueue(i);
            }
            Err(e) => self.message = Some(e),
        }
    }

    /// Text tool: "Fit box" on (with a starting box) or off.
    pub fn set_text_fit(&mut self, on: bool) {
        self.text.fit_mm = on.then(|| {
            self.text
                .fit_mm
                .unwrap_or([203.2f32.min(self.roll_mm), 50.8])
        });
        self.sync_fit_fields();
    }

    /// Commit a "Fit box" field (0 = W, 1 = H) in display units.
    pub fn commit_fit_field(&mut self, i: usize, v: Option<f64>) {
        if let (Some(v), Some(b)) = (v, self.text.fit_mm.as_mut()) {
            let mm = (v as f32 * if self.inch { 25.4 } else { 1.0 }).max(2.0);
            b[i.min(1)] = mm;
        }
        self.sync_fit_fields();
    }

    pub fn sync_fit_fields(&mut self) {
        let k = if self.inch { 25.4 } else { 1.0 };
        let b = self.text.fit_mm;
        for (i, f) in self.fit_fields.iter_mut().enumerate() {
            Self::set_field(f, b.map(|b| (b[i] / k) as f64));
        }
    }

    /// Pick an installed font for the text tool (from the open list): it
    /// applies to the selected text at once and the list closes.
    pub fn pick_font(&mut self, path: PathBuf, face: u32) {
        self.set_font(path, face, "font");
        self.close_font_picker(true);
    }

    fn set_font(&mut self, path: PathBuf, face: u32, gesture: &'static str) {
        if self.text.font_file.as_ref() == Some(&path) && self.text.face == face {
            return;
        }
        self.text.font_file = Some(path);
        self.text.face = face;
        self.text_live(gesture, gesture != "font");
    }

    /// The open font list's rows for the typed search.
    pub fn font_rows(&self) -> Vec<fontpick::Row> {
        fontpick::rows(
            textart::system_fonts(),
            &self.recent_fonts,
            &self.font_query.text,
        )
    }

    /// Open the font list (the search starts empty, the current font
    /// highlighted).
    pub fn open_font_picker(&mut self) {
        self.open_font_picker_at("font");
    }

    /// Whether a font list is open (the right panel's or the options bar's).
    pub fn font_picker_open(&self) -> bool {
        matches!(self.open, Some("font" | "font-bar"))
    }

    /// Open the font list of `place` ("font": the Text panel; "font-bar":
    /// the options bar).
    pub fn open_font_picker_at(&mut self, place: &'static str) {
        self.open = Some(place);
        self.font_query = TextEdit::new("");
        self.font_before = Some((self.text.font_file.clone(), self.text.face, self.text.font));
        let rows = self.font_rows();
        self.font_hi = fontpick::current_row(
            &rows,
            textart::system_fonts(),
            self.text.font_file.as_deref(),
            self.text.face,
        );
    }

    /// Close the font list: keep the font (Enter, a click, clicking away)
    /// or put back the one from before it opened (Esc), undoing the
    /// session's live change.
    pub fn close_font_picker(&mut self, keep: bool) {
        if !self.font_picker_open() && self.font_before.is_none() {
            return;
        }
        let before = self.font_before.take();
        if keep {
            let spec = self.text.clone();
            self.remember_font(&spec);
        } else if let Some((file, face, font)) = before
            && (self.text.font_file != file || self.text.face != face)
        {
            self.text.font_file = file;
            self.text.face = face;
            self.text.font = font;
            if self.text_gesture == Some("font") {
                // The session's one undo step holds the item as it was.
                self.cancel_text_work();
                if let Some(snap) = self.undo.pop() {
                    self.restore(snap);
                }
            }
        }
        if self.text_gesture == Some("font") {
            self.text_gesture = None;
        }
        self.open = None;
        self.font_hi = None;
        self.font_query = TextEdit::new("");
    }

    /// Up/Down in the open font list: move the highlight and apply that
    /// font to the selected text at once (as Photoshop does).
    pub fn font_step(&mut self, delta: i32) {
        let rows = self.font_rows();
        self.font_hi = fontpick::step(self.font_hi, rows.len(), delta);
        if let Some(r) = self.font_hi.and_then(|i| rows.get(i)) {
            let e = &textart::system_fonts()[r.font];
            self.set_font(e.path.clone(), e.face, "font");
        }
    }

    /// The search changed: highlight the first match (without applying it).
    pub fn font_query_changed(&mut self) {
        let n = self.font_rows().len();
        self.font_hi = (n > 0).then_some(0);
    }

    /// Up/Down on the closed font field: the next or previous font in the
    /// full list, applied at once (each press its own undo step).
    pub fn font_step_closed(&mut self, delta: i32) {
        let all = textart::system_fonts();
        let rows = fontpick::rows(all, &[], "");
        let cur = fontpick::current_row(&rows, all, self.text.font_file.as_deref(), self.text.face);
        if let Some(r) = fontpick::step(cur, rows.len(), delta).and_then(|i| rows.get(i)) {
            let e = &all[r.font];
            self.set_font(e.path.clone(), e.face, "font-step");
            let spec = self.text.clone();
            self.remember_font(&spec);
        }
    }

    /// A Text tool setting changed: redraw the selected text item with the
    /// tool's settings, off the UI thread. `gesture` names the control;
    /// changes of one control until `done` are one undo step. With no text
    /// item selected the settings are just the next text's defaults.
    pub fn text_live(&mut self, gesture: &'static str, done: bool) {
        self.sync_text_bar();
        let Some(i) = self.primary() else { return };
        if self.items[i].text.is_none() {
            return;
        }
        if self.text_gesture != Some(gesture) {
            self.checkpoint();
        }
        self.text_gesture = (!done).then_some(gesture);
        if let Some(job) = self.text_job_for(i) {
            self.start_text_job(job);
        }
    }

    // ── on-canvas text (Text tool) ────────────────────────────────────

    /// The item being edited on the canvas, if it still exists.
    pub fn text_editing_index(&self) -> Option<usize> {
        let e = self.text_editing.as_ref()?;
        self.items
            .get(e.index)
            .filter(|it| it.text.is_some())
            .map(|_| e.index)
    }

    /// The layout of the text being edited, as it will be drawn (the
    /// Text tool's settings and string, the item's resolution and stretch),
    /// in pixels of the item's artwork.
    pub fn edit_layout(&self) -> Option<(usize, textart::TextLayout)> {
        let i = self.text_editing_index()?;
        let spec = self.text_job_for(i)?.spec;
        textart::layout(&spec, spec.dpi).ok().map(|l| (i, l))
    }

    /// Item `i`'s artwork pixels to sheet mm (across, down).
    pub fn text_px_mm(&self, i: usize) -> [f32; 2] {
        let it = &self.items[i];
        [
            it.w_mm / it.source.width().max(1) as f32,
            it.h_mm() / it.source.height().max(1) as f32,
        ]
    }

    /// A Text tool press on the sheet (or on artwork that isn't text) at
    /// `at` (mm): ends any editing and starts a click or a box drag.
    pub fn text_press(&mut self, at: [f32; 2]) {
        self.commit_text_edit();
        self.text_draft = Some([at[0], at[1], at[0], at[1]]);
    }

    /// The pointer moved while drawing out a text box.
    pub fn text_drag_to(&mut self, at: [f32; 2]) {
        if let Some(d) = self.text_draft.as_mut() {
            d[2] = at[0];
            d[3] = at[1];
        }
    }

    /// The press ended: a click makes point text there, a drag a text box
    /// as wide as the drag (its text wraps at that width; the box grows to
    /// fit the text, at least as tall as the drag).
    pub fn text_release(&mut self) {
        let Some(d) = self.text_draft.take() else {
            return;
        };
        let (x0, y0) = (d[0].min(d[2]), d[1].min(d[3]));
        let (w, h) = ((d[2] - d[0]).abs(), (d[3] - d[1]).abs());
        // Under 4 screen pixels either way is a click.
        let click = 4.0 / self.zoom.max(0.01);
        if w < click && h < click {
            self.new_text_at([d[0], d[1]], None);
        } else {
            self.new_text_at([x0, y0], Some([w.max(click), h]));
        }
    }

    /// Start a new text item with the Text tool's settings at `at` (mm,
    /// the text's top left), as a text box `box_mm` (W × H) or point text,
    /// and edit it on the canvas. It's one undo step with the typing that
    /// follows, and it disappears if nothing is typed.
    pub fn new_text_at(&mut self, at: [f32; 2], box_mm: Option<[f32; 2]>) {
        self.commit_text_edit();
        let dpi = textart::TEXT_DPI;
        let spec = TextSpec {
            text: String::new(),
            dpi,
            scale_x: 1.0,
            fit_mm: None,
            box_pt: box_mm.map(|[w, h]| [w / 25.4 * 72.0, h / 25.4 * 72.0]),
            ..self.text.clone()
        };
        let img = match textart::render_at(&spec, dpi) {
            Ok(img) => img,
            Err(e) => {
                self.message = Some(e);
                return;
            }
        };
        // The artwork's margin around the text, so the text starts at `at`.
        let pad = textart::layout(&spec, dpi).map_or([0.0; 2], |l| l.pad);
        let pad_mm = [pad[0] / dpi * 25.4, pad[1] / dpi * 25.4];
        self.checkpoint();
        let w_mm = img.width() as f32 / dpi * 25.4;
        let mut it = Item::new("Text".to_string(), img, w_mm);
        let [ox, oy] = self.gang_origin();
        it.x_mm = (at[0] - pad_mm[0]).max(ox);
        it.y_mm = (at[1] - pad_mm[1]).max(oy);
        it.text = Some(spec.clone());
        self.items.push(it);
        let i = self.items.len() - 1;
        self.select(Some(i));
        self.text = spec;
        self.text_edit = TextEdit::new("");
        self.sync_text_bar();
        // The creation and the typing are one undo step.
        self.text_gesture = Some("canvas-edit");
        self.text_editing = Some(TextEditing::new(i, textedit::Cursor::at(0), true));
        self.caret_on = true;
        self.message = None;
    }

    /// Edit text item `i` on the canvas with the caret / selection `cur`.
    pub fn begin_text_edit(&mut self, i: usize, cur: textedit::Cursor) {
        if self.text_editing_index() != Some(i) {
            self.commit_text_edit();
        }
        if self.items.get(i).is_none_or(|it| it.text.is_none()) {
            return;
        }
        if self.primary() != Some(i) || self.is_multi() {
            self.select(Some(i));
        }
        if self.text_editing.is_none() {
            self.pick_text_item();
            // The first change starts the undo step (no step if nothing changes).
            self.text_gesture = None;
            self.text_editing = Some(TextEditing::new(i, cur, false));
        }
        if let Some(e) = self.text_editing.as_mut() {
            let n = textedit::len(&self.text_edit.text);
            e.cur = textedit::Cursor {
                caret: cur.caret.min(n),
                anchor: cur.anchor.min(n),
            };
        }
        self.wake_caret();
    }

    /// The character boundary under `(u, v)` (0–1 across item `i`).
    fn text_hit(&self, i: usize, u: f32, v: f32) -> usize {
        let it = &self.items[i];
        let (x, y) = (u * it.source.width() as f32, v * it.source.height() as f32);
        let spec = match self.text_editing_index() {
            Some(j) if j == i => self.text_job_for(i).map(|j| j.spec),
            _ => it.text.clone(),
        };
        spec.and_then(|sp| textart::layout(&sp, sp.dpi).ok())
            .map_or(0, |l| l.index_at(x, y))
    }

    /// A Text tool click on text item `i` at `(u, v)`: place the caret
    /// there (Shift extends the selection); a double click selects the
    /// word, a triple click the paragraph.
    pub fn text_click(&mut self, i: usize, u: f32, v: f32, extend: bool) {
        let at = self.text_hit(i, u, v);
        let editing = self.text_editing_index() == Some(i);
        let now = std::time::Instant::now();
        let clicks = match self.text_editing.as_ref().and_then(|e| e.last_click) {
            Some((t, n)) if editing && now.duration_since(t).as_millis() < 450 => n % 3 + 1,
            _ => 1,
        };
        let text = if editing {
            self.text_edit.text.clone()
        } else {
            self.items[i]
                .text
                .as_ref()
                .map(|t| t.text.clone())
                .unwrap_or_default()
        };
        let cur = match clicks {
            2 => textedit::word_at(&text, at),
            3 => textedit::paragraph_at(&text, at),
            _ if extend && editing => textedit::Cursor {
                caret: at,
                anchor: self.text_editing.as_ref().map_or(at, |e| e.cur.anchor),
            },
            _ => textedit::Cursor::at(at),
        };
        self.begin_text_edit(i, cur);
        if let Some(e) = self.text_editing.as_mut() {
            e.last_click = Some((now, clicks));
        }
    }

    /// Dragging across the text being edited selects to `(u, v)`.
    pub fn text_drag_select(&mut self, i: usize, u: f32, v: f32) {
        if self.text_editing_index() != Some(i) {
            return;
        }
        let at = self.text_hit(i, u, v);
        if let Some(e) = self.text_editing.as_mut() {
            e.cur.caret = at;
        }
        self.wake_caret();
    }

    /// One editing step on the canvas text: the item redraws live (off the
    /// UI thread) and the Text panel's field follows.
    pub fn text_key(&mut self, e: textedit::Edit) {
        let Some((i, layout)) = self
            .edit_layout()
            .map(|(i, l)| (i, Some(l)))
            .or_else(|| self.text_editing_index().map(|i| (i, None)))
        else {
            return;
        };
        let Some(ed) = self.text_editing.as_mut() else {
            return;
        };
        let mut text = self.text_edit.text.clone();
        let changed = textedit::apply(&mut text, &mut ed.cur, &e, layout.as_ref());
        if changed {
            self.text_edit = TextEdit::new(&text);
            if self.primary() != Some(i) {
                self.select(Some(i));
            }
            self.text_live("canvas-edit", false);
        }
        self.wake_caret();
    }

    /// The selected part of the text being edited.
    pub fn text_selection(&self) -> Option<String> {
        let e = self.text_editing.as_ref()?;
        e.cur
            .has_selection()
            .then(|| textedit::selected(&self.text_edit.text, &e.cur))
    }

    /// Stop editing on the canvas: a new text left empty disappears (with
    /// its undo step); an existing one emptied is removed (undoable).
    pub fn commit_text_edit(&mut self) {
        self.text_draft = None;
        let Some(e) = self.text_editing.take() else {
            return;
        };
        if self.text_gesture == Some("canvas-edit") {
            self.text_gesture = None;
        }
        let i = e.index;
        if self.items.get(i).is_none_or(|it| it.text.is_none()) {
            return;
        }
        if self.text_edit.text.trim().is_empty() {
            self.cancel_text_work();
            self.items.remove(i);
            self.queue.retain(|&q| q != i);
            self.queue.iter_mut().for_each(|q| {
                if *q > i {
                    *q -= 1
                }
            });
            self.selection.clear();
            if e.created {
                // It never had text: as if it was never made.
                self.undo.pop();
            }
            self.select(None);
        }
    }

    /// Show the caret now and restart its blink.
    fn wake_caret(&mut self) {
        if let Some(e) = self.text_editing.as_mut() {
            e.since = std::time::Instant::now();
        }
        self.caret_on = true;
    }

    /// Step the caret's blink (530 ms on, 530 ms off, as on macOS);
    /// true if it changed. Asks for the next step's wake.
    pub fn tick_caret(&mut self, tx: &mut Tx) -> bool {
        let Some(e) = self.text_editing.as_ref() else {
            return false;
        };
        let ms = e.since.elapsed().as_millis() as u64;
        let on = (ms / CARET_BLINK_MS).is_multiple_of(2);
        tx.wake_after(std::time::Duration::from_millis(
            CARET_BLINK_MS - ms % CARET_BLINK_MS,
        ));
        let changed = on != self.caret_on;
        self.caret_on = on;
        changed
    }

    /// The end of a typing burst (the text field lost focus).
    pub fn end_text_gesture(&mut self) {
        if self.text_gesture == Some("typing") {
            self.text_gesture = None;
        }
    }

    /// The job that redraws item `i` with the Text tool's settings.
    fn text_job_for(&self, i: usize) -> Option<TextJob> {
        let it = self.items.get(i)?;
        let old = it.text.as_ref()?;
        let mut spec = TextSpec {
            text: self.text_edit.text.clone(),
            ..self.text.clone()
        };
        let fit = self.text_fit_box();
        if fit.is_none() && it.h_free.is_some() {
            // Keep the item's own stretch when its box is unlocked.
            spec.scale_x = old.scale_x;
        }
        spec.dpi = if old.dpi > 0.0 {
            old.dpi
        } else {
            textart::TEXT_DPI
        };
        Some(TextJob {
            index: i,
            source: it.source.clone(),
            spec,
            fit,
            refresh: false,
            epoch: self.text_epoch,
        })
    }

    /// Run `job` now, or after the running one (the newest waiting job wins).
    fn start_text_job(&mut self, job: TextJob) {
        if self.text_inflight {
            self.text_next = Some(job);
            return;
        }
        if sync_text() {
            let done = run_text_job(job);
            self.text_done(done);
            return;
        }
        self.text_inflight = true;
        self.text_job.request(job, run_text_job);
    }

    /// Drop text work in flight or waiting (its answer is ignored).
    fn cancel_text_work(&mut self) {
        self.text_epoch += 1;
        self.text_next = None;
    }

    /// Install a finished text drawing on its item.
    fn text_done(&mut self, r: TextDone) {
        self.text_inflight = false;
        if r.job.epoch == self.text_epoch {
            let j = &r.job;
            let hit = self
                .items
                .get(j.index)
                .filter(|it| it.text.is_some() && Arc::ptr_eq(&it.source, &j.source))
                .map(|_| j.index)
                .or_else(|| {
                    self.items
                        .iter()
                        .position(|it| it.text.is_some() && Arc::ptr_eq(&it.source, &j.source))
                });
            match (hit, r.img) {
                (Some(i), Ok((img, spec))) => {
                    let it = &mut self.items[i];
                    if !j.refresh {
                        if let Some([w, h]) = j.fit {
                            it.w_mm = w;
                            it.h_free = Some(h);
                        } else {
                            // Keep the scale: same mm per pixel as before.
                            // (In the item's orientation: a quarter turn swaps
                            // the raster's sides.)
                            let turned = !it.edits.quarter_turns.is_multiple_of(2);
                            let across = |im: &RgbaImage| {
                                let (w, h) = (im.width().max(1) as f32, im.height().max(1) as f32);
                                if turned { (h, w) } else { (w, h) }
                            };
                            let (ow, oh) = across(&it.source);
                            let (nw, nh) = across(&img);
                            let mm_per_px = it.w_mm / ow;
                            let hk = it.h_free.map(|h| h / oh);
                            let old_w = it.w_mm;
                            it.w_mm = nw * mm_per_px;
                            if let Some(hk) = hk {
                                it.h_free = Some(nh * hk);
                            }
                            // Point text grows from its alignment (Photoshop):
                            // centered text keeps its center, right-aligned
                            // its right edge. The top stays put.
                            if let Some(a) = text_anchor(it, &spec) {
                                it.x_mm -= (it.w_mm - old_w) * a;
                            }
                        }
                        it.name = format!("Text · {}", first_line(&spec.text));
                    }
                    it.set_source(img);
                    it.edits.stretch = None;
                    it.text = Some(spec);
                    self.enqueue(i);
                    self.pump_proc();
                }
                (_, Err(e)) => self.message = Some(e),
                _ => {}
            }
        }
        if let Some(next) = self.text_next.take() {
            // Redo it from the item as it is now (its source changed).
            let next = if next.refresh {
                Some(next)
            } else {
                self.text_job_for(next.index)
            };
            if let Some(next) = next {
                self.start_text_job(next);
            }
        }
    }

    /// The text tool's "Fit box" size (mm), when that mode is on.
    pub fn text_fit_box(&self) -> Option<[f32; 2]> {
        self.text
            .fit_mm
            .filter(|b| b[0] > 0.0 && b[1] > 0.0)
            .map(|b| [b[0].min(self.roll_mm), b[1]])
    }

    /// Remember a font in the recently used list (newest first).
    pub fn remember_font(&mut self, spec: &TextSpec) {
        if let Some(p) = &spec.font_file {
            let key = (p.clone(), spec.face);
            self.recent_fonts.retain(|k| k != &key);
            self.recent_fonts.insert(0, key);
            self.recent_fonts.truncate(8);
        }
    }

    /// Text items: redraw item `i` from its outlines when its print size or
    /// (unlocked) proportions changed, at [`textart::PRINT_TEXT_DPI`] for
    /// its physical size, so text stays sharp at any size and stretch.
    /// Returns whether the source changed.
    pub fn refresh_text(&mut self, i: usize) -> bool {
        let Some(it) = self.items.get(i) else {
            return false;
        };
        let Some(spec) = it.text.clone() else {
            return false;
        };
        if !textart_can_redraw(it) {
            return false;
        }
        // The part of the raster that shows, in the item's orientation: a
        // quarter turn swaps its sides, a crop keeps a fraction of them. The
        // turn and crop are edits on the raster, so they apply unchanged to
        // the redrawn one (the crop is in fractions of the image).
        let turned = !it.edits.quarter_turns.is_multiple_of(2);
        let (sw, sh) = (
            it.source.width().max(1) as f32,
            it.source.height().max(1) as f32,
        );
        let (ow, oh) = if turned { (sh, sw) } else { (sw, sh) };
        let [_, _, cw, ch] = it.edits.crop.unwrap_or([0.0, 0.0, 1.0, 1.0]);
        let (have_w, have_h) = (ow * cw.max(1e-3), oh * ch.max(1e-3));
        let want_w = it.w_mm / 25.4 * textart::PRINT_TEXT_DPI;
        let old_dpi = if spec.dpi > 0.0 {
            spec.dpi
        } else {
            textart::TEXT_DPI
        };
        let dpi = (old_dpi * want_w / have_w).clamp(30.0, 2400.0);
        let mut next = spec.clone();
        next.dpi = dpi;
        if let Some(h) = it.h_free {
            let r = (it.w_mm / h.max(0.01)) / (have_w / have_h);
            // Turned a quarter, the text's width runs down the item.
            let r = if turned { 1.0 / r } else { r };
            next.scale_x = (spec.scale_x * r).clamp(0.05, 20.0);
        }
        let aspect_off = (next.scale_x / spec.scale_x.max(1e-3) - 1.0).abs() > 0.01;
        let dpi_off = (dpi / old_dpi - 1.0).abs() > 0.1;
        if !aspect_off && !dpi_off {
            return false;
        }
        // Off the UI thread: the item keeps showing (stretched) until the
        // sharp drawing lands (`text_done`).
        let job = TextJob {
            index: i,
            source: it.source.clone(),
            spec: next,
            fit: None,
            refresh: true,
            epoch: self.text_epoch,
        };
        let before = self.items[i].source.clone();
        self.start_text_job(job);
        // Drawn at once (headless / tests): the source changed.
        !Arc::ptr_eq(&before, &self.items[i].source)
    }

    /// Load the selected text item's settings into the text tool. With
    /// anything else selected (or nothing), the tool's settings are the next
    /// text's defaults and its string starts empty.
    pub fn pick_text_item(&mut self) {
        if let Some(spec) = self.item().and_then(|it| it.text.clone()) {
            self.text_edit = TextEdit::new(&spec.text);
            self.text = spec;
        } else if self.text_editing.is_none() {
            self.text_edit = TextEdit::new("");
        }
        self.sync_text_bar();
    }

    /// The text item the Text tool's panel edits: the one being edited on
    /// the canvas, else the selected item if it is text.
    pub fn text_target(&self) -> Option<usize> {
        self.text_editing_index().or_else(|| {
            self.primary()
                .filter(|&i| !self.is_multi() && self.items[i].text.is_some())
        })
    }

    /// The Text panel's title line: the text item it edits, or "New text"
    /// (its settings are then the next text's).
    pub fn text_panel_title(&self) -> String {
        match self.text_target() {
            Some(i) => self.items[i].name.clone(),
            None => "New text".into(),
        }
    }

    /// ⌘D: copy the selection as a group (layout kept) beside it, or below
    /// everything when there's no room across; the copies become the selection.
    pub fn duplicate_selection(&mut self) {
        let sel = self.selection.clone();
        let Some(b) = self.selection_bounds() else {
            return;
        };
        self.checkpoint();
        let gap = self.spacing_mm;
        let right = self.printable_area()[2];
        let (dx, dy) = if b[0] + 2.0 * b[2] + gap <= right + 0.01 {
            (b[2] + gap, 0.0)
        } else {
            (0.0, self.content_bottom() + gap - b[1])
        };
        let mut copies = Vec::with_capacity(sel.len());
        for i in sel {
            let mut copy = self.items[i].clone();
            copy.x_mm += dx;
            copy.y_mm += dy;
            self.items.push(copy);
            copies.push(self.items.len() - 1);
        }
        self.set_selection(copies);
    }

    pub fn remove_selection(&mut self) {
        let mut sel = self.selection.clone();
        if sel.is_empty() {
            return;
        }
        self.checkpoint();
        sel.sort_unstable();
        let first = sel[0];
        for &i in sel.iter().rev() {
            self.items.remove(i);
            self.queue.retain(|&q| q != i);
            self.queue.iter_mut().for_each(|q| {
                if *q > i {
                    *q -= 1
                }
            });
        }
        self.selection.clear();
        let next = if self.items.is_empty() {
            None
        } else {
            Some(first.min(self.items.len() - 1))
        };
        self.select(next);
    }

    /// Move the selection by (dx, dy) mm; quick repeats are one undo step.
    pub fn nudge(&mut self, dx: f32, dy: f32) {
        if !self.has_selection() {
            return;
        }
        let recent = self
            .last_nudge
            .is_some_and(|t| t.elapsed() < Duration::from_millis(800));
        if !recent {
            self.checkpoint();
        }
        self.last_nudge = Some(Instant::now());
        self.move_selection(dx, dy);
    }

    /// Bring forward (+1) or send backward (−1) in the stacking order (one
    /// item selected).
    pub fn restack(&mut self, dir: i32) -> bool {
        if !self.can_restack(dir) {
            return false;
        }
        let Some(i) = self.primary() else {
            return false;
        };
        let j = (i as i64 + dir as i64) as usize;
        self.checkpoint();
        self.items.swap(i, j);
        self.queue.iter_mut().for_each(|q| {
            if *q == i {
                *q = j
            } else if *q == j {
                *q = i
            }
        });
        self.selection = vec![j];
        true
    }

    /// Restack is possible in direction `dir` now.
    pub fn can_restack(&self, dir: i32) -> bool {
        match self.primary() {
            Some(i) if !self.is_multi() => {
                let j = i as i64 + dir as i64;
                j >= 0 && (j as usize) < self.items.len()
            }
            _ => false,
        }
    }

    /// Shelf packing: left to right in rows, tallest first, `spacing_mm`
    /// apart, within the printable width (see `gang.rs` for real nesting).
    pub fn auto_arrange(&mut self) {
        let sizes: Vec<[f32; 2]> = self.items.iter().map(|it| [it.w_mm, it.h_mm()]).collect();
        let l = gang::shelf(&sizes, self.gang_width(), self.spacing_mm);
        let [ox, oy] = self.gang_origin();
        for (it, p) in self.items.iter_mut().zip(&l.at) {
            it.x_mm = ox + p.x;
            it.y_mm = oy + p.y;
        }
        self.sync_fields();
    }

    /// Align targets the selection's bounds (two or more items, "Selection")
    /// rather than the media.
    pub fn aligns_to_selection(&self) -> bool {
        self.is_multi() && !self.align_media
    }

    /// Align the selection: to its own bounds (two or more items) or to the
    /// media (one item, or "Align to: Media"): left = x 0, right = roll
    /// width − w, center = centered across the roll; top/middle/bottom use
    /// the sheet length the same way. One undo step.
    pub fn align(&mut self, how: Align) {
        let Some(b) = self.selection_bounds() else {
            return;
        };
        let area = self.printable_area();
        let h = how.horizontal();
        let (lo, span) = match (self.aligns_to_selection(), h) {
            (true, true) => (b[0], b[2]),
            (true, false) => (b[1], b[3]),
            // The media: its printable area (the whole roll width and
            // sheet length, or a paper less its margins).
            (false, true) => (area[0], area[2] - area[0]),
            (false, false) => (area[1], area[3] - area[1]),
        };
        let target = |it: &Item| {
            if h {
                how.place(lo, span, it.w_mm)
                    .clamp(area[0], (area[2] - it.w_mm).max(area[0]))
            } else {
                how.place(lo, span, it.h_mm()).max(area[1])
            }
        };
        let pos = |it: &Item| if h { it.x_mm } else { it.y_mm };
        let noop = self
            .selection
            .iter()
            .all(|&i| (target(&self.items[i]) - pos(&self.items[i])).abs() < 0.01);
        if noop && self.aligns_to_selection() {
            // Already lined up with each other (two photos stacked, say):
            // what's meant is the group on the media, so move it as one.
            let (glo, gsize, mlo, mlen) = if h {
                (b[0], b[2], area[0], area[2] - area[0])
            } else {
                (b[1], b[3], area[1], area[3] - area[1])
            };
            let d = how.place(mlo, mlen, gsize).max(mlo) - glo;
            if d.abs() < 0.01 {
                return;
            }
            self.checkpoint();
            if h {
                self.move_selection(d, 0.0);
            } else {
                self.move_selection(0.0, d);
            }
            self.message = Some(format!(
                "Already aligned to each other: {} the group on the media.",
                match how {
                    Align::HCenter | Align::VMiddle => "centered",
                    _ => "aligned",
                }
            ));
            return;
        }
        self.checkpoint();
        for &i in &self.selection {
            let t = target(&self.items[i]);
            let it = &mut self.items[i];
            if h {
                it.x_mm = t;
            } else {
                it.y_mm = t;
            }
        }
        self.sync_fields();
    }

    /// Distribution needs three or more items.
    pub fn can_distribute(&self) -> bool {
        self.selection.len() >= 3
    }

    /// Equal gaps between the selected items across (`horizontal`) or down:
    /// the outermost two stay put. One undo step.
    pub fn distribute(&mut self, horizontal: bool) {
        if !self.can_distribute() {
            return;
        }
        let key = |it: &Item| {
            if horizontal {
                (it.x_mm, it.w_mm)
            } else {
                (it.y_mm, it.h_mm())
            }
        };
        let mut order = self.selection.clone();
        order.sort_by(|&a, &b| key(&self.items[a]).0.total_cmp(&key(&self.items[b]).0));
        let first = key(&self.items[order[0]]).0;
        let end = order
            .iter()
            .map(|&i| {
                let (p, s) = key(&self.items[i]);
                p + s
            })
            .fold(f32::MIN, f32::max);
        let sizes: f32 = order.iter().map(|&i| key(&self.items[i]).1).sum();
        let gap = (end - first - sizes) / (order.len() - 1) as f32;
        self.checkpoint();
        let mut at = first;
        for &i in &order {
            let it = &mut self.items[i];
            let size = key(it).1;
            if horizontal {
                it.x_mm = at;
            } else {
                it.y_mm = at;
            }
            at += size + gap;
        }
        self.sync_fields();
    }

    // ── media ─────────────────────────────────────────────────────────

    /// Change the media; items are kept inside the new width.
    pub fn set_media(&mut self, f: impl FnOnce(&mut Media)) {
        // Undo needs the items as they were before the width clamps them.
        self.sheet_changed();
        let before = self.snapshot();
        f(&mut self.media);
        self.refresh_roll();
        let mm = self.roll_mm;
        for it in &mut self.items {
            it.w_mm = it.w_mm.min(mm);
            it.x_mm = it.x_mm.clamp(0.0, (mm - it.w_mm).max(0.0));
        }
        self.sync_fields();
        self.sync_media_fields();
        if self.sheet_hold == 0 && self.media != self.sheet_base.media {
            let now = self.sheet_now();
            let label = SheetSettings::label(&self.sheet_base, &now);
            let pushed = self.undo.len();
            self.sheet_step(now, label);
            // The step holds the items as they were before clamping.
            if self.undo.len() > pushed
                && let Some(u) = self.undo.last_mut()
            {
                u.items = before.items;
                u.selection = before.selection;
            }
        }
    }

    pub fn sync_media_fields(&mut self) {
        let m = self.media;
        let vals = [
            m.roll_custom_mm,
            m.roll_length_mm.unwrap_or(1000.0),
            m.sheet_custom[0],
            m.sheet_custom[1],
        ]
        .map(|mm| Some(self.to_unit(mm) as f64));
        for (f, v) in self.media_fields.iter_mut().zip(vals) {
            Self::set_field(f, v);
        }
    }

    /// A media field was committed (0 roll width, 1 roll length, 2/3 sheet W/H).
    pub fn commit_media_field(&mut self, i: usize, v: Option<f64>) {
        let Some(v) = v else {
            self.sync_media_fields();
            return;
        };
        let mm = self.from_unit(v as f32).max(10.0);
        self.set_media(|m| match i {
            0 => m.roll_custom_mm = mm,
            1 => m.roll_length_mm = Some(mm),
            2 => m.sheet_custom[0] = mm,
            _ => m.sheet_custom[1] = mm,
        });
    }

    /// Film between its home-side edge and the print start, mm: the film
    /// guard (the printer profile's, with the user's adjustment). 0 without
    /// printer tools or on a system printer.
    pub fn film_guard_mm(&self) -> f32 {
        if !self.printer_tools() || self.sheet_printer.is_some() {
            return 0.0;
        }
        self.home_guard_raw()
    }

    /// The home-side guard on this printer (profile + adjustment).
    fn home_guard_raw(&self) -> f32 {
        let (lo, hi) = opendtf_protocol::printers::FILM_EDGE_RANGE_MM;
        (self.printer_model().film_edge_mm() + film_edge_adjust() as f32 / 10.0).clamp(lo, hi)
    }

    /// The one-time 1.12.4 notice: an upgrader's M1630 now leaves room for a
    /// far-side film guard it may not have. Shown while unanswered, the
    /// printer is an M1630 (built-in profile) with a non-zero far guard that
    /// was never adjusted, and nothing is printing.
    pub fn far_guard_notice(&self) -> bool {
        use opendtf_protocol::model::PrinterModel;
        let m = self.printer_model();
        !self.prefs.prefs.far_guard_notice_done
            && self.printer_tools()
            && self.welcome.is_none()
            && matches!(m, PrinterModel::Pro | PrinterModel::Original)
            && self.prefs.prefs.printer_model == Some(m)
            && self.far_guard_mm() > 0.0
            && far_guard_adjust() == 0
            && self.idle()
    }

    /// Windows: the printer is on USB but can't be opened, almost always
    /// because it still uses the Lancelot driver. Printing, maintenance and
    /// start-up are refused (and their buttons disabled) until it's
    /// switched, so the raw USB error never comes up.
    pub fn driver_blocked(&self) -> Option<&'static str> {
        (windows() && self.printer_tools() && self.link == device::Link::InUse)
            .then_some(DRIVER_BLOCKED)
    }

    /// The one-time hint after the first design: how to add more (+, drag
    /// and drop, Copies). Only with exactly one design, until closed or
    /// until a sheet has had two or more; never in headless renders.
    pub fn add_more_hint(&self) -> bool {
        self.items.len() == 1
            && !self.prefs.prefs.add_more_hint_done
            && self.welcome.is_none()
            && !headless()
    }

    /// The hint's ×: never shown again on this computer.
    pub fn add_more_hint_close(&mut self) {
        self.set_prefs_quiet(|p| p.add_more_hint_done = true);
    }

    /// Two or more designs on a sheet: the hint has done its job. Returns
    /// whether the preference changed.
    pub fn tick_add_more_hint(&mut self) -> bool {
        if self.items.len() >= 2 && !self.prefs.prefs.add_more_hint_done {
            self.set_prefs_quiet(|p| p.add_more_hint_done = true);
            return true;
        }
        false
    }

    /// The hint's "Add copies…": the Copies dialog for the one design.
    pub fn add_more_hint_copies(&mut self) {
        if !self.items.is_empty() {
            if !self.has_selection() {
                self.select(Some(0));
            }
            self.gang.copies_open = true;
        }
    }

    /// The notice's "No far guard": this printer's far guard to 0 (None).
    pub fn far_guard_notice_none(&mut self) {
        let base = self.printer_model().far_guard_mm();
        self.set_far_guard_adjust(-((base * 10.0).round() as i32));
        self.set_prefs(|p| p.far_guard_notice_done = true);
    }

    /// The notice's "Keep it": never asked again.
    pub fn far_guard_notice_keep(&mut self) {
        self.set_prefs(|p| p.far_guard_notice_done = true);
    }

    /// Film the far-side guard covers, mm (the printer profile's with the
    /// user's adjustment). 0 without printer tools or on a system printer.
    pub fn far_guard_mm(&self) -> f32 {
        if !self.printer_tools() || self.sheet_printer.is_some() {
            return 0.0;
        }
        self.far_guard_raw()
    }

    fn far_guard_raw(&self) -> f32 {
        let (lo, hi) = opendtf_protocol::printers::FILM_EDGE_RANGE_MM;
        (self.printer_model().far_guard_mm() + far_guard_adjust() as f32 / 10.0).clamp(lo, hi)
    }

    /// The film's (or sheet's) whole width, mm.
    pub fn film_mm(&self) -> f32 {
        self.media.width_mm().max(10.0)
    }

    /// The printable width at a print start and carriage travel (the
    /// Settings and Measure… texts): film − both film guards, capped by the
    /// reach.
    pub fn usable_at(&self, margin_mm: f32, max_travel: i32) -> f32 {
        if !self.printer_tools() || self.sheet_printer.is_some() {
            return self.film_mm();
        }
        let reach = media::printable_width_mm(margin_mm, max_travel, self.printer_model());
        (self.film_mm() - self.home_guard_raw() - self.far_guard_raw())
            .min(reach)
            .max(10.0)
    }

    /// The canvas's printable width, mm: from the print start to the far
    /// guard's edge, or to where the carriage stops if that comes first.
    /// What placement, align and nest use ([`Self::roll_mm`]).
    pub fn usable_mm(&self) -> f32 {
        self.usable_with(
            self.film_mm(),
            self.print.margin_mm,
            self.sheet_printer.is_some(),
        )
    }

    /// [`Self::usable_mm`] for another sheet: its film width, print start
    /// and whether it goes to a system printer, on this printer.
    pub fn usable_with(&self, film_mm: f32, margin_mm: f32, system: bool) -> f32 {
        if system || !self.printer_tools() {
            return film_mm.max(10.0);
        }
        (film_mm - self.home_guard_raw() - self.far_guard_raw())
            .min(self.printable_at(margin_mm))
            .max(10.0)
    }

    /// Film between the printable width and the far guard the carriage
    /// can't reach, mm (the canvas's "Out of reach" strip; 0 when it reaches
    /// the far guard).
    pub fn out_of_reach_mm(&self) -> f32 {
        (self.film_mm() - self.film_guard_mm() - self.far_guard_mm() - self.roll_mm).max(0.0)
    }

    /// Recompute the printable width (after the media, the printer, the
    /// print start, the travel or the film edge changed). Designs are never
    /// moved here: ink outside the printable width is clipped and Preflight
    /// names it.
    pub fn refresh_roll(&mut self) {
        self.roll_mm = self.usable_mm();
    }

    /// How far from the carriage's home end ink may land today.
    pub fn printable_mm(&self) -> f32 {
        self.printable_at(self.print.margin_mm)
    }

    /// [`Self::printable_mm`] at another print start.
    pub fn printable_at(&self, margin_mm: f32) -> f32 {
        // Design only: no printer carriage limits the width (the roll or
        // sheet does).
        if !self.printer_tools() {
            return f32::MAX;
        }
        media::printable_width_mm(
            margin_mm,
            opendtf_protocol::profile::PrinterProfile::load()
                .0
                .max_travel,
            self.printer_model(),
        )
    }

    /// How far the artwork reaches across the film from the sheet's left
    /// edge (the home end): designs keep their place, so this is what has
    /// to fit the printable width.
    pub fn artwork_span_mm(&self) -> f32 {
        self.bounds_of(&(0..self.items.len()).collect::<Vec<_>>())
            .map_or(0.0, |b| (b[0] + b[2]).max(0.0))
    }

    /// Change the sheet's print settings (one undo step, named after the
    /// setting; see [`Self::sheet_changed`]).
    pub fn set_print(&mut self, f: impl FnOnce(&mut Print)) {
        self.apply_print(f);
        self.sheet_changed();
    }

    /// [`Self::set_print`] without an undo step (undo itself, loading).
    fn apply_print(&mut self, f: impl FnOnce(&mut Print)) {
        let before = self.print;
        f(&mut self.print);
        let p = self.print;
        if p.margin_mm != before.margin_mm {
            self.refresh_roll();
        }
        if let Ok(mut d) = self.device.lock() {
            d.margin_mm = p.margin_mm;
        }
        // Only settings that change ink need a re-render (mirror and feather don't).
        let ink = |p: &Print| {
            (
                p.dot_max,
                p.inflate_px,
                p.ink_volume,
                p.white_mode,
                p.spot_invert,
                p.large_drops,
                p.dark_reduce,
                p.black_knockout,
                p.white_off,
            )
        };
        if ink(&p) != ink(&before) {
            self.ink_gen += 1;
            for i in 0..self.items.len() {
                self.enqueue(i);
            }
        }
    }

    pub fn set_width(&mut self, w: f32, commit: bool) {
        let Some(i) = self.primary() else { return };
        self.set_width_at(i, w, commit);
        self.sync_fields();
    }

    /// Item `i`'s width (at least 5 mm, no wider than the sheet from its
    /// left edge); `commit` re-fits an unlocked box and re-renders it. The
    /// W field, a corner drag and Shirt size all size items through this.
    fn set_width_at(&mut self, i: usize, w: f32, commit: bool) {
        let roll = self.roll_mm;
        let Some(it) = self.items.get_mut(i) else {
            return;
        };
        it.w_mm = w.clamp(5.0, roll - it.x_mm).max(5.0);
        if commit {
            self.fit_aspect(i);
            self.enqueue(i);
        }
    }

    /// Set the height: with the proportions locked the width follows;
    /// unlocked, only the height changes.
    pub fn set_height(&mut self, h: f32, commit: bool) {
        let Some(i) = self.primary() else { return };
        let it = &self.items[i];
        if it.aspect_locked() {
            let w = h * it.w_mm / it.h_mm().max(0.01);
            self.set_width(w, commit);
            return;
        }
        self.items[i].h_free = Some(h.max(2.0));
        if commit {
            self.fit_aspect(i);
            self.enqueue(i);
        }
        self.sync_fields();
    }

    /// Set both sides (a corner drag). With the proportions locked, the
    /// width wins.
    pub fn set_size(&mut self, w: f32, h: f32, commit: bool) {
        let Some(i) = self.primary() else { return };
        if self.items[i].aspect_locked() {
            self.set_width(w, commit);
            return;
        }
        self.items[i].h_free = Some(h.max(2.0));
        self.set_width(w, commit);
    }

    /// Lock or unlock the selected item's proportions (one undo step). The
    /// size stays as it is.
    pub fn toggle_aspect_lock(&mut self) {
        let Some(i) = self.primary() else { return };
        self.checkpoint();
        let it = &mut self.items[i];
        it.h_free = match it.h_free {
            Some(_) => None,
            None => Some(it.h_mm()),
        };
        self.sync_fields();
    }

    /// Make item `i`'s artwork fill its unlocked box: images get a stretch
    /// edit; text is redrawn at the new proportions in [`Self::refresh_text`].
    fn fit_aspect(&mut self, i: usize) {
        let Some(it) = self.items.get(i) else { return };
        let Some(h) = it.h_free else { return };
        if it.text.is_some() && textart_can_redraw(it) {
            return;
        }
        let (bw, bh) = it.base_px();
        let r = h * bw as f32 / (it.w_mm.max(0.01) * bh.max(1) as f32);
        let want = ((r - 1.0).abs() >= 1e-3).then_some(r);
        if self.items[i].edits.stretch != want {
            self.items[i].edits.stretch = want;
            self.pump_proc();
        }
    }

    // ── zoom ──────────────────────────────────────────────────────────

    /// Zoom about the middle of the canvas (buttons, ⌘= / ⌘−, ⌘1).
    pub fn zoom_by(&mut self, k: f32) {
        let c = [self.view_size[0] / 2.0, self.view_size[1] / 2.0];
        self.zoom_at(k, c);
    }

    /// Zoom keeping the sheet point under `p` (canvas points) in place.
    pub fn zoom_at(&mut self, k: f32, p: [f32; 2]) {
        let (z, pan) = pan::zoom_about(
            self.zoom,
            self.pan,
            k,
            p,
            self.ruler_w(),
            (ZOOM_MIN, ZOOM_MAX),
        );
        self.zoom = z;
        self.pan = pan;
        self.clamp_pan();
    }

    /// The zoom field: a percentage (100 % = [`ZOOM_100`]), about the middle.
    pub fn set_zoom_pct(&mut self, pct: Option<f64>) {
        if let Some(p) = pct.filter(|p| *p > 0.0) {
            let z = ZOOM_100 * p as f32 / 100.0;
            self.zoom_by(z / self.zoom);
        }
    }

    /// The canvas view (index into [`PREVIEWS`]).
    pub fn preview(&self) -> usize {
        if self.original_view {
            0
        } else {
            self.layer + 1
        }
    }

    pub fn set_preview(&mut self, i: usize) {
        let i = i.min(PREVIEWS.len() - 1);
        self.original_view = i == 0;
        if i > 0 {
            self.layer = i - 1;
        }
    }

    /// ⌘Y: Image ↔ Print.
    pub fn toggle_print_preview(&mut self) {
        self.set_preview(if self.preview() == 0 { 1 } else { 0 });
    }

    /// ⌘1: 100 %, about the middle of the canvas.
    pub fn actual_size(&mut self) {
        self.zoom_by(ZOOM_100 / self.zoom);
    }

    /// ⌘0: fit the whole sheet (media width × its length; auto length ends
    /// at the content) in the canvas, centered both ways. Before the canvas
    /// has been measured, fit the media width.
    pub fn zoom_fit(&mut self) {
        // The whole film: the guard strip, the printable area and any
        // out-of-reach strip.
        let guard = self.film_guard_mm();
        let r = [
            -guard,
            0.0,
            self.film_mm()
                .max(self.roll_mm + guard + self.far_guard_mm()),
            self.length_mm(),
        ];
        self.fit_rect(r);
    }

    /// Fit `[x, y, w, h]` (mm) in the view: screenshot scenes frame a design
    /// with its neighbors.
    pub fn zoom_to_area(&mut self, r: [f32; 4]) {
        self.fit_rect(r);
    }

    /// ⌥⌘0: fit the selection's bounds (the sheet with nothing selected).
    pub fn zoom_fit_selection(&mut self) {
        match self.selection_bounds() {
            Some(b) => self.fit_rect(b),
            None => self.zoom_fit(),
        }
    }

    fn fit_rect(&mut self, r: [f32; 4]) {
        let [w, h] = self.view_size;
        if w > 100.0 && h > 100.0 && r[2] > 1.0 && r[3] > 1.0 {
            (self.zoom, self.pan) = pan::fit_rect([w, h], r, self.ruler_w(), (ZOOM_MIN, ZOOM_MAX));
            self.clamp_pan();
        } else {
            // Before the canvas is measured: fit `r`'s width (the whole film,
            // strips included), starting at its left edge.
            let w = if w > 100.0 { w } else { 820.0 };
            let width = if r[2] > 1.0 { r[2] } else { self.roll_mm };
            (self.zoom, self.pan) = pan::fit(w, width, self.ruler_w(), (ZOOM_MIN, ZOOM_MAX));
            self.pan[0] -= r[0] * self.zoom;
        }
    }

    /// The rulers' thickness (0 when hidden).
    pub fn ruler_w(&self) -> f32 {
        if self.rulers { view::RULER } else { 0.0 }
    }

    /// The sheet's top-left in canvas points.
    pub fn sheet_origin(&self) -> [f32; 2] {
        pan::origin(self.pan, self.ruler_w())
    }

    /// Pan the view to `pan`, keeping some of the sheet in view.
    pub fn pan_to(&mut self, pan: [f32; 2]) {
        self.pan = pan;
        self.clamp_pan();
    }

    /// Pan by a scroll / drag delta (points, content-follows-fingers).
    pub fn pan_by(&mut self, dx: f32, dy: f32) {
        self.pan_to([self.pan[0] + dx, self.pan[1] + dy]);
    }

    fn clamp_pan(&mut self) {
        let sheet = [self.roll_mm * self.zoom, self.length_mm() * self.zoom];
        self.pan = pan::clamp(self.pan, sheet, self.view_size, self.ruler_w());
    }

    /// The hand is in charge of the canvas: the Pan tool, or Space held.
    pub fn hand_active(&self) -> bool {
        self.tool == Tool::Pan || self.space_hand
    }

    /// The tool the rail shows as active (the hand while Space is held).
    pub fn shown_tool(&self) -> Tool {
        if self.space_hand {
            Tool::Pan
        } else {
            self.tool
        }
    }

    /// A canvas pan drag (hand tool, Space or middle button).
    pub fn pan_drag(&mut self, phase: rune::Phase, dx: f32, dy: f32) {
        match phase {
            rune::Phase::Down => {
                self.gesture = Some(Gesture::Pan {
                    x: self.pan[0],
                    y: self.pan[1],
                })
            }
            rune::Phase::Move => {
                if let Some(Gesture::Pan { x, y }) = self.gesture {
                    self.pan_to([x + dx, y + dy]);
                }
            }
            rune::Phase::Up => {
                if matches!(self.gesture, Some(Gesture::Pan { .. })) {
                    self.gesture = None;
                }
            }
        }
    }

    // ── edits ─────────────────────────────────────────────────────────

    /// Change the selected item's edit stack (no undo step; see `edit`).
    pub fn edit_selected(&mut self, f: impl FnOnce(&mut Edits)) {
        let Some(i) = self.primary() else { return };
        f(&mut self.items[i].edits);
        self.pump_proc();
    }

    /// Preflight's fix for semi-transparent pixels: solid edges (at the
    /// default cutoff) on every item that has any, in one undo step.
    pub fn make_edges_solid(&mut self) {
        let all: Vec<usize> = (0..self.items.len()).collect();
        self.make_edges_solid_on(&all);
    }

    /// [`Self::make_edges_solid`] on these items only (the export's fix).
    pub fn make_edges_solid_on(&mut self, items: &[usize]) {
        let hit: Vec<usize> = items
            .iter()
            .copied()
            .filter(|&i| {
                i < self.items.len()
                    && self.items[i].semi_px > 0
                    && self.items[i].edits.solid_edges.is_none()
            })
            .collect();
        if hit.is_empty() {
            return;
        }
        self.checkpoint();
        for i in hit {
            self.items[i].edits.solid_edges = Some(edit::SOLID_EDGE_CUTOFF);
        }
        self.pump_proc();
    }

    /// An undoable edit of the selection.
    pub fn edit(&mut self, f: impl FnOnce(&mut Edits)) {
        if self.primary().is_none() {
            return;
        }
        self.checkpoint();
        self.edit_selected(f);
    }

    /// A slider edit: one undo step per drag. Each step updates the display
    /// proxy at once; the full-resolution image (and its print preview)
    /// waits for the release or a [`SETTLE`] pause.
    pub fn edit_live(&mut self, done: bool, f: impl FnOnce(&mut Edits)) {
        let Some(i) = self.primary() else { return };
        self.slide(done);
        f(&mut self.items[i].edits);
        self.pump_live();
        if done {
            self.settle.cancel();
            self.pump_proc();
        } else {
            // A running full-resolution job is for an older step: drop it.
            self.proc_epoch.fetch_add(1, Ordering::Relaxed);
            self.settle.request((), |_| ());
        }
    }

    /// Rotate the selection 90° clockwise (the item keeps its scale).
    pub fn rotate_selected(&mut self) {
        let Some(i) = self.primary() else { return };
        self.checkpoint();
        let it = &mut self.items[i];
        it.turn(1);
        it.w_mm = it.w_mm.min(self.roll_mm);
        self.pump_proc();
        self.sync_fields();
    }

    /// Crop tool → Apply: crop to the box, keeping the art where it was.
    pub fn apply_crop(&mut self) {
        let Some(i) = self.primary() else { return };
        let d = self.crop;
        if d == FULL {
            return;
        }
        self.checkpoint();
        let it = &mut self.items[i];
        let (w, h) = (it.w_mm, it.h_mm());
        it.x_mm += d[0] * w;
        it.y_mm += d[1] * h;
        it.w_mm = (d[2] * w).max(1.0);
        it.edits.crop_within(d);
        self.crop = FULL;
        self.pump_proc();
        self.sync_fields();
        self.message = Some("Cropped. Undo or “Clear crop” brings the rest back.".into());
    }

    /// Crop tool → Clear crop: the whole artwork again, in place.
    pub fn clear_crop(&mut self) {
        let Some(i) = self.primary() else { return };
        let Some(c) = self.items[i].edits.crop else {
            return;
        };
        self.checkpoint();
        let it = &mut self.items[i];
        let (w, h) = (it.w_mm, it.h_mm());
        let (fw, fh) = (w / c[2].max(1e-3), h / c[3].max(1e-3));
        it.x_mm = (it.x_mm - c[0] * fw).max(0.0);
        it.y_mm = (it.y_mm - c[1] * fh).max(0.0);
        it.w_mm = fw.min(self.roll_mm);
        it.edits.crop = None;
        self.crop = FULL;
        self.pump_proc();
        self.sync_fields();
    }

    /// The crop box in mm from the item's top-left: x, y, w, h.
    pub fn crop_mm(&self) -> Option<[f32; 4]> {
        let it = self.item()?;
        let (w, h) = (it.w_mm, it.h_mm());
        let c = self.crop;
        Some([c[0] * w, c[1] * h, c[2] * w, c[3] * h])
    }

    pub fn sync_crop_fields(&mut self) {
        let vals = match self.crop_mm() {
            Some(c) => c.map(|mm| Some(self.to_unit(mm) as f64)),
            None => [None; 4],
        };
        for (f, v) in self.crop_fields.iter_mut().zip(vals) {
            Self::set_field(f, v);
        }
        let r = self.crop_ratio_wh();
        for (k, f) in self.crop_ratio_fields.iter_mut().enumerate() {
            Self::set_field(f, r.map(|r| r[k] as f64));
        }
    }

    /// A crop field was committed (X, Y, W, H in display units).
    pub fn commit_crop_field(&mut self, k: usize, v: Option<f64>) {
        let (Some(it), Some(v)) = (self.item(), v) else {
            self.sync_crop_fields();
            return;
        };
        let (w, h) = (it.w_mm, it.h_mm());
        let mm = self.from_unit(v as f32);
        let mut c = self.crop;
        match k {
            0 => c[0] = mm / w,
            1 => c[1] = mm / h,
            2 => c[2] = mm / w,
            _ => c[3] = mm / h,
        }
        self.crop = clamp_crop(c);
        self.sync_crop_fields();
    }

    /// The selected item's background removal (`None`: nothing cleared).
    pub fn bg_areas(&self) -> Option<RemoveBg> {
        self.item().and_then(|it| it.edits.remove_bg)
    }

    /// The selected area's index in the selected item's list.
    pub fn bg_selected(&self) -> usize {
        self.bg_areas()
            .map_or(0, |r| self.bg_area.min(r.len().saturating_sub(1)))
    }

    /// Remove background at a point of item `i` (remove-bg tool, magic
    /// wand): `add` (a Shift-click, or "Add area" armed) adds an area for
    /// the color there; a plain click replaces the selected area's color and
    /// point, keeping its tolerance and mode (the first click adds one).
    /// The wand (`flood`) always clears the connected area. One undo step.
    pub fn remove_bg_at(&mut self, i: usize, u: f32, v: f32, flood: bool, add: bool) {
        let Some(c) = self
            .items
            .get(i)
            .and_then(|it| edit::sample(&it.image, u, v))
        else {
            return;
        };
        let add = std::mem::take(&mut self.bg_adding) || add;
        self.select(Some(i));
        let cur = self.items[i].edits.remove_bg;
        let sel = self.bg_selected();
        let base = match cur {
            Some(r) if !add => *r.get(sel).unwrap_or(r.first()),
            _ => self.bg,
        };
        let mut a = BgArea { color: c, ..base };
        if flood {
            a.mode = edit::BgMode::Flood;
        }
        a.seed = Some([u, v]);
        self.bg.color = c;
        self.bg.mode = a.mode;
        let (r, n) = match cur {
            None => (RemoveBg::one(a), 0),
            Some(mut r) if add => match r.push(a) {
                Some(n) => (r, n),
                None => {
                    self.message = Some(format!(
                        "Up to {} areas: remove one first, or click without Shift to replace the selected one.",
                        edit::MAX_BG_AREAS
                    ));
                    return;
                }
            },
            Some(mut r) => {
                if let Some(x) = r.get_mut(sel) {
                    *x = a;
                }
                (r, sel)
            }
        };
        self.bg_area = n;
        self.edit(|e| e.remove_bg = Some(r));
        self.message = Some(format!(
            "Area {}: removed {} around #{:02X}{:02X}{:02X} (tolerance {:.0}).",
            n + 1,
            if a.mode == edit::BgMode::Flood {
                "the connected area"
            } else {
                "every pixel"
            },
            c[0],
            c[1],
            c[2],
            a.tolerance
        ));
    }

    /// Remove background: the quick "white" / "black" actions (and the
    /// eyedropper's "Remove this color"). The selected area clears this
    /// color from the edges (Connected) or everywhere (Global), keeping its
    /// tolerance and mode; without any area, one is added. One undo step.
    pub fn remove_color(&mut self, color: [u8; 3]) {
        self.bg.color = color;
        let sel = self.bg_selected();
        let r = match self.bg_areas() {
            Some(mut r) => {
                if let Some(a) = r.get_mut(sel) {
                    a.color = color;
                    a.seed = None;
                }
                r
            }
            None => {
                self.bg_area = 0;
                RemoveBg::one(BgArea {
                    color,
                    seed: None,
                    ..self.bg
                })
            }
        };
        self.edit(|e| e.remove_bg = Some(r));
    }

    /// Select area `n` (its card was clicked).
    pub fn bg_select(&mut self, n: usize) {
        self.bg_area = n;
        if let Some(a) = self.bg_areas().and_then(|r| r.get(n).copied()) {
            self.bg.tolerance = a.tolerance;
            self.bg.mode = a.mode;
        }
    }

    /// "Add area": the next click on the artwork adds an area (again: off).
    pub fn bg_toggle_adding(&mut self) {
        self.bg_adding = !self.bg_adding;
    }

    /// Remove area `n` (its ×). The last one restores the background. One
    /// undo step.
    pub fn bg_remove(&mut self, n: usize) {
        let Some(r) = self.bg_areas() else { return };
        if n >= r.len() {
            return;
        }
        let sel = self.bg_selected();
        self.bg_area = if sel > n { sel - 1 } else { sel };
        self.edit(|e| e.remove_bg = r.without(n));
    }

    /// Area `n`'s tolerance (its slider): one undo step per drag.
    pub fn bg_set_tolerance(&mut self, n: usize, v: f32, done: bool) {
        self.bg.tolerance = v;
        self.bg_area = n;
        if self.bg_areas().is_some_and(|r| n < r.len()) {
            self.edit_live(done, |e| {
                if let Some(a) = e.remove_bg.as_mut().and_then(|r| r.get_mut(n)) {
                    a.tolerance = v;
                }
            });
        }
    }

    /// Area `n`'s Connected | Global choice. One undo step.
    pub fn bg_set_mode(&mut self, n: usize, mode: edit::BgMode) {
        self.bg.mode = mode;
        self.bg_area = n;
        if self
            .bg_areas()
            .is_some_and(|r| r.get(n).is_some_and(|a| a.mode != mode))
        {
            self.edit(|e| {
                if let Some(a) = e.remove_bg.as_mut().and_then(|r| r.get_mut(n)) {
                    a.mode = mode;
                }
            });
        }
    }

    /// Area `n`'s pin dragged to (u, v) of item `i`: the area takes the
    /// color there, as a new click would. One undo step per drag.
    pub fn bg_move_pin(&mut self, i: usize, n: usize, u: f32, v: f32, done: bool) {
        let (u, v) = (u.clamp(0.0, 1.0), v.clamp(0.0, 1.0));
        let Some(c) = self
            .items
            .get(i)
            .and_then(|it| edit::sample(&it.image, u, v))
        else {
            return;
        };
        if self.primary() != Some(i) {
            self.select(Some(i));
        }
        if !self.bg_areas().is_some_and(|r| n < r.len()) {
            return;
        }
        self.bg_area = n;
        self.edit_live(done, |e| {
            if let Some(a) = e.remove_bg.as_mut().and_then(|r| r.get_mut(n)) {
                a.color = c;
                a.seed = Some([u, v]);
            }
        });
    }

    /// Eyedropper: pick the color under the pointer for remove-bg.
    pub fn pick_color(&mut self, i: usize, u: f32, v: f32) {
        let Some(c) = self
            .items
            .get(i)
            .and_then(|it| edit::sample(&it.image, u, v))
        else {
            return;
        };
        self.select(Some(i));
        self.bg.color = c;
        self.bg.seed = Some([u, v]);
        self.message = Some(format!(
            "Picked #{:02X}{:02X}{:02X}: “Remove this color” clears it.",
            c[0], c[1], c[2]
        ));
    }

    /// Turn the selected item's halftone on (with the panel's screen) or
    /// off, keeping its knockout: the Look's Halftone part. Non-destructive;
    /// one undo step. A new halftone's Dots from follows the shirt.
    pub fn set_halftone(&mut self, on: bool) {
        let ko = self.look().knockout();
        self.set_look(match (on, ko) {
            (true, true) => look::Look::Both,
            (true, false) => look::Look::Halftone,
            (false, true) => look::Look::Knockout,
            (false, false) => look::Look::Solid,
        });
    }

    /// Dots from, chosen by hand for the selected item: it stays put when
    /// the shirt changes.
    pub fn set_dots_from(&mut self, from_light: bool) {
        self.halftone_live(true, |h| h.from_light = from_light);
        if let Some(it) = self.primary().and_then(|i| self.items.get_mut(i))
            && it.halftone.is_some()
        {
            it.dots_pinned = true;
        }
    }

    /// The shirt item `it` prints on: its knockout's garment, else the
    /// sheet's preview garment (`None`: not known).
    pub fn shirt_for(&self, it: &Item) -> Option<[u8; 3]> {
        it.edits.knockout.map(|k| k.garment).or(self.print.garment)
    }

    /// Dots from follows the shirt on every halftone not set by hand: on a
    /// dark shirt (L* below 50) the dots come from the light areas, so the
    /// shirt fills the shadows; on a light one, from the dark areas.
    pub fn auto_dots(&mut self) {
        let mut changed = false;
        for i in 0..self.items.len() {
            let it = &self.items[i];
            if it.dots_pinned {
                continue;
            }
            let (Some(mut h), Some(g)) = (it.halftone, self.shirt_for(it)) else {
                continue;
            };
            let want = dark_shirt(g);
            if h.from_light != want {
                h.from_light = want;
                self.items[i].halftone = Some(h);
                changed = true;
            }
        }
        if changed {
            if let Some(h) = self.item().and_then(|it| it.halftone) {
                self.halftone = Halftone::of(&h);
            }
            self.pump_proc();
        }
    }

    /// Dots from is following the shirt for the selected item.
    pub fn dots_auto(&self) -> bool {
        self.item()
            .is_some_and(|it| !it.dots_pinned && self.shirt_for(it).is_some())
    }

    /// Halftone the selected item with the panel's settings.
    pub fn apply_halftone(&mut self) {
        self.set_halftone(true);
    }

    /// Change the shared screen (shape, frequency, angle, fade curve, Dots
    /// from): kept for the next design, and applied live to the selected
    /// design's halftone and knockout fade alike, like any other slider (the
    /// proxy follows each step; full resolution on release or a pause; one
    /// undo step per drag).
    pub fn halftone_live(&mut self, done: bool, f: impl FnOnce(&mut Halftone)) {
        self.halftone = self.halftone_shown();
        f(&mut self.halftone);
        let Some(i) = self.primary().filter(|&i| {
            self.items[i].halftone.is_some() || self.items[i].edits.knockout.is_some()
        }) else {
            return;
        };
        self.slide(done);
        let dpi = self.items[i].edit_dpi();
        let h = self.halftone;
        let it = &mut self.items[i];
        if it.halftone.is_some() {
            it.halftone = Some(h.options(dpi));
        }
        if let Some(k) = &mut it.edits.knockout {
            h.set_knockout(k);
            k.px_per_inch = dpi;
        }
        self.pump_live();
        if done {
            self.settle.cancel();
            self.pump_proc();
        } else {
            self.proc_epoch.fetch_add(1, Ordering::Relaxed);
            self.settle.request((), |_| ());
        }
    }

    /// The screen the panel shows: the selected design's halftone, else its
    /// knockout's fade, else the one a new halftone or knockout starts with.
    pub fn halftone_shown(&self) -> Halftone {
        match self.item().map(|it| (it.halftone, it.edits.knockout)) {
            Some((Some(h), _)) => Halftone::of(&h),
            Some((None, Some(k))) => self.halftone.with_knockout(&k),
            _ => self.halftone,
        }
    }

    /// Put the selected item's un-halftoned artwork back.
    pub fn revert_halftone(&mut self) {
        let Some(i) = self.primary() else { return };
        if self.items[i].halftone.is_some() {
            self.checkpoint();
            self.items[i].halftone = None;
            self.pump_proc();
        }
    }

    /// The selected item's halftone is being made.
    pub fn halftoning(&self) -> bool {
        self.item()
            .is_some_and(|it| it.halftone.is_some() && it.made.1 != it.halftone)
    }

    /// Edits are being applied somewhere.
    pub fn applying(&self) -> bool {
        self.processing || self.items.iter().any(Item::stale)
    }

    /// Start making the next stale working image (selection first). The
    /// on-screen proxy is refreshed first, so the canvas never waits for it.
    fn pump_proc(&mut self) {
        self.pump_live();
        if self.processing {
            return;
        }
        let order = self.primary().into_iter().chain(0..self.items.len());
        for i in order {
            let Some(it) = self.items.get_mut(i) else {
                continue;
            };
            if !it.stale() {
                continue;
            }
            self.seq += 1;
            if it.edits.is_identity() && it.halftone.is_none() {
                // Nothing to compute: the source is the working image.
                it.use_source(self.seq);
                self.enqueue(i);
                continue;
            }
            self.processing = true;
            let epoch = self.proc_epoch.load(Ordering::Relaxed);
            let flag = self.proc_epoch.clone();
            let job = (it.source.clone(), it.edits, it.halftone, self.seq);
            self.proc_job.request(job, move |(src, e, h, seq)| {
                let canceled = || flag.load(Ordering::Relaxed) != epoch;
                process_until(src, e, h, &canceled).map(|mut p| {
                    p.seq = seq;
                    p
                })
            });
            return;
        }
    }

    /// Start the next live (proxy) update: the selection first, one at a
    /// time; when it lands, the next one starts from the newest edits.
    fn pump_live(&mut self) {
        if self.live_inflight {
            return;
        }
        let order = self.primary().into_iter().chain(0..self.items.len());
        for i in order {
            let Some(it) = self.items.get(i) else {
                continue;
            };
            if !it.live_stale() {
                continue;
            }
            self.seq += 1;
            let job = LiveJob {
                index: i,
                source: it.source.clone(),
                proxy: it.proxy.clone(),
                scale: it.proxy_scale(),
                edits: it.edits,
                halftone: it.halftone,
                seq: self.seq,
            };
            self.live_inflight = true;
            self.live_job.request(job, live_process);
            return;
        }
    }

    /// Show a finished proxy on its item (if nothing newer is showing).
    fn live_done(&mut self, r: LiveDone) {
        self.live_inflight = false;
        self.live_ms = Some(r.ms);
        self.hist_ms = Some(r.hist_ms);
        let hit = self
            .items
            .get(r.index)
            .filter(|it| Arc::ptr_eq(&it.source, &r.source))
            .map(|_| r.index)
            .or_else(|| {
                self.items.iter().position(|it| {
                    Arc::ptr_eq(&it.source, &r.source)
                        && (it.edits, it.halftone) == (r.edits, r.halftone)
                })
            });
        if let Some(it) = hit.map(|i| &mut self.items[i])
            && r.seq > it.art_seq
        {
            it.art_seq = r.seq;
            it.live_made = (r.edits, r.halftone);
            it.art = Pixels::from_rgba(r.art.width(), r.art.height(), r.art.into_raw());
            it.thumb = Pixels::from_rgba(r.thumb.width(), r.thumb.height(), r.thumb.into_raw());
            it.hist = r.hist;
        }
        self.pump_live();
    }

    /// Pick up finished background work (proxy, full resolution, previews,
    /// the settle timer). True when something changed.
    pub(crate) fn poll_jobs(&mut self) -> bool {
        let mut changed = false;
        // After a resize (not while dragging one): re-screen halftones and
        // knockouts at their set lines per inch.
        if self.gesture.is_none() {
            let mut resized = false;
            for it in &mut self.items {
                resized |= it.sync_screen_dpi();
            }
            if resized {
                self.pump_proc();
                changed = true;
            }
        }
        if let Some(r) = self.live_job.take() {
            self.live_done(r);
            changed = true;
        }
        changed |= self.poll_compare();
        if let Some(r) = self.text_job.take() {
            self.text_done(r);
            changed = true;
        }
        if self.settle.take().is_some() {
            self.pump_proc();
            changed = true;
        }
        if let Some(r) = self.proc_job.take() {
            match r {
                Some(p) => self.proc_done(p),
                None => self.processing = false,
            }
            changed = true;
        }
        if let Some(r) = self.latest.take() {
            self.apply(r);
            changed = true;
        }
        if let Some(r) = self.proof_job.take() {
            self.proofs_done(r);
            changed = true;
        }
        changed |= self.poll_nest();
        changed |= self.poll_export();
        changed |= self.poll_sys();
        changed |= self.poll_escp();
        // A one-off print elsewhere: back to the chosen printer once its
        // dialog is gone and nothing prints.
        if self.one_off_from.is_some()
            && !self.print_flow.dialog_open()
            && self.escp.dialog.is_none()
            && self.sys.dialog.is_none()
            && matches!(self.print_flow, PrintFlow::Idle)
            && self.printing_progress().is_none()
        {
            self.end_one_off();
            changed = true;
        }
        changed |= self.poll_proof();
        changed
    }

    /// Install a finished working image on every item it was made for.
    fn proc_done(&mut self, p: Processed) {
        self.processing = false;
        let want = (p.edits, p.halftone);
        // Duplicates share their source: every one with these edits gets the
        // result (installing on the first only left a copy stale, and the
        // next job installed on the first again, forever).
        let hits: Vec<usize> = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, it)| Arc::ptr_eq(&it.source, &p.source) && (it.edits, it.halftone) == want)
            .map(|(i, _)| i)
            .collect();
        if let Some((&last, rest)) = hits.split_last() {
            for &i in rest {
                self.items[i].install(p.clone());
                self.enqueue(i);
            }
            self.items[last].install(p);
            self.enqueue(last);
        }
        self.pump_proc();
    }

    // ── previews ──────────────────────────────────────────────────────

    pub fn enqueue(&mut self, i: usize) {
        // A resized vector item gets a fresh raster first; its preview is
        // queued once the working image is made again.
        if self.refresh_vector(i) || self.refresh_text(i) {
            self.pump_proc();
            return;
        }
        if !self.queue.contains(&i) {
            self.queue.push_back(i);
        }
        self.pump();
    }

    /// The sheet's white mode.
    /// The printer's name for the UI: the chosen model's ("M1630 Pro",
    /// "M1630"), "M1630-series printer" before one is chosen, "Printer"
    /// with none on USB.
    pub fn printer_name(&self) -> String {
        match (self.usb.as_ref(), self.prefs.prefs.printer_model) {
            (None, Some(m)) => m.label().to_string(),
            (None, None) => "Printer".to_string(),
            (Some(_), Some(m)) => m.label().to_string(),
            (Some(_), None) => crate::device::SERIES_NAME.to_string(),
        }
    }

    /// The printer model in use (the Pro until one is chosen; nothing is
    /// driven then: [`Self::refuse_no_model`]).
    pub fn printer_model(&self) -> opendtf_protocol::model::PrinterModel {
        self.prefs.prefs.printer_model.unwrap_or_default()
    }

    pub fn white_mode(&self) -> WhiteMode {
        WhiteMode::from_index(self.print.white_mode)
    }

    fn settings_for(&self, it: &Item) -> Settings {
        let mut s = self.settings_with_white(it);
        if self.print.white_off {
            // No white: dark-shirt mode at full strength with the knockout
            // at 100 % luminance takes the white away under every pixel.
            s.white_mode = WhiteMode::UnderColor;
            s.spot_white = None;
            s.dark_reduce = 1.0;
            s.black_knockout = 1.0;
        }
        s
    }

    fn settings_with_white(&self, it: &Item) -> Settings {
        Settings {
            resample: it.method().kernel(),
            pure_colors: self.print.pure_colors,
            width_mm: it.w_mm,
            mirror: false,
            dot_max: self.print.dot_max,
            inflate_px: self.print.inflate_px,
            ink_volume: self.print.ink_volume,
            white_mode: self.white_mode(),
            // Only spot mode reads the plane (and orienting it costs a copy).
            spot_white: (self.white_mode() == WhiteMode::SpotChannel)
                .then(|| it.spot.as_ref().map(|sp| sp.plane_for(&it.made.0)))
                .flatten(),
            spot_invert: self.print.spot_invert,
            large_drops: self.print.large_drops,
            dark_reduce: self.print.dark_reduce,
            black_knockout: self.print.black_knockout,
            color: self.color.options_for(&it.source),
            white_screen: self.print.white_screen,
            builtin_color: self.builtin_color(),
            builtin_scale: self.builtin_scale(),
            three_drops: self.print_mode().drops == 3,
            smooth_edges: true,
        }
    }

    /// The built-in color model of the printer in use for the print mode
    /// (the Pro's until a model is chosen).
    pub fn builtin_color(&self) -> opendtf_rip::job::BuiltinColor {
        render::builtin_color_for(self.color_builtin())
    }

    /// [`Self::builtin_color`] as the printer profile names it.
    pub fn color_builtin(&self) -> opendtf_protocol::printers::ColorBuiltin {
        let m = self.active_model().unwrap_or_default();
        m.printer().color_builtin_for(self.print_mode()).0
    }

    /// How much the built-in's inks are scaled for the print mode.
    pub fn builtin_scale(&self) -> f32 {
        let m = self.active_model().unwrap_or_default();
        m.printer().color_builtin_for(self.print_mode()).1
    }

    /// The print mode jobs use: the chosen resolution if the printer offers
    /// it, else its profile's default (the Pro's 720 × 1440, the original's
    /// 720 × 1080).
    pub fn print_mode(&self) -> opendtf_protocol::mode::PrintMode {
        self.mode_for(&self.print)
    }

    /// [`Self::print_mode`] for another sheet's print settings.
    pub fn mode_for(&self, print: &Print) -> opendtf_protocol::mode::PrintMode {
        let p = self.active_model().unwrap_or_default().printer();
        let m = print
            .resolution
            .and_then(|y| p.modes.iter().copied().find(|m| m.dpi_y == y))
            .unwrap_or(p.default_mode);
        // Chosen, else what an older sheet had: 3 saved → 3, small drops
        // only → never 3, else the printer's default.
        let drops = match print.drop_sizes {
            Some(n) => n,
            None if print.three_drops => 3,
            None if !print.large_drops => 2,
            None => p.default_drops,
        };
        if drops == 3 && p.three_drop_modes.contains(&m) {
            m.with_drops(3)
        } else {
            m
        }
    }

    /// Whether the printer offers three drop sizes at the chosen resolution
    /// (Output › Drop sizes is shown).
    pub fn offers_three_drops(&self) -> bool {
        let p = self.active_model().unwrap_or_default().printer();
        p.three_drop_modes
            .contains(&self.print_mode().with_drops(2))
    }

    /// Color › Pure colors (saved with the sheet): the previews follow.
    pub fn set_pure_colors(&mut self, on: bool) {
        self.set_print(|p| p.pure_colors = on);
        for i in 0..self.items.len() {
            self.enqueue(i);
        }
        self.sheet_changed();
    }

    /// Output › Drop sizes: 2 or 3 (saved with the sheet).
    pub fn set_drop_sizes(&mut self, three: bool) {
        self.set_drops(if three { Drops::Three } else { Drops::Two });
    }

    /// The sheet's drop sizes as printed: small only, small + large, or
    /// three sizes (where the printer offers them at this resolution).
    pub fn drops(&self) -> Drops {
        if self.print_mode().drops == 3 {
            Drops::Three
        } else if self.print.large_drops {
            Drops::Two
        } else {
            Drops::SmallOnly
        }
    }

    /// Output › Quality › Drop sizes (saved with the sheet). Three is
    /// ignored where the printer doesn't offer it.
    pub fn set_drops(&mut self, d: Drops) {
        self.set_print(|p| {
            p.large_drops = d != Drops::SmallOnly;
            p.three_drops = d == Drops::Three;
            p.drop_sizes = Some(if d == Drops::Three { 3 } else { 2 });
        });
        // The built-in color and the halftone follow.
        for i in 0..self.items.len() {
            self.enqueue(i);
        }
        self.sheet_changed();
    }

    /// The print modes the printer in use offers.
    pub fn print_modes(&self) -> Vec<opendtf_protocol::mode::PrintMode> {
        self.active_model()
            .unwrap_or_default()
            .printer()
            .modes
            .clone()
    }

    /// Settings › Print › Resolution: choose a mode (the printer's default
    /// is stored as `None`, so it follows the printer).
    pub fn set_resolution(&mut self, dpi_y: u32) {
        let p = self.active_model().unwrap_or_default().printer();
        self.print.resolution = (dpi_y != p.default_mode.dpi_y).then_some(dpi_y);
        // The built-in color and the ink per row follow the mode.
        for i in 0..self.items.len() {
            self.enqueue(i);
        }
        self.sheet_changed();
    }

    /// Change color management: save the choice and re-render every item.
    pub fn set_color(&mut self, f: impl FnOnce(&mut color::ColorSettings)) {
        self.apply_color_settings(f);
        self.sheet_changed();
    }

    /// [`Self::set_color`] without an undo step.
    fn apply_color_settings(&mut self, f: impl FnOnce(&mut color::ColorSettings)) {
        f(&mut self.color);
        // Only the real app (with its settings folder) writes settings:
        // never tests or headless renders.
        if !headless() && self.project.dir.is_some() {
            self.color.save();
        }
        for i in 0..self.items.len() {
            self.enqueue(i);
        }
    }

    fn pump(&mut self) {
        if self.inflight {
            return;
        }
        while let Some(i) = self.queue.pop_front() {
            if let Some(it) = self.items.get(i) {
                let s = self.settings_for(it);
                self.inflight = true;
                let w = it.w_mm;
                self.latest
                    .request((i, w, it.image.clone(), s), |(i, w, img, s)| {
                        let r = render::render(&img, s);
                        (i, w, img, r)
                    });
                return;
            }
        }
    }

    fn apply(&mut self, (i, w, img, r): RenderDone) {
        self.inflight = false;
        // The item may have moved in the list (undo, restack): find it by image.
        let idx = self
            .items
            .get(i)
            .filter(|it| Arc::ptr_eq(&it.image, &img))
            .map(|_| i)
            .or_else(|| {
                self.items
                    .iter()
                    .position(|it| Arc::ptr_eq(&it.image, &img))
            });
        match (idx.map(|i| &mut self.items[i]), r) {
            (Some(it), Ok(r)) if (it.w_mm - w).abs() < 0.5 => {
                let px = |p: render::Rgba| Pixels::from_rgba(p.w, p.h, p.data);
                let [k, c, m, y, wh] = r.layers;
                // Keep showing the old proofs until fresh ones are made.
                let proofs = it.preview.take().map_or(Vec::new(), |p| {
                    p.proofs
                        .into_iter()
                        .map(|g| GarmentProof { fresh: false, ..g })
                        .collect()
                });
                it.preview = Some(Preview {
                    garment: px(r.garment),
                    layers: [px(k), px(c), px(m), px(y), px(wh)],
                    coverage: r.coverage,
                    ink: r.ink,
                    cells: r.cells,
                    proofs,
                });
                it.preview_w = w;
                self.request_proofs();
            }
            (_, Err(e)) => self.message = Some(format!("Preview failed: {e}")),
            _ => {}
        }
        self.pump();
    }

    /// Show the sheet on a garment color (`None`: the film look). View
    /// only; the soft proofs follow in the background, and halftones that
    /// weren't set by hand switch their Dots from to suit the shirt.
    pub fn set_garment(&mut self, g: Option<[u8; 3]>) {
        self.print.garment = g;
        self.sheet_changed();
        self.request_proofs();
        self.auto_dots();
    }

    /// Composite garment proofs off-thread, after [`PROOF_DEBOUNCE`] of
    /// quiet, for every item without a fresh one in the chosen color
    /// (the canvas and the navigator show the whole sheet). A newer request
    /// replaces a waiting one.
    fn request_proofs(&mut self) {
        let Some(g) = self.print.garment else {
            self.proof_job.cancel();
            return;
        };
        let want: Vec<_> = self
            .items
            .iter()
            .filter_map(|it| it.preview.as_ref())
            .filter(|p| p.wants_proof(g))
            .map(|p| p.cells.clone())
            .collect();
        if want.is_empty() {
            self.proof_job.cancel();
            return;
        }
        self.proof_job.request((g, want), |(g, want)| {
            let done = want
                .into_iter()
                .map(|c| {
                    let px = render::composite(&c, Some(g));
                    (c, px)
                })
                .collect();
            (g, done)
        });
    }

    /// Install finished proofs on the previews they were made from (a
    /// preview rendered since then gets its own).
    fn proofs_done(&mut self, (g, done): ProofDone) {
        for (cells, px) in done {
            let hit = self
                .items
                .iter_mut()
                .filter_map(|it| it.preview.as_mut())
                .find(|p| Arc::ptr_eq(&p.cells, &cells));
            if let Some(p) = hit {
                p.add_proof(g, Pixels::from_rgba(px.w, px.h, px.data));
            }
        }
        self.trim_proofs();
        // The color changed again meanwhile: make that one too.
        if self.print.garment != Some(g) {
            self.request_proofs();
        }
    }

    /// Headless: every item's proof in the chosen garment color, now.
    pub fn proofs_now(&mut self) {
        self.proof_job.cancel();
        let Some(g) = self.print.garment else { return };
        for p in self.items.iter_mut().filter_map(|it| it.preview.as_mut()) {
            if p.wants_proof(g) {
                let px = render::composite(&p.cells, Some(g));
                p.add_proof(g, Pixels::from_rgba(px.w, px.h, px.data));
            }
        }
        self.trim_proofs();
    }

    /// Keep all items' garment proofs within [`PROOF_BYTES_MAX`]: the
    /// least recently made go first, the shown color's stay.
    fn trim_proofs(&mut self) {
        let shown = self.print.garment;
        let mut all: Vec<(u64, u64)> = Vec::new();
        let mut total = 0;
        for p in self.items.iter().filter_map(|it| it.preview.as_ref()) {
            for g in &p.proofs {
                let (w, h) = g.px.size();
                let b = w as u64 * h as u64 * 4;
                total += b;
                if Some(g.garment) != shown {
                    all.push((g.made, b));
                }
            }
        }
        if total <= PROOF_BYTES_MAX {
            return;
        }
        all.sort_unstable();
        let mut cut = None;
        for (made, b) in all {
            if total <= PROOF_BYTES_MAX {
                break;
            }
            total -= b;
            cut = Some(made);
        }
        let Some(cut) = cut else { return };
        for p in self.items.iter_mut().filter_map(|it| it.preview.as_mut()) {
            p.proofs
                .retain(|g| Some(g.garment) == shown || g.made > cut);
        }
    }

    pub fn rendering(&self) -> bool {
        self.inflight || !self.queue.is_empty()
    }

    pub fn sheet_job_bytes(&self) -> u64 {
        let w_px = (self.roll_mm / 25.4 * 720.0).round() as u64;
        let rows = (self.length_mm() / 25.4 * 1440.0).round() as u64;
        48 + 5 * rows * ((w_px * 2).div_ceil(8).div_ceil(4) * 4)
    }

    /// Pre-flight findings for the sheet: (ok, text).
    pub fn preflight(&self) -> Vec<(bool, String)> {
        self.preflight_findings().0
    }

    /// Pairs of items whose INK overlaps on the sheet: opaque pixels of both
    /// at the same spot, sampled every [`OVERLAP_STEP_MM`]. Boxes that only
    /// overlap where one of them is transparent (an uncropped PNG's margin)
    /// don't count. Cached until an item moves, resizes or changes; computed
    /// once per frame (the view asks per item) and not while a drag runs
    /// (the last answer stands until the release).
    pub fn ink_overlaps(&self) -> Vec<(usize, usize)> {
        let frame = self.project.poll_gen();
        if let Some(c) = self.overlap_cache.borrow().as_ref()
            && ((frame != 0 && c.frame == frame) || self.gesture.is_some())
        {
            return c.pairs.clone();
        }
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for it in &self.items {
            [it.x_mm, it.y_mm, it.w_mm, it.h_mm()]
                .map(f32::to_bits)
                .hash(&mut h);
            // The check samples the working image; a re-made one (after a
            // turn, crop or other edit) must recompute.
            (Arc::as_ptr(&it.image) as usize).hash(&mut h);
            it.stale().hash(&mut h);
        }
        let key = h.finish();
        let mut cache = self.overlap_cache.borrow_mut();
        if let Some(c) = cache.as_mut()
            && c.key == key
        {
            c.frame = frame;
            return c.pairs.clone();
        }
        let pairs = overlap::ink_overlaps(&self.items, &mut self.ink_masks.borrow_mut());
        *cache = Some(OverlapCache {
            key,
            frame,
            pairs: pairs.clone(),
        });
        pairs
    }

    /// Select the items whose ink overlaps another's (Preflight's fix).
    pub fn select_overlapping(&mut self) {
        let mut sel: Vec<usize> = self
            .ink_overlaps()
            .into_iter()
            .flat_map(|(a, b)| [a, b])
            .collect();
        sel.sort_unstable();
        sel.dedup();
        if !sel.is_empty() {
            self.selection = sel;
        }
    }

    /// Pre-flight findings with the fix each one offers.
    pub fn preflight_checks(&self) -> Vec<(bool, String, Option<PreflightFix>)> {
        let (checks, semi_at) = self.preflight_findings();
        let overlap_at = checks
            .iter()
            .position(|(_, m)| m.ends_with(INK_OVERLAP_TAIL));
        checks
            .into_iter()
            .enumerate()
            .map(|(i, (ok, m))| {
                let fix = if ok {
                    None
                } else if Some(i) == semi_at {
                    Some(PreflightFix::SolidEdges)
                } else if Some(i) == overlap_at {
                    Some(PreflightFix::SelectOverlapping)
                } else {
                    None
                };
                (ok, m, fix)
            })
            .collect()
    }

    /// The findings, and which one is the semi-transparency check.
    fn preflight_findings(&self) -> (Vec<(bool, String)>, Option<usize>) {
        let mut out = Vec::new();
        let mut semi_at = None;
        if self.items.is_empty() {
            return (out, semi_at);
        }
        let low = self.items.iter().filter(|i| i.dpi() < 150.0).count();
        out.push(if low == 0 {
            (true, "Resolution ≥ 150 ppi on all items".into())
        } else {
            (
                false,
                format!(
                    "{low} {} below 150 ppi",
                    if low == 1 { "item" } else { "items" }
                ),
            )
        });
        let semi: u64 = self.items.iter().map(|i| i.semi_px).sum();
        semi_at = Some(out.len());
        out.push(if semi == 0 {
            (true, "No ghost pixels".into())
        } else {
            (false, format!("{} ghost pixels", thousands(semi)))
        });
        // Only ink on ink counts: boxes may overlap where one is transparent.
        let overlaps = self.ink_overlaps();
        if !overlaps.is_empty() {
            let mut n: Vec<usize> = overlaps.iter().flat_map(|&(a, b)| [a, b]).collect();
            n.sort_unstable();
            n.dedup();
            out.push((false, format!("{} items{INK_OVERLAP_TAIL}", n.len())));
        }
        // A paper on OpenDTF's driver: the margins are what doesn't print.
        if self.escp_paper().is_some() {
            let n = self.escp_clipped().len();
            out.push(if n == 0 {
                (
                    true,
                    "Everything is inside the paper's printable area".into(),
                )
            } else {
                (
                    false,
                    format!(
                        "{n} {} into the paper's margins: that part won't print",
                        if n == 1 {
                            "item reaches"
                        } else {
                            "items reach"
                        }
                    ),
                )
            });
            return (out, semi_at);
        }
        let off = self
            .items
            .iter()
            .filter(|i| i.x_mm + i.w_mm > self.roll_mm + 0.5)
            .count();
        out.push(if off == 0 {
            (true, "Everything fits the printable width".into())
        } else {
            (
                false,
                format!(
                    "{off} {} past the printable edge",
                    if off == 1 { "item" } else { "items" }
                ),
            )
        });
        if let Some(len) = self.media.fixed_length_mm() {
            let over = self
                .items
                .iter()
                .filter(|i| i.y_mm + i.h_mm() > len + 0.5)
                .count();
            if over > 0 {
                out.push((false, format!("{over} item(s) past the end of the media")));
            }
        }
        // Designs keep their place across the film: what counts is how far
        // the artwork reaches from the print start, against the printable
        // width (film − film guard, capped by the reach).
        let limit = self.roll_mm;
        let span = self.artwork_span_mm();
        if span > limit + 0.5 {
            out.push((
                false,
                format!(
                    "Artwork reaches {} from the left edge; printable ≈ {}",
                    self.fmt_len(span),
                    self.fmt_len(limit)
                ),
            ));
        }
        (out, semi_at)
    }
}

/// `113300` → `113,300`.
pub fn thousands(n: u64) -> String {
    let d = n.to_string();
    let mut out = String::with_capacity(d.len() + d.len() / 3);
    for (i, ch) in d.chars().enumerate() {
        if i > 0 && (d.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// The layout key and the overlapping item pairs it gave.
pub struct OverlapCache {
    key: u64,
    /// The poll generation it was last confirmed in.
    frame: u64,
    pairs: Vec<(usize, usize)>,
}

/// Sampling step of the ink-overlap check, mm.
pub const OVERLAP_STEP_MM: f32 = 0.5;

/// Whether a pixel counts as ink for the overlap check (as the white layer
/// does: alpha above the underbase threshold).
pub const OVERLAP_ALPHA: u8 = 8;

/// The alpha of `it` at sheet point (x, y) mm, from its working image: the
/// artwork with its edits applied (turns, flips, crop, background removal…),
/// so it matches the item's placed geometry. (The proxy is the *unedited*
/// source; sampling it against a turned item's size gave false overlaps after
/// a nest rotated art.) `None` while the working image is still being made.
/// The reference [`overlap::ink_overlaps`] is tested against.
#[cfg(test)]
fn alpha_at(it: &Item, x: f32, y: f32) -> Option<u8> {
    if it.stale() {
        return None;
    }
    let img = &it.image;
    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 {
        return Some(0);
    }
    let u = (x - it.x_mm) / it.w_mm.max(1e-3);
    let v = (y - it.y_mm) / it.h_mm().max(1e-3);
    if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
        return Some(0);
    }
    let px = ((u * w as f32) as u32).min(w - 1);
    let py = ((v * h as f32) as u32).min(h - 1);
    Some(img.get_pixel(px, py).0[3])
}

/// Whether the ink of `a` and `b` overlaps anywhere (the reference).
#[cfg(test)]
fn ink_overlap(a: &Item, b: &Item) -> bool {
    let x0 = a.x_mm.max(b.x_mm);
    let y0 = a.y_mm.max(b.y_mm);
    let x1 = (a.x_mm + a.w_mm).min(b.x_mm + b.w_mm);
    let y1 = (a.y_mm + a.h_mm()).min(b.y_mm + b.h_mm());
    if x1 <= x0 || y1 <= y0 {
        return false;
    }
    let mut y = y0 + OVERLAP_STEP_MM / 2.0;
    // Not checkable until both working images exist (a moment after an edit
    // or a nest's turns): no finding yet rather than a false one.
    if a.stale() || b.stale() {
        return false;
    }
    while y < y1 {
        let mut x = x0 + OVERLAP_STEP_MM / 2.0;
        while x < x1 {
            let ink = |it: &Item| alpha_at(it, x, y).is_some_and(|al| al > OVERLAP_ALPHA);
            if ink(a) && ink(b) {
                return true;
            }
            x += OVERLAP_STEP_MM;
        }
        y += OVERLAP_STEP_MM;
    }
    false
}

/// A one-click fix a preflight finding offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreflightFix {
    /// Make soft edges solid ([`State::make_edges_solid`]).
    SolidEdges,
    /// Select the items whose ink overlaps ([`State::select_overlapping`]).
    SelectOverlapping,
}

/// The end of the ink-overlap finding ("2 items with overlapping ink").
pub const INK_OVERLAP_TAIL: &str = " with overlapping ink";

/// An artwork file as loaded: pixels, spot white channel, embedded ICC profile.
pub struct Artwork {
    pub image: RgbaImage,
    pub spot: Option<ItemSpot>,
    pub icc: Option<Vec<u8>>,
}

/// Read an artwork file (PNG, TIFF, JPEG).
pub fn load_artwork(p: &std::path::Path) -> Result<Artwork, String> {
    // A TIFF with a "W1" / "White" spot channel: the `image` crate would
    // drop the channel, so read it (and the RGBA) ourselves.
    let tiff = opendtf_rip::spot::open_spot_white(p);
    let opened = match &tiff {
        Some(t) => Ok((
            image::DynamicImage::ImageRgba8(t.rgba.clone()),
            // The embedded profile, if `image` can read the file.
            opendtf_rip::color::open_image(p)
                .ok()
                .and_then(|(_, icc)| icc),
        )),
        None => opendtf_rip::color::open_image(p),
    };
    match opened {
        Ok((img, icc)) => Ok(Artwork {
            image: img.to_rgba8(),
            spot: tiff.map(|t| ItemSpot::new(t.white.name, t.white.plane)),
            icc,
        }),
        Err(e) => Err(format!("Couldn't open {}: {e}", p.display())),
    }
}

/// Keep a crop box inside the image with a minimum size.
pub fn clamp_crop(c: [f32; 4]) -> [f32; 4] {
    let w = c[2].clamp(0.02, 1.0);
    let h = c[3].clamp(0.02, 1.0);
    [c[0].clamp(0.0, 1.0 - w), c[1].clamp(0.0, 1.0 - h), w, h]
}

/// Keep a crop box at normalized aspect `r` (width / height) after handle
/// `h` moved: the edge or corner opposite the handle stays put.
pub fn fit_aspect(c: [f32; 4], h: u8, r: f32) -> [f32; 4] {
    if h == 8 || r <= 0.0 {
        return c;
    }
    let [x, y, w, hh] = c;
    let (mut w2, mut h2) = if matches!(h, 1 | 5) {
        (hh * r, hh)
    } else {
        (w, w / r)
    };
    // Anchor: 0 = left/top edge stays, 1 = right/bottom stays, 2 = center.
    let ax = match h {
        0 | 6 | 7 => 1,
        1 | 5 => 2,
        _ => 0,
    };
    let ay = match h {
        0..=2 => 1,
        3 | 7 => 2,
        _ => 0,
    };
    let (px, py) = ([x, x + w, x + w / 2.0][ax], [y, y + hh, y + hh / 2.0][ay]);
    let room = |p: f32, a: usize| match a {
        0 => 1.0 - p,
        1 => p,
        _ => 2.0 * p.min(1.0 - p),
    };
    let k = (room(px, ax) / w2).min(room(py, ay) / h2).min(1.0);
    w2 *= k;
    h2 *= k;
    let nx = [px, px - w2, px - w2 / 2.0][ax];
    let ny = [py, py - h2, py - h2 / 2.0][ay];
    [nx.max(0.0), ny.max(0.0), w2.max(0.02), h2.max(0.02)]
}

/// A text item can be redrawn from its outlines (freeform width, sharp at
/// any size) unless it was turned a quarter or cropped; then it's resized
/// as an image.
/// Where point text `spec` on `it` stays fixed as its width changes, as a
/// fraction of the width from the left (0 left, ½ center, 1 right), or
/// `None` (box text keeps its box; text turned a quarter grows downward).
fn text_anchor(it: &Item, spec: &TextSpec) -> Option<f32> {
    if spec.box_pt.is_some() || !it.edits.quarter_turns.is_multiple_of(2) {
        return None;
    }
    let a = match spec.align {
        textart::TextAlign::Left => 0.0,
        textart::TextAlign::Center => 0.5,
        textart::TextAlign::Right => 1.0,
    };
    // Turned half round or flipped across, the text's left is on the right.
    let mirrored = (it.edits.quarter_turns % 4 == 2) != it.edits.flip_h;
    Some(if mirrored { 1.0 - a } else { a })
}

/// Text items are redrawn from their outlines at any size, stretch, quarter
/// turn and crop (the turn and crop then apply to the sharp raster).
fn textart_can_redraw(it: &Item) -> bool {
    it.text.is_some()
}

fn first_line(t: &str) -> String {
    let l = t.lines().next().unwrap_or("").trim();
    if l.chars().count() > 24 {
        format!("{}…", l.chars().take(24).collect::<String>())
    } else {
        l.to_string()
    }
}

impl State {
    /// Launch: show a newer release a previous check found, and ask GitHub
    /// again (when automatic checks are on).
    pub fn launch_update_check(&mut self) {
        let p = &self.prefs.prefs;
        if !p.check_updates {
            return;
        }
        if let (Some(r), Some(run)) = (&p.update_latest, update::running())
            && r.version().is_some_and(|v| v > run)
        {
            update::seed(update::Status::Available(r.clone()));
        }
        // Every launch asks (and then every day while the app stays open:
        // tick_update_check).
        update::check();
        self.update_tried_at = update::now_secs();
        self.maybe_download_update();
    }

    /// While the app stays open: ask again a day after the last automatic
    /// check (not while printing; then right after). Wakes the loop when
    /// the day is up.
    pub fn tick_update_check(&mut self, tx: &mut rune::Tx) {
        if headless() {
            return;
        }
        let now = update::now_secs();
        let on = self.prefs.prefs.check_updates;
        match update::while_open(on, self.update_tried_at, now, !self.idle()) {
            update::Next::Never => {}
            update::Next::CheckNow => {
                update::check();
                self.update_tried_at = now;
                tx.wake_after(update::CHECK_EVERY);
            }
            update::Next::In(d) => tx.wake_after(d),
        }
    }

    /// Help → Check for Updates…: ask now (skips ignored).
    pub fn check_updates_now(&mut self) {
        self.help = Some(Help::Updates);
        update::check();
    }

    /// Pick up a finished check: remember a good answer for the daily limit
    /// and the launch notice. Failures change nothing.
    fn poll_update(&mut self) -> bool {
        let snap = update::snapshot();
        if snap.generation == self.update_seen {
            return false;
        }
        self.update_seen = snap.generation;
        let latest = match snap.status {
            update::Status::UpToDate => None,
            update::Status::Available(r) => Some(r),
            _ => return true,
        };
        let now = update::now_secs();
        self.set_prefs(|p| {
            p.update_checked_at = now;
            p.update_latest = latest;
        });
        self.maybe_download_update();
        true
    }

    /// The release the status bar offers: found, not skipped, checks on, and
    /// the printer idle (never during a print or maintenance).
    pub fn update_notice(&self) -> Option<update::Release> {
        let update::Status::Available(r) = update::snapshot().status else {
            return None;
        };
        let busy = self.print_flow.printing().is_some()
            || self.print_flow.maintaining().is_some()
            || self.print_flow.manual().is_some();
        // Installing itself: the download (quiet) and then "Update ready"
        // take the notice's place; a failed download shows it again.
        let automatic = self.update_job(&r).is_some()
            && !matches!(self.updater.stage(), updater::Stage::Failed { .. });
        (self.prefs.prefs.check_updates
            && r.tag != self.prefs.prefs.update_skip
            && !busy
            && !automatic)
            .then_some(r)
    }

    /// "Skip this version": no automatic notice for this release.
    pub fn skip_update(&mut self, tag: String) {
        self.update_open = false;
        self.set_prefs(|p| p.update_skip = tag);
    }

    /// Preferences → Updates: the automatic checks on or off.
    pub fn set_check_updates(&mut self, on: bool) {
        self.update_open = false;
        self.set_prefs(|p| p.check_updates = on);
        if on && !headless() {
            self.launch_update_check();
        }
        if !on {
            // Off means off: no download goes on, nothing installs.
            self.updater.cancel();
        }
    }

    /// Settings › Updates › Install updates automatically.
    pub fn set_auto_install(&mut self, on: bool) {
        self.update_open = false;
        self.set_prefs(|p| p.auto_install = on);
        if on {
            self.maybe_download_update();
        } else {
            self.updater.cancel();
        }
    }
}

/// Headless (`--snap`) renders never start background threads.
pub fn headless() -> bool {
    std::env::args().any(|a| a.starts_with("--snap"))
}

/// Projects open; images are added to the sheet (drag and drop, the Dock).
pub fn open_files(s: &mut State, files: &[std::path::PathBuf], tx: &mut Tx) {
    let project = files.iter().find(|f| {
        f.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(project::EXT))
    });
    if let Some(p) = project {
        project::guard(s, tx, project::After::OpenPath(p.clone()));
        return;
    }
    // Artwork, folders of artwork and ZIP archives (batch import).
    let imgs: Vec<std::path::PathBuf> = files
        .iter()
        .filter(|f| view::is_image(f) || f.is_dir() || import::is_zip(f))
        .cloned()
        .collect();
    if imgs.is_empty() {
        s.message = Some(
            "Drop PNG, TIFF, JPEG, WebP, GIF, HEIC, SVG or PDF files, folders or ZIP archives."
                .into(),
        );
    } else {
        s.add(&imgs);
    }
}

/// The window / Dock icon while running outside an app bundle (`cargo
/// run`, the Linux AppImage): a bundled macOS app shows its own `.icns`.
fn set_app_icon() {
    let bundled =
        std::env::current_exe().is_ok_and(|p| p.to_string_lossy().contains(".app/Contents/MacOS/"));
    if !bundled {
        let _ = rune::set_app_icon(include_bytes!("../assets/icon-512.png").to_vec());
    }
}

/// The caret's blink half-period, ms.
pub const CARET_BLINK_MS: u64 = 530;

/// Text being edited on the canvas (see [`State::text_editing`]).
#[derive(Debug, Clone)]
pub struct TextEditing {
    pub index: usize,
    pub cur: textedit::Cursor,
    /// Made by this session (removed again if left empty).
    pub created: bool,
    /// When the caret last moved (its blink restarts there).
    pub since: std::time::Instant,
    /// The last click and how many in a row (double / triple click).
    pub last_click: Option<(std::time::Instant, u8)>,
}

impl TextEditing {
    fn new(index: usize, cur: textedit::Cursor, created: bool) -> Self {
        Self {
            index,
            cur,
            created,
            since: std::time::Instant::now(),
            last_click: None,
        }
    }
}

/// Redraw a text item off the UI thread.
#[derive(Debug, Clone)]
pub struct TextJob {
    index: usize,
    /// The item's source when asked (finds the item again, even if moved).
    source: Arc<RgbaImage>,
    spec: TextSpec,
    /// "Fit box": the box (mm) the text fills.
    fit: Option<[f32; 2]>,
    /// A sharper redraw for the item's size (no layout change).
    refresh: bool,
    epoch: u64,
}

pub struct TextDone {
    job: TextJob,
    img: Result<(RgbaImage, TextSpec), String>,
}

fn run_text_job(job: TextJob) -> TextDone {
    let mut spec = job.spec.clone();
    let img = (|| {
        if let Some([w, h]) = job.fit {
            spec.scale_x = textart::fit_scale_x(&spec, w, h)?;
        }
        let img = textart::render_at(&spec, spec.dpi)?;
        Ok((img, spec))
    })();
    TextDone { job, img }
}

thread_local! {
    /// Tests that check off-thread text drawing turn this on.
    static TEXT_ASYNC_IN_TESTS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Text is drawn on the calling thread: headless renders, and tests
/// (unless they ask for the real, off-thread path).
fn sync_text() -> bool {
    headless() || (cfg!(test) && !TEXT_ASYNC_IN_TESTS.with(|c| c.get()))
}

impl State {
    /// Printer › Try the cleaning station again: the user checked the
    /// station; the next clean or start-up moves it once more (and stops
    /// again if it still doesn't move).
    pub fn station_retry(&mut self) {
        match opendtf_usb::station::fault() {
            Some(what) => {
                crate::support::info(format!("station: retry asked (was: {what})"));
                opendtf_usb::station::clear_fault();
                self.message = Some(
                    "The cleaning station will be tried once more at the next clean or start-up."
                        .into(),
                );
            }
            None => self.message = Some("The cleaning station isn't stopped.".into()),
        }
    }
}

/// `App::on_placement`: the launch check (window_fit), then remember the
/// placement; it's saved once the window has stayed put for a moment.
fn on_placement(s: &mut State, p: rune::WindowPlacement, tx: &mut Tx) -> bool {
    window_fit::on_placement(s, p, tx);
    if let Some(w) = window_fit::SavedWindow::from_placement(&p) {
        s.placement_pending = Some((w, std::time::Instant::now()));
        tx.wake_after(PLACEMENT_SAVE_AFTER);
    }
    false
}

/// A moved or resized window is saved this long after it stops changing.
const PLACEMENT_SAVE_AFTER: std::time::Duration = std::time::Duration::from_millis(800);

impl State {
    /// Save the window's placement once it has settled (`now`: also at
    /// quit).
    pub fn save_placement(&mut self, now: bool) {
        let Some((w, at)) = self.placement_pending else {
            return;
        };
        if !now && at.elapsed() < PLACEMENT_SAVE_AFTER {
            return;
        }
        self.placement_pending = None;
        if self.prefs.prefs.window != Some(w) {
            self.set_prefs_quiet(|p| p.window = Some(w));
        }
    }
}

fn main() {
    // The release pipeline: this build's own updater, end to end except
    // installing (no window, no settings, no printer).
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--self-test-update") {
        std::process::exit(updater::self_test_cli(args.get(i + 1).map(String::as_str)));
    }
    // Windows: the printer driver switch, started elevated by OpenDTF (or by
    // the setup): no window, no settings.
    if let Some(i) = args.iter().position(|a| a == driver_helper::FLAG) {
        std::process::exit(driver_helper::run_cli(&args[i + 1..]));
    }
    // Windows, the per-user install: update and uninstall without
    // PowerShell (see win_install).
    for (flag, run) in [
        (
            "--update-apply",
            win_install::apply_cli as fn(&[String]) -> i32,
        ),
        ("--update-self-test", win_install::self_test_cli),
        ("--uninstall", win_install::uninstall_cli),
        ("--uninstall-finish", win_install::uninstall_finish_cli),
        // CI: the Linux keep-awake and USB-rule paths.
        ("--self-test-keep-awake", keep_awake::self_test_cli),
        ("--udev", udev::cli),
    ] {
        if let Some(i) = args.iter().position(|a| a == flag) {
            std::process::exit(run(&args[i + 1..]));
        }
    }
    if !headless() {
        support::init(project::settings_dir().as_deref());
    }
    // A crash of the UI while a job prints stops the job safely first.
    safety::install_panic_hook();
    let spec = AppSpec {
        scenes: scenes::SCENES,
        // Runs for keys the focused control didn't take (or every key while
        // nothing has focus); `keys::on_key` leaves focused fields alone.
        on_key: Some(keys::on_key),
        setup: Some(|s: &mut State, waker| {
            s.latest.set_waker(waker.clone());
            s.proc_job.set_waker(waker.clone());
            s.live_job.set_waker(waker.clone());
            s.compare.set_waker(waker.clone());
            s.text_job.set_waker(waker.clone());
            textart::set_waker(waker.clone());
            driver::set_waker(waker.clone());
            update::set_waker(waker.clone());
            s.settle.set_waker(waker.clone());
            s.prepare_job.set_waker(waker.clone());
            s.queue_prep.set_waker(waker.clone());
            s.gang.job.set_waker(waker.clone());
            s.export.set_waker(waker.clone());
            s.sys.set_waker(waker.clone());
            s.escp.set_waker(waker.clone());
            s.proof.set_waker(waker.clone());
            s.waker = Some(waker.clone());
            if !headless() {
                update::allow_network();
                s.launch_update_check();
                // The added Epsons' states and ink, once at start.
                s.escp_refresh_status();
                project::spawn_ticker(waker);
                // The printer service: only with the printer tools on (and
                // after a first launch's question is answered).
                s.start_printer_service();
                support::info(format!(
                    "start-up: window ready {} ms after launch",
                    support::started().elapsed().as_millis()
                ));
            }
        }),
        poll: Some(|s: &mut State, _, tx: &mut Tx| {
            let mut changed = s.poll_jobs();
            changed |= s.tick_caret(tx);
            s.save_placement(false);
            s.tick_hold(tx);
            changed |= s.poll_print();
            // Right after the worker's result: the run's next step starts
            // before the queue could take the printer.
            changed |= s.tick_schedule(tx);
            s.tick_update_check(tx);
            changed |= s.poll_driver();
            changed |= s.tick_usb_ports();
            changed |= s.tick_daily();
            changed |= s.tick_awake(tx);
            changed |= s.tick_travel();
            changed |= s.tick_add_more_hint();
            let (queued, retry) = s.pump_queue();
            changed |= queued;
            if retry {
                // The print worker is letting go of the printer.
                tx.wake_after(Duration::from_millis(200));
            }
            changed |= s.tick_toast(tx);
            changed |= s.tick_message(tx);
            changed |= s.poll_update();
            changed |= s.poll_updater();
            changed |= s.poll_imports();
            changed |= project::tick(s, tx);
            changed |= s.poll_hot_folder();
            support::observe(s);
            menus::refresh(s);
            changed
        }),
        ..AppSpec::new("OpenDTF", (1440.0, 900.0), take_launch_state, view::view)
    };
    // The real start-up state: the menus are built from it, then the app
    // takes it (one state built at launch, not a throwaway one too).
    let init = State::new();
    let launch_prefs = prefs::Prefs::load_default();
    if !headless() {
        // Wayland app_id / X11 WM_CLASS: matches the desktop entry
        // (packaging/linux/org.opendtf.OpenDTF.desktop) and its icon.
        rune::set_app_id("org.opendtf.OpenDTF");
        set_app_icon();
    }
    let app = menus::items(&init, true)
        .into_iter()
        .fold(rune::App::new(spec), rune::App::menu_item)
        // Unsaved changes: ask before the window closes or the app quits.
        .on_close_request(project::on_close_request)
        .on_quit_request(project::on_quit_request)
        .on_quit(project::on_quit)
        // Files opened with the app: dropped on the Dock icon, Finder's
        // "Open With", a double-clicked .odtf (Linux: `Exec=… %U`).
        .on_open_files(open_files)
        // Open inside the screen's work area (never under the taskbar),
        // then shrink or move it there if it still doesn't fit (window_fit).
        .centered()
        .on_placement(on_placement)
        .color_scheme(launch_prefs.theme.scheme())
        // The app draws its own titlebar: the toolbar. macOS puts the traffic
        // lights in that band's vertical middle, in line with the logo.
        // On Windows and Linux the in-window menu bar is the titlebar band
        // (the caption buttons sit at its right end).
        .titlebar(if cfg!(target_os = "macos") {
            rune::Titlebar::new(view::TOOLBAR_H)
                .traffic_lights(16.0, (view::TOOLBAR_H - 14.0) / 2.0)
        } else {
            rune::Titlebar::new(view_edit::MENU_H)
        });
    // Reopen where it was closed (checked against today's screens; else
    // centered as above). Never for headless runs or tests.
    let app = match launch_prefs
        .window
        .filter(|_| !headless())
        .and_then(|w| window_fit::restore_plan(&w, &window_fit::screens(&rune::displays())))
    {
        Some(p) => app.window_placement(p),
        None => app,
    };
    menus::install(app.handle(), &init);
    LAUNCH_STATE.with(|l| *l.borrow_mut() = Some(init));
    app.run();
}

thread_local! {
    /// The state `main` built for the menus, until the app takes it.
    static LAUNCH_STATE: std::cell::RefCell<Option<State>> = const { std::cell::RefCell::new(None) };
}

/// The app's initial state: the one `main` built, else a new one (headless
/// scenes ask for one per scene).
fn take_launch_state() -> State {
    match LAUNCH_STATE.with(|l| l.borrow_mut().take()) {
        Some(s) => s,
        None => State::new(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn resizing_keeps_halftone_and_knockout_screens_at_their_lpi() {
        let img = image::RgbaImage::from_pixel(600, 400, image::Rgba([90, 120, 200, 255]));
        let mut it = Item::new("art", img, 50.8); // 2 in wide: 300 dpi
        it.halftone = Some(Halftone::default().options(it.edit_dpi()));
        it.edits.knockout = Some(opendtf_rip::knockout::Knockout::for_garment(
            [0, 0, 0],
            it.edit_dpi(),
        ));
        assert!(!it.sync_screen_dpi(), "already in sync");
        it.w_mm = 101.6; // twice the size: 150 dpi
        assert!(it.sync_screen_dpi());
        assert!((it.halftone.unwrap().px_per_inch - 150.0).abs() < 0.5);
        assert!((it.edits.knockout.unwrap().px_per_inch - 150.0).abs() < 0.5);
        assert!(it.stale(), "re-screened on the next pass");
    }

    use super::*;

    #[test]
    fn a_print_uses_the_two_way_alignment_saved_for_its_speed() {
        use opendtf_protocol::pass::{HOME_ADJUST_MAX, PrintSpeed};
        let mut s = State::default();
        s.prefs.prefs.bidi_adjust = [2, -9, 99];
        s.print.speed = PrintSpeed::High;
        assert_eq!(s.job_weave().home_adjust, 2);
        s.print.speed = PrintSpeed::Medium;
        assert_eq!(s.job_weave().home_adjust, -9);
        assert_eq!(s.job_weave().speed, PrintSpeed::Medium);
        // Out-of-range saved values are clamped when a job uses them.
        s.print.speed = PrintSpeed::Low;
        assert_eq!(s.job_weave().home_adjust, HOME_ADJUST_MAX);
        // The sheet's own weave (estimates, previews) carries none.
        assert_eq!(s.print.weave().home_adjust, 0);
    }

    /// A running print (fake progress, no USB) whose driver reports `live`
    /// passes since the last clean, finished or not.
    fn printing_with(s: &mut State, live: u32, finished: Option<Result<f64, String>>) {
        let plan = print::Plan::example(50);
        let progress = print::Progress {
            total: plan.passes,
            finished,
            ..Default::default()
        };
        progress.control.set_passes_since_clean(live);
        s.print_progress = Some(Arc::new(Mutex::new(progress.clone())));
        s.print_flow = PrintFlow::Printing { plan, progress };
    }

    #[test]
    fn the_pass_counter_is_saved_while_printing_and_at_the_end() {
        let mut s = State::default();
        s.prefs.prefs.passes_since_clean = 764;
        printing_with(&mut s, 774, None);
        s.poll_print();
        assert_eq!(s.prefs.prefs.passes_since_clean, 764, "10 passes: not yet");
        assert_eq!(s.passes_since_clean(), 774, "the live count is shown");
        printing_with(&mut s, 790, None);
        s.poll_print();
        assert_eq!(s.prefs.prefs.passes_since_clean, 790, "every 25 passes");
        // A clean during the print: the count went down, saved at once.
        printing_with(&mut s, 3, None);
        s.poll_print();
        assert_eq!(s.prefs.prefs.passes_since_clean, 3);
        // The end of the job saves the final count for the next job.
        printing_with(&mut s, 14, Some(Ok(80.0)));
        s.poll_print();
        assert_eq!(s.prefs.prefs.passes_since_clean, 14);
        assert!(s.print_progress.is_none());
        // ...and survives a restart.
        let back: prefs::Prefs =
            serde_json::from_str(&serde_json::to_string(&s.prefs.prefs).unwrap()).unwrap();
        assert_eq!(back.passes_since_clean, 14);
    }

    #[test]
    fn a_completed_head_cleaning_or_power_flush_resets_the_count_a_failed_one_does_not() {
        for (op, ok, want) in [
            (print::MaintOp::Clean, true, 0),
            (print::MaintOp::PowerFlush, true, 0),
            (print::MaintOp::Clean, false, 500),
            (print::MaintOp::LoadInk, true, 500),
        ] {
            let mut s = State::default();
            s.prefs.prefs.passes_since_clean = 500;
            let progress = print::Progress {
                finished: Some(if ok { Ok(40.0) } else { Err("pump".into()) }),
                ..Default::default()
            };
            s.print_progress = Some(Arc::new(Mutex::new(progress.clone())));
            s.print_flow = PrintFlow::Maintaining { op, progress };
            s.poll_print();
            assert_eq!(s.prefs.prefs.passes_since_clean, want, "{op:?} ok={ok}");
        }
    }

    #[test]
    fn a_print_starts_with_the_saved_count_and_the_interval() {
        let c = print::JobControl::new();
        // What start_print does with the preferences.
        let every = 800;
        c.set_clean_interval(Some(every));
        c.set_passes_since_clean(799);
        assert!(!c.clean_due());
        c.count_pass();
        assert!(c.clean_due(), "the 800th pass makes it due");
        c.set_clean_interval(Some(0));
        assert!(!c.clean_due(), "0 is off");
    }

    fn one_item(w_px: u32, h_px: u32, w_mm: f32) -> State {
        let mut s = State::default();
        let img = image::RgbaImage::from_pixel(w_px, h_px, image::Rgba([200, 30, 30, 255]));
        s.push_item(Item::new("box", img, w_mm));
        s.select(Some(0));
        s
    }

    #[test]
    fn locked_items_keep_their_proportions() {
        let mut s = one_item(400, 200, 100.0);
        assert!(s.items[0].aspect_locked());
        assert!((s.items[0].h_mm() - 50.0).abs() < 0.01);
        // Typing H changes W too.
        s.set_height(25.0, true);
        assert!((s.items[0].w_mm - 50.0).abs() < 0.01);
        assert!((s.items[0].h_mm() - 25.0).abs() < 0.01);
        assert!(s.items[0].edits.stretch.is_none());
    }

    #[test]
    fn unlocked_items_take_any_width_and_height() {
        let mut s = one_item(400, 200, 100.0);
        s.toggle_aspect_lock();
        assert!(!s.items[0].aspect_locked());
        // 8 in × 2 in, exactly.
        s.set_width(203.2, true);
        s.set_height(50.8, true);
        let it = &mut s.items[0];
        assert!((it.w_mm - 203.2).abs() < 0.01 && (it.h_mm() - 50.8).abs() < 0.01);
        // The artwork is stretched to fill the box: 2:1 art in a 4:1 box.
        let r = it.edits.stretch.expect("stretched");
        assert!((r - 0.5).abs() < 1e-3, "{r}");
        it.process_now();
        assert_eq!(it.image.dimensions(), (400, 100));
        assert!((it.h_mm() - 50.8).abs() < 0.01);
        // The resolution counts the squeezed axis: 400 px over 8 in = 50 dpi.
        assert!((it.dpi() - 50.0).abs() < 1.0, "{}", it.dpi());
        // Locking again keeps the size; W then drives H.
        s.toggle_aspect_lock();
        assert!((s.items[0].h_mm() - 50.8).abs() < 0.2);
        s.set_width(101.6, true);
        assert!((s.items[0].h_mm() - 25.4).abs() < 0.2);
        // Undo restores the unlocked state.
        s.undo();
        assert!(!s.items[0].aspect_locked());
    }

    #[test]
    fn a_quarter_turn_swaps_a_free_box() {
        let mut s = one_item(400, 200, 100.0);
        s.toggle_aspect_lock();
        s.set_height(10.0, true);
        let it = &mut s.items[0];
        it.turn(1);
        assert!((it.w_mm - 10.0).abs() < 0.01 && (it.h_mm() - 100.0).abs() < 0.01);
    }

    #[test]
    fn freeform_size_is_saved_and_old_projects_load_locked() {
        let mut s = one_item(400, 200, 100.0);
        s.toggle_aspect_lock();
        s.set_height(10.0, true);
        let f = s.project_file(None, project::Embed::Never).unwrap();
        assert_eq!(f.items[0].h_mm, Some(10.0));
        let json = serde_json::to_string(&f).unwrap();
        assert!(json.contains("\"h_mm\":10"));
        // An item saved before freeform size has no h_mm: locked.
        let old: project::ItemFile = serde_json::from_str(r#"{"name": "a", "w_mm": 50}"#).unwrap();
        assert_eq!(old.h_mm, None);
    }

    fn text_state(text: &str) -> Option<State> {
        if textart::font_file(1).is_none() {
            eprintln!("no system font; skipped");
            return None;
        }
        let mut s = State {
            text_edit: TextEdit::new(text),
            ..Default::default()
        };
        s.add_text();
        assert_eq!(s.items.len(), 1);
        Some(s)
    }

    #[test]
    fn text_settings_apply_live_with_one_undo_step_per_gesture() {
        let Some(mut s) = text_state("LIVE") else {
            return;
        };
        let undo0 = s.undo.len();
        let w0 = s.items[0].source.width();
        // A size drag: one step, the item redrawn on every change.
        for (v, done) in [(90.0, false), (110.0, false), (144.0, true)] {
            s.text.size_pt = v;
            s.text_live("size", done);
        }
        assert_eq!(s.undo.len(), undo0 + 1);
        assert_eq!(s.items[0].text.as_ref().unwrap().size_pt, 144.0);
        assert!(s.items[0].source.width() > w0, "redrawn larger");
        // A color pick: its own step, applied without a button.
        s.text.color = [255, 0, 0];
        s.text_live("color", true);
        assert_eq!(s.undo.len(), undo0 + 2);
        assert_eq!(s.items[0].text.as_ref().unwrap().color, [255, 0, 0]);
        // Typing: one step for the burst, ended by leaving the field.
        for t in ["LIVE!", "LIVE!!"] {
            s.text_edit = TextEdit::new(t);
            s.text_live("typing", false);
        }
        s.end_text_gesture();
        assert_eq!(s.undo.len(), undo0 + 3);
        assert_eq!(s.items[0].text.as_ref().unwrap().text, "LIVE!!");
        assert!(s.items[0].name.ends_with("LIVE!!"));
        // Undo goes back a whole gesture.
        assert!(s.undo());
        assert_eq!(s.items[0].text.as_ref().unwrap().text, "LIVE");
        // With nothing selected, settings are only the next text's defaults.
        s.select(None);
        let before = s.undo.len();
        s.text.size_pt = 20.0;
        s.text_live("size", true);
        assert_eq!(s.undo.len(), before);
    }

    #[test]
    fn selecting_a_text_item_loads_its_settings() {
        let Some(mut s) = text_state("ONE") else {
            return;
        };
        s.text.size_pt = 30.0;
        s.text_edit = TextEdit::new("TWO");
        s.add_text();
        assert_eq!(s.items.len(), 2);
        s.select(Some(0));
        assert_eq!(s.text_edit.text, "ONE");
        assert_eq!(s.text.size_pt, TextSpec::default().size_pt);
        s.select(Some(1));
        assert_eq!((s.text_edit.text.as_str(), s.text.size_pt), ("TWO", 30.0));
    }

    #[test]
    fn font_picker_arrows_apply_live_and_escape_puts_the_font_back() {
        let Some(mut s) = text_state("FONTS") else {
            return;
        };
        if textart::system_fonts().len() < 3 {
            eprintln!("fewer than 3 installed fonts; skipped");
            return;
        }
        let spec0 = s.items[0].text.clone().unwrap();
        let undo0 = s.undo.len();
        s.open_font_picker();
        assert_eq!(s.open, Some("font"));
        s.font_step(1);
        s.font_step(1);
        let tried = s.items[0].text.clone().unwrap();
        assert!(
            tried.font_file.is_some() && tried.font_file != spec0.font_file
                || tried.face != spec0.face
        );
        assert_eq!(s.undo.len(), undo0 + 1, "one step for the session");
        s.close_font_picker(false);
        assert_eq!(s.open, None);
        assert_eq!(s.undo.len(), undo0);
        let back = s.items[0].text.clone().unwrap();
        assert_eq!(
            (back.font_file, back.face),
            (spec0.font_file.clone(), spec0.face)
        );
        assert_eq!(s.text.font_file, spec0.font_file);
        // Enter keeps it (and remembers it as recent).
        s.open_font_picker();
        s.font_step(1);
        let kept = s.text.font_file.clone();
        s.close_font_picker(true);
        assert_eq!(s.items[0].text.as_ref().unwrap().font_file, kept);
        assert_eq!(
            s.recent_fonts.first().map(|r| Some(r.0.clone())),
            Some(kept)
        );
        // Typing filters and highlights the first match without applying it.
        s.open_font_picker();
        let name = textart::system_fonts()[0].name.clone();
        s.font_query = TextEdit::new(&name);
        s.font_query_changed();
        assert_eq!(s.font_hi, Some(0));
        assert!(!s.font_rows().is_empty());
        s.close_font_picker(true);
    }

    #[test]
    fn text_changes_draw_off_the_ui_thread_and_colors_only_recolor() {
        let Some(mut s) = text_state("BIG TEXT") else {
            return;
        };
        TEXT_ASYNC_IN_TESTS.with(|c| c.set(true));
        let wait = |s: &mut State| {
            let t = std::time::Instant::now();
            while s.text_inflight || s.text_next.is_some() {
                if let Some(r) = s.text_job.take() {
                    s.text_done(r);
                }
                assert!(t.elapsed().as_secs() < 30, "text job never finished");
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        };
        wait(&mut s);
        let here = textart::rasterized_here();
        let t = std::time::Instant::now();
        s.text.color = [0, 120, 255];
        s.text_live("color", true);
        let ui = t.elapsed();
        assert_eq!(
            textart::rasterized_here(),
            here,
            "the UI thread drew no glyphs"
        );
        // Drawing on the UI thread takes hundreds of ms; 250 leaves room for
        // a busy shared CI runner (53 ms once, 2026-12-26). The glyph count
        // above is the exact check.
        assert!(ui.as_millis() < 250, "the change returned at once ({ui:?})");
        wait(&mut s);
        let it = &s.items[0];
        assert_eq!(it.text.as_ref().unwrap().color, [0, 120, 255]);
        let p = it.source.pixels().find(|p| p.0[3] == 255).unwrap();
        assert_eq!(&p.0[..3], &[0, 120, 255]);
        TEXT_ASYNC_IN_TESTS.with(|c| c.set(false));
    }

    #[test]
    fn fit_box_text_fills_the_box_exactly() {
        if textart::font_file(1).is_none() {
            eprintln!("no system font; skipped");
            return;
        }
        let mut s = State {
            text_edit: TextEdit::new("PEACE LOVE"),
            ..Default::default()
        };
        s.set_text_fit(true);
        s.text.fit_mm = Some([203.2, 50.8]);
        s.add_text();
        let it = &s.items[0];
        assert!((it.w_mm - 203.2).abs() < 0.01 && (it.h_mm() - 50.8).abs() < 0.01);
        assert!(!it.aspect_locked());
        // Redrawn from outlines at print resolution for 8 in: sharp, and in
        // the box's proportions without a bitmap stretch.
        assert!(it.edits.stretch.is_none());
        assert!(
            it.source.width() as f32 >= 8.0 * textart::PRINT_TEXT_DPI * 0.9,
            "{}",
            it.source.width()
        );
        let aspect = it.source.width() as f32 / it.source.height() as f32;
        assert!((aspect - 4.0).abs() < 0.15, "{aspect}");
    }

    #[test]
    fn point_text_grows_from_its_alignment() {
        for (align, k) in [
            (textart::TextAlign::Left, 0.0),
            (textart::TextAlign::Center, 0.5),
            (textart::TextAlign::Right, 1.0),
        ] {
            let Some(mut s) = text_state("AB") else {
                return;
            };
            s.text.align = align;
            s.text_live("align", true);
            let it = &s.items[0];
            let (x0, y0, w0) = (it.x_mm, it.y_mm, it.w_mm);
            for t in ["ABC", "ABCDEFG"] {
                s.text_edit = TextEdit::new(t);
                s.text_live("typing", false);
            }
            let it = &s.items[0];
            assert!(it.w_mm > w0 + 1.0, "{align:?}: grew");
            let (a, b) = (x0 + w0 * k, it.x_mm + it.w_mm * k);
            assert!((a - b).abs() < 0.05, "{align:?}: anchor {a} -> {b}");
            assert!((it.y_mm - y0).abs() < 1e-4, "{align:?}: top stays");
        }
    }

    #[test]
    fn turned_and_cropped_text_is_redrawn_sharp() {
        let Some(mut s) = text_state("SHARP") else {
            return;
        };
        s.items[0].turn(1);
        s.items[0].edits.crop = Some([0.0, 0.0, 1.0, 0.5]);
        // Make it big: the redraw must cover the visible part at print
        // resolution (in the turned item, the raster's height runs across).
        let w_mm = 60.0;
        let before = s.items[0].source.height();
        s.items[0].w_mm = w_mm;
        s.enqueue(0);
        let it = &s.items[0];
        assert_eq!(it.edits.quarter_turns % 2, 1, "turn kept");
        assert!(it.edits.crop.is_some(), "crop kept");
        assert!(it.edits.stretch.is_none());
        let want = w_mm / 25.4 * textart::PRINT_TEXT_DPI;
        let across = it.source.height() as f32;
        assert!(
            across > before as f32 * 1.5,
            "redrawn larger: {before} -> {across}"
        );
        assert!(across >= want * 0.9, "{across} px for {want}");
    }

    #[test]
    fn batch_import_nests_by_shape_when_that_mode_is_on() {
        let mut s = State {
            spacing_mm: 5.0,
            ..Default::default()
        };
        let w = s.gang_width();
        let l = |n| {
            Item::new(
                format!("L{n}"),
                gang::shape_art(0, 200, [20, 90, 200]),
                w * 0.66,
            )
        };
        s.push_item(Item::new(
            "old",
            image::RgbaImage::from_pixel(10, 10, image::Rgba([0, 0, 0, 255])),
            20.0,
        ));
        let old = (s.items[0].x_mm, s.items[0].y_mm);
        let floor = s.items[0].y_mm + s.items[0].h_mm();
        let lay = |s: &mut State| {
            s.items.truncate(1);
            for n in 0..4 {
                s.push_item(l(n));
            }
            s.lay_out_new(1);
            let bottom = s.items[1..]
                .iter()
                .map(|it| it.y_mm + it.h_mm())
                .fold(0.0f32, f32::max);
            for it in &s.items[1..] {
                assert!(it.y_mm >= floor, "{} at {}", it.name, it.y_mm);
            }
            assert_eq!(
                (s.items[0].x_mm, s.items[0].y_mm),
                old,
                "existing art stays"
            );
            bottom
        };
        s.gang.turns = gang::Turns::Any;
        s.gang.mode = gang::Mode::Boxes;
        let boxes = lay(&mut s);
        s.gang.mode = gang::Mode::Shapes;
        let shapes = lay(&mut s);
        assert!(shapes < boxes - 20.0, "shapes {shapes} vs boxes {boxes}");
    }

    #[test]
    fn batch_import_adds_copies_and_pages_below_the_sheet_in_one_step() {
        let d = std::env::temp_dir().join(format!("opendtf-batch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("order")).unwrap();
        let png = |p: &std::path::Path, w: u32| {
            image::RgbaImage::from_pixel(w, 300, image::Rgba([0, 90, 200, 255]))
                .save(p)
                .unwrap()
        };
        png(&d.join("order/Front x3.png"), 600);
        png(&d.join("order/Back.png"), 300);
        std::fs::write(d.join("order/notes.txt"), b"x").unwrap();
        let mut s = one_item(300, 300, 50.0);
        let undo_before = s.undo.len();
        s.add(&[d.join("order")]);
        // 1 existing + 3 fronts + 1 back.
        assert_eq!(s.items.len(), 5, "{:?}", s.message);
        assert_eq!(s.undo.len(), undo_before + 1, "one undo step");
        assert!(
            s.message
                .as_deref()
                .unwrap_or("")
                .starts_with("Added 4 items from"),
            "{:?}",
            s.message
        );
        assert_eq!(
            s.items.iter().filter(|it| it.name == "Front.png").count(),
            3
        );
        // Laid out below the item that was there, inside the film.
        let floor = s.items[0].y_mm + s.items[0].h_mm();
        for it in &s.items[1..] {
            assert!(it.y_mm >= floor, "{} at {}", it.name, it.y_mm);
            assert!(it.x_mm + it.w_mm <= s.gang_width() + 0.01);
        }
        // Undo takes the whole batch away.
        s.undo();
        assert_eq!(s.items.len(), 1);

        // A three-page PDF: one item per page, each its own page.
        let pdf = d.join("Pages.pdf");
        std::fs::write(&pdf, import::tests::pdf_doc(3)).unwrap();
        s.add(std::slice::from_ref(&pdf));
        assert_eq!(s.items.len(), 4, "{:?}", s.message);
        let pages: Vec<usize> = s.items[1..]
            .iter()
            .map(|it| it.vector.as_ref().map_or(99, |v| v.page))
            .collect();
        assert_eq!(pages, [0, 1, 2]);
        assert_eq!(s.items[3].name, "Pages · page 3.pdf");
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    fn counts_get_thousands_separators() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1000), "1,000");
        assert_eq!(thousands(113_300), "113,300");
        assert_eq!(thousands(12_345_678), "12,345,678");
    }

    /// A fake running job (no worker, no USB).
    fn printing() -> State {
        State {
            print_flow: PrintFlow::Printing {
                plan: print::Plan::example(10),
                progress: print::Progress {
                    done: 3,
                    total: 10,
                    ..Default::default()
                },
            },
            ..State::default()
        }
    }

    #[test]
    fn pause_resume_and_cancel_go_through_the_job_control() {
        let mut s = printing();
        let c = s.print_flow.printing().unwrap().control.clone();
        s.toggle_pause();
        assert!(c.pause_requested());
        assert_eq!(s.print_flow.phase(), Some(print::Phase::Pausing));
        c.set_phase(print::Phase::Paused);
        s.toggle_pause();
        assert!(!c.pause_requested());
        // Cancel asks first; nothing is sent until confirmed.
        s.request_cancel_print();
        assert!(s.cancel_confirm && !c.cancel_requested());
        s.dismiss_cancel_print();
        assert!(!s.cancel_confirm && !c.cancel_requested());
        s.request_cancel_print();
        s.confirm_cancel_print();
        assert!(c.cancel_requested());
        assert_eq!(s.print_flow.phase(), Some(print::Phase::Canceling));
        // No second cancel dialog while canceling.
        s.request_cancel_print();
        assert!(!s.cancel_confirm);
    }

    #[test]
    fn the_panels_cancel_question_is_mirrored_in_the_app() {
        use opendtf_usb::keys::Key;
        let mut s = printing();
        let c = s.print_flow.printing().unwrap().control.clone();
        // Panel RETURN: the app's dialog opens.
        c.panel_key(Key::Return);
        s.poll_print();
        assert!(s.cancel_confirm);
        assert!(s.message.as_deref().unwrap().contains("ENTER = yes"));
        // Panel RETURN again: it closes; the job goes on.
        c.panel_key(Key::Return);
        s.poll_print();
        assert!(!s.cancel_confirm && !c.cancel_requested());
        // Asked on the panel, answered "Keep printing" in the app: the
        // panel's question is withdrawn too.
        c.panel_key(Key::Return);
        s.poll_print();
        s.dismiss_cancel_print();
        assert!(!c.cancel_prompt() && !c.cancel_requested());
        // Asked on the panel, ENTER there: the safe cancel.
        c.panel_key(Key::Return);
        s.poll_print();
        c.panel_key(Key::Enter);
        s.poll_print();
        assert!(c.cancel_requested() && !s.cancel_confirm);
        assert_eq!(s.print_flow.phase(), Some(print::Phase::Canceling));
    }

    #[test]
    fn panel_actions_are_refused_while_busy_or_not_ready() {
        use panel::PanelAction as A;
        // Never starts a worker here (no USB in tests).
        for a in [
            A::Jog(5.0),
            A::FeedBack(5.0),
            A::Clean,
            A::ManualCut,
            A::NozzleCheck,
        ] {
            let mut s = printing();
            s.link = device::Link::Ready;
            s.panel_action(a);
            assert!(s.print_flow.printing().is_some());
            assert!(
                s.message
                    .as_deref()
                    .unwrap()
                    .starts_with("Front panel: Busy")
            );
            assert_eq!(s.device.lock().unwrap().panel_note.as_deref(), Some("Busy"));
            let mut s = State {
                link: device::Link::NeedScript,
                ..State::default()
            };
            s.panel_action(a);
            assert!(matches!(s.print_flow, PrintFlow::Idle), "{a:?}");
        }
    }

    #[test]
    fn jog_and_feed_are_refused_while_busy_or_not_ready() {
        // Printing: busy (never starts a worker).
        let mut s = printing();
        s.link = device::Link::Ready;
        assert!(s.manual_ready().is_err());
        s.manual(print::ManualOp::Jog(20.0));
        assert!(s.print_flow.printing().is_some());
        // Idle but the printer isn't started.
        let mut s = State {
            link: device::Link::NeedScript,
            ..State::default()
        };
        assert!(s.manual_ready().is_err());
        s.manual(print::ManualOp::Feed(5.0));
        assert!(matches!(s.print_flow, PrintFlow::Idle));
        assert!(s.message.unwrap().contains("Start the printer"));
    }

    /// A TIFF with a "W1" channel loads its spot plane; only Spot channel
    /// mode uses it, and it follows the item's rotation.
    #[test]
    fn spot_white_tiff_loads_and_drives_spot_mode() {
        let dir = std::env::temp_dir().join(format!("opendtf-app-spot-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("spot.tif");
        scenes::spot_demo_tiff(&path);
        let mut s = State::default();
        s.add(std::slice::from_ref(&path));
        assert_eq!(s.items.len(), 1);
        let sp = s.items[0].spot.clone().expect("spot channel found");
        assert_eq!(sp.name, "W1");
        assert_eq!(sp.source.dimensions(), s.items[0].source.dimensions());

        let white = |s: &State| {
            let st = s.settings_for(&s.items[0]);
            render::render(&s.items[0].image, st).unwrap().coverage[4]
        };
        let under = white(&s);
        s.print.white_mode = WhiteMode::SpotChannel.index();
        let spot = white(&s);
        assert!(
            spot > 1.0 && spot < under * 0.8,
            "spot {spot} vs under {under}"
        );
        s.print.spot_invert = true;
        assert!(white(&s) > spot, "inverted spot covers the rest");
        s.print.spot_invert = false;
        // Settings in other modes carry no spot plane.
        s.print.white_mode = WhiteMode::FillAll.index();
        assert!(s.settings_for(&s.items[0]).spot_white.is_none());

        // Rotated a quarter turn, the plane is rotated with the art.
        let mut e = Edits::default();
        e.rotate_cw();
        let p = sp.plane_for(&e);
        let (w, h) = sp.source.dimensions();
        assert_eq!(p.0.dimensions(), (h, w));
        std::fs::remove_dir_all(&dir).ok();
    }

    // ── panning, driven through the real view headlessly ─────────────

    mod canvas_pan {
        use super::*;
        use rune::{Cursor, Env, Key, KeyEvent, Mods, PointerButton, Runtime};

        fn app() -> Runtime<State> {
            let mut s = State::default();
            scenes::add_photo(&mut s);
            s.zoom = 3.0;
            let mut rt = Runtime::new(s, view::view, (1440.0, 900.0), Env::new(true, 1.0));
            rt.on_key = Some(keys::on_key);
            rt.frame(0.0);
            settle(&mut rt);
            rt
        }

        /// Let layout motion finish.
        fn settle(rt: &mut Runtime<State>) {
            for _ in 0..120 {
                rt.frame(1.0 / 60.0);
            }
        }

        fn rect(rt: &Runtime<State>, key: &str) -> [f32; 4] {
            rt.elements()
                .into_iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("no {key}"))
                .rect
        }

        fn mid(r: [f32; 4]) -> (f32, f32) {
            (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0)
        }

        fn drag(rt: &mut Runtime<State>, from: (f32, f32), by: (f32, f32)) {
            rt.pointer_move(from.0, from.1);
            rt.pointer_down(from.0, from.1);
            rt.pointer_move(from.0 + by.0 / 2.0, from.1 + by.1 / 2.0);
            rt.pointer_move(from.0 + by.0, from.1 + by.1);
            rt.pointer_up(from.0 + by.0, from.1 + by.1);
            rt.frame(1.0 / 60.0);
        }

        fn close(a: f32, b: f32) -> bool {
            (a - b).abs() < 0.6
        }

        #[test]
        fn items_sit_and_drag_where_the_panned_sheet_draws_them() {
            let mut rt = app();
            rt.update(|s, _| s.pan = [-90.0, -50.0]);
            settle(&mut rt);
            let stage = rect(&rt, "stage");
            let (o, z) = (rt.state.sheet_origin(), rt.state.zoom);
            let it = &rt.state.items[0];
            let (x_mm, y_mm) = (it.x_mm, it.y_mm);
            let r = rect(&rt, "placed-0");
            assert!(
                close(r[0], stage[0] + o[0] + x_mm * z),
                "{r:?} {stage:?} {o:?}"
            );
            assert!(close(r[1], stage[1] + o[1] + y_mm * z));
            // The window point maps back to the item's mm position.
            let mm = pan::to_sheet_mm(
                [r[0] - stage[0], r[1] - stage[1]],
                rt.state.pan,
                rt.state.ruler_w(),
                z,
            );
            assert!(close(mm[0], x_mm) && close(mm[1], y_mm), "{mm:?}");
            // Dragging the item with the select tool moves it by d / zoom.
            let (cx, cy) = mid(r);
            drag(&mut rt, (cx, cy), (60.0, 30.0));
            let it = &rt.state.items[0];
            assert!(close(it.x_mm, x_mm + 60.0 / z) && close(it.y_mm, y_mm + 30.0 / z));
            assert_eq!(rt.state.pan, [-90.0, -50.0], "moving an item doesn't pan");
        }

        #[test]
        fn the_hand_pans_and_leaves_items_alone() {
            let mut rt = app();
            rt.update(|s, _| s.set_tool(Tool::Pan));
            rt.frame(1.0 / 60.0);
            let before = (rt.state.items[0].x_mm, rt.state.items[0].y_mm);
            let r0 = rect(&rt, "placed-0");
            let (cx, cy) = mid(r0);
            rt.pointer_move(cx, cy);
            assert_eq!(rt.cursor(), Cursor::Grab);
            drag(&mut rt, (cx, cy), (-70.0, -40.0));
            assert_eq!(rt.state.pan, [-70.0, -40.0]);
            assert_eq!((rt.state.items[0].x_mm, rt.state.items[0].y_mm), before);
            assert!(rt.state.gesture.is_none());
            // The sheet and its items moved with the pan.
            let r1 = rect(&rt, "placed-0");
            assert!(close(r1[0], r0[0] - 70.0) && close(r1[1], r0[1] - 40.0));
        }

        #[test]
        fn a_middle_drag_pans_with_any_tool() {
            let mut rt = app();
            let before = rt.state.items[0].x_mm;
            let (cx, cy) = mid(rect(&rt, "placed-0"));
            rt.pointer_move(cx, cy);
            rt.button_down(cx, cy, PointerButton::Middle);
            rt.pointer_move(cx - 25.0, cy - 15.0);
            rt.pointer_move(cx - 50.0, cy - 30.0);
            rt.button_up(cx - 50.0, cy - 30.0, PointerButton::Middle);
            rt.frame(1.0 / 60.0);
            assert_eq!(rt.state.pan, [-50.0, -30.0]);
            assert_eq!(rt.state.items[0].x_mm, before);
            assert_eq!(rt.state.tool, Tool::Select);
        }

        fn key(rt: &mut Runtime<State>, key: Key, shift: bool) {
            rt.key(KeyEvent {
                key,
                mods: Mods {
                    shift,
                    ..Mods::default()
                },
            });
            rt.frame(1.0 / 60.0);
        }

        fn type_text(rt: &mut Runtime<State>, t: &str) {
            for ch in t.chars() {
                key(rt, Key::Text(ch.to_string()), false);
            }
        }

        #[test]
        fn text_tool_click_makes_text_and_typing_goes_into_it() {
            if textart::font_file(1).is_none() {
                return;
            }
            let mut rt = app();
            rt.update(|s, _| s.set_tool(Tool::Text));
            rt.frame(1.0 / 60.0);
            let undo0 = rt.state.undo.len();
            // A click on the empty sheet, below the photo.
            let sheet = rect(&rt, "sheet");
            let at = (sheet[0] + 40.0, sheet[1] + sheet[3] - 40.0);
            rt.pointer_move(at.0, at.1);
            rt.pointer_down(at.0, at.1);
            rt.pointer_up(at.0, at.1);
            rt.frame(1.0 / 60.0);
            assert_eq!(rt.state.items.len(), 2, "new text item");
            assert!(rt.state.text_editing.is_some());
            // Tool letters, Space and Backspace edit the text instead of
            // switching tools or deleting the item.
            type_text(&mut rt, "Vt x");
            key(&mut rt, Key::Backspace, false);
            assert_eq!(rt.state.text_edit.text, "Vt ");
            assert_eq!(rt.state.tool, Tool::Text);
            assert!(!rt.state.space_hand);
            type_text(&mut rt, "ok");
            key(&mut rt, Key::Enter, false);
            type_text(&mut rt, "2");
            assert_eq!(rt.state.items[1].text.as_ref().unwrap().text, "Vt ok\n2");
            // Shift+Left selects; typing replaces the selection.
            key(&mut rt, Key::Left, true);
            type_text(&mut rt, "3");
            assert_eq!(rt.state.text_edit.text, "Vt ok\n3");
            // The caret is drawn from the layout while editing.
            assert!(
                rt.elements()
                    .iter()
                    .any(|e| e.key.as_deref() == Some("text-frame")),
                "frame drawn"
            );
            // Esc ends editing; the text stays, and creation plus typing are
            // one undo step.
            key(&mut rt, Key::Escape, false);
            assert!(rt.state.text_editing.is_none());
            assert_eq!(rt.state.items.len(), 2);
            assert_eq!(rt.state.undo.len(), undo0 + 1);
            assert!(rt.state.undo());
            assert_eq!(rt.state.items.len(), 1);
        }

        #[test]
        fn the_text_panel_shows_only_text_and_follows_its_target() {
            let mut rt = app();
            // The photo is selected; the Text tool doesn't show its preview,
            // histogram or name: the panel is for new text.
            rt.update(|s, _| {
                s.select(Some(0));
                s.set_tool(Tool::Text);
            });
            settle(&mut rt);
            let has = |rt: &Runtime<State>, k: &str| {
                rt.elements()
                    .iter()
                    .any(|e| !e.exiting && e.key.as_deref() == Some(k))
            };
            assert!(!has(&rt, "preview-panel") && !has(&rt, "histogram"));
            // The tool, Done and the rest are in the tool bar (no Compare
            // or Reset for text); the panel starts with its groups.
            assert!(has(&rt, "edit-bar") && has(&rt, "edit-done"));
            assert!(!has(&rt, "compare") && !has(&rt, "edit-reset"));
            assert!(!has(&rt, "edit-header"));
            assert_eq!(rt.state.text_panel_title(), "New text");
            assert_eq!(rt.state.text_edit.text, "", "no placeholder string");
            // Other tools still show the image preview.
            rt.update(|s, _| s.set_tool(Tool::Adjust));
            settle(&mut rt);
            assert!(has(&rt, "preview-panel"));
            assert!(has(&rt, "compare") && has(&rt, "edit-reset"));
            if textart::font_file(1).is_none() {
                return;
            }
            // Text being edited (or selected) is the panel's target.
            rt.update(|s, _| {
                s.set_tool(Tool::Text);
                s.new_text_at([5.0, 120.0], None);
                s.text_key(textedit::Edit::Insert("HELLO".into()));
            });
            assert_eq!(rt.state.text_target(), Some(1));
            rt.update(|s, _| s.commit_text_edit());
            assert_eq!(rt.state.text_panel_title(), rt.state.items[1].name);
            // Selecting the photo again: back to new text, empty string.
            rt.update(|s, _| s.select(Some(0)));
            assert_eq!(rt.state.text_panel_title(), "New text");
            assert_eq!(rt.state.text_edit.text, "");
        }

        #[test]
        fn empty_new_text_disappears_without_an_undo_step() {
            if textart::font_file(1).is_none() {
                return;
            }
            let mut rt = app();
            rt.update(|s, _| s.set_tool(Tool::Text));
            rt.frame(1.0 / 60.0);
            let undo0 = rt.state.undo.len();
            let sheet = rect(&rt, "sheet");
            let at = (sheet[0] + 40.0, sheet[1] + sheet[3] - 40.0);
            rt.pointer_down(at.0, at.1);
            rt.pointer_up(at.0, at.1);
            rt.frame(1.0 / 60.0);
            assert_eq!(rt.state.items.len(), 2);
            key(&mut rt, Key::Escape, false);
            assert_eq!(rt.state.items.len(), 1);
            assert_eq!(rt.state.undo.len(), undo0);
        }

        #[test]
        fn the_text_tool_never_moves_artwork_and_a_drag_draws_a_box() {
            if textart::font_file(1).is_none() {
                return;
            }
            let mut rt = app();
            rt.update(|s, _| s.set_tool(Tool::Text));
            rt.frame(1.0 / 60.0);
            let (x0, y0) = (rt.state.items[0].x_mm, rt.state.items[0].y_mm);
            let (cx, cy) = mid(rect(&rt, "placed-0"));
            drag(&mut rt, (cx, cy), (120.0, 60.0));
            rt.frame(1.0 / 60.0);
            assert_eq!(
                (rt.state.items[0].x_mm, rt.state.items[0].y_mm),
                (x0, y0),
                "the photo stays put"
            );
            // The drag drew a text box (as wide as the drag) to type into.
            assert_eq!(rt.state.items.len(), 2);
            let spec = rt.state.items[1].text.clone().unwrap();
            let [w_pt, _] = spec.box_pt.expect("box text");
            let want = 120.0 / rt.state.zoom / 25.4 * 72.0;
            assert!((w_pt - want).abs() < 1.0, "{w_pt} vs {want}");
            type_text(&mut rt, "wrap me please, I am long enough to wrap");
            let l = rt.state.edit_layout().unwrap().1;
            assert!(l.lines.len() >= 2, "wraps in the box");
            // Clicking the text again places the caret (no move either).
            key(&mut rt, Key::Escape, false);
            settle(&mut rt);
            let (tx_, ty_) = (rt.state.items[1].x_mm, rt.state.items[1].y_mm);
            // Near the top of the text (it wrapped into a tall box).
            let r = rect(&rt, "placed-1");
            let (cx, cy) = (r[0] + r[2] / 3.0, r[1] + 25.0);
            rt.pointer_move(cx, cy);
            rt.pointer_down(cx, cy);
            rt.pointer_move(cx + 15.0, cy);
            rt.pointer_move(cx + 30.0, cy);
            rt.pointer_up(cx + 30.0, cy);
            rt.frame(1.0 / 60.0);
            assert_eq!((rt.state.items[1].x_mm, rt.state.items[1].y_mm), (tx_, ty_));
            let e = rt.state.text_editing.as_ref().expect("editing again");
            assert!(e.cur.has_selection(), "the drag selected text");
        }

        #[test]
        fn space_held_is_the_hand_until_released() {
            let mut rt = app();
            rt.update(|s, _| s.set_tool(Tool::Crop));
            let space = KeyEvent {
                key: Key::Text(" ".into()),
                mods: Mods::default(),
            };
            rt.key(space.clone());
            rt.frame(1.0 / 60.0);
            assert!(rt.state.space_hand);
            let x0 = rt.state.items[0].x_mm;
            let (cx, cy) = mid(rect(&rt, "placed-0"));
            drag(&mut rt, (cx, cy), (-40.0, -20.0));
            assert_eq!(rt.state.pan, [-40.0, -20.0]);
            assert_eq!(rt.state.items[0].x_mm, x0);
            rt.key_up(space);
            rt.frame(1.0 / 60.0);
            assert!(!rt.state.space_hand);
            assert_eq!(rt.state.tool, Tool::Crop);
        }

        #[test]
        fn scrolling_pans_and_fit_recenters() {
            let mut rt = app();
            let (cx, cy) = mid(rect(&rt, "stage"));
            rt.pointer_move(cx, cy);
            let s0 = rect(&rt, "sheet");
            rt.wheel_event(rune::WheelEvent::new(-30.0, -45.0).at(cx, cy));
            rt.frame(1.0 / 60.0);
            assert_eq!(rt.state.pan, [-30.0, -45.0]);
            // The sheet follows the fingers at once, without easing behind.
            let s1 = rect(&rt, "sheet");
            assert!(
                close(s1[0], s0[0] - 30.0) && close(s1[1], s0[1] - 45.0),
                "{s0:?} {s1:?}"
            );
            rt.update(|s, tx| {
                keys::run(s, keys::Action::Fit, tx);
            });
            settle(&mut rt);
            let (stage, sheet) = (rect(&rt, "stage"), rect(&rt, "sheet"));
            // The whole film is fitted: the guard strip and the sheet.
            let guard = rect(&rt, "film-guard");
            let far = rect(&rt, "far-film-guard");
            let left = guard[0] - stage[0] - view::RULER;
            let right = stage[0] + stage[2] - (far[0] + far[2]);
            let _ = sheet;
            assert!(close(left, right), "fit centers across: {left} vs {right}");
            let top = sheet[1] - stage[1] - view::RULER;
            let bottom = stage[1] + stage[3] - (sheet[1] + sheet[3]);
            assert!(close(top, bottom), "fit centers down: {top} vs {bottom}");
            assert!(left >= pan::FIT_MARGIN - 0.6 && top >= pan::FIT_MARGIN - 0.6);
            // ⌘1 keeps the middle of the canvas still.
            let c = [rt.state.view_size[0] / 2.0, rt.state.view_size[1] / 2.0];
            let before = pan::to_sheet_mm(c, rt.state.pan, rt.state.ruler_w(), rt.state.zoom);
            rt.update(|s, tx| {
                keys::run(s, keys::Action::ActualSize, tx);
            });
            assert_eq!(rt.state.zoom, ZOOM_100);
            let after = pan::to_sheet_mm(c, rt.state.pan, rt.state.ruler_w(), rt.state.zoom);
            assert!(close(before[0], after[0]) && close(before[1], after[1]));
        }
    }

    // ── multi-selection, driven through the real view ────────────────

    mod canvas_select {
        use super::*;
        use rune::{Env, Mods, PhysicalInput, Runtime};

        fn app(zoom: f32, pan: [f32; 2]) -> Runtime<State> {
            let mut s = State::default();
            scenes::two_photos(&mut s);
            s.zoom = zoom;
            s.pan = pan;
            let mut rt = Runtime::new(s, view::view, (1440.0, 900.0), Env::new(true, 1.0));
            rt.on_key = Some(keys::on_key);
            for _ in 0..120 {
                rt.frame(1.0 / 60.0);
            }
            rt
        }

        fn rect(rt: &Runtime<State>, key: &str) -> [f32; 4] {
            rt.elements()
                .into_iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("no {key}"))
                .rect
        }

        fn mid(r: [f32; 4]) -> (f32, f32) {
            (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0)
        }

        fn drag(rt: &mut Runtime<State>, from: (f32, f32), to: (f32, f32)) {
            rt.pointer_move(from.0, from.1);
            rt.pointer_down(from.0, from.1);
            rt.pointer_move((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0);
            rt.pointer_move(to.0, to.1);
            rt.pointer_up(to.0, to.1);
            rt.frame(1.0 / 60.0);
        }

        fn click(rt: &mut Runtime<State>, at: (f32, f32), mods: Mods) {
            rt.physical_input(PhysicalInput::Modifiers(mods));
            rt.pointer_move(at.0, at.1);
            rt.pointer_down(at.0, at.1);
            rt.pointer_up(at.0, at.1);
            rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
            rt.frame(1.0 / 60.0);
        }

        #[test]
        fn shift_and_cmd_click_toggle_on_the_canvas_and_in_the_list() {
            let mut rt = app(1.0, [0.0, 0.0]);
            let (a, b) = (mid(rect(&rt, "placed-0")), mid(rect(&rt, "placed-1")));
            click(&mut rt, a, Mods::default());
            assert_eq!(rt.state.selection, vec![0]);
            click(&mut rt, b, Mods::SHIFT);
            assert_eq!(rt.state.selection, vec![0, 1]);
            assert_eq!(rt.state.primary(), Some(1));
            click(&mut rt, a, Mods::CMD);
            assert_eq!(rt.state.selection, vec![1]);
            // The list: ⌘ toggles, plain picks one.
            let row0 = mid(rect(&rt, "item-0"));
            click(&mut rt, row0, Mods::CMD);
            assert_eq!(rt.state.selection, vec![1, 0]);
            click(&mut rt, row0, Mods::default());
            assert_eq!(rt.state.selection, vec![0]);
        }

        #[test]
        fn a_marquee_selects_what_it_touches_with_pan_and_zoom() {
            let (zoom, pan) = (0.8, [-30.0, -20.0]);
            let mut rt = app(zoom, pan);
            let stage = rect(&rt, "stage");
            let it = rt.state.items[1].clone();
            // From inside the sheet's empty right edge strip down to the
            // second photo: touches only it.
            let o = rt.state.sheet_origin();
            let to_window = |mm: [f32; 2]| {
                (
                    stage[0] + o[0] + mm[0] * zoom,
                    stage[1] + o[1] + mm[1] * zoom,
                )
            };
            let start = to_window([328.0, it.y_mm + 5.0]);
            let end = to_window([300.0, it.y_mm + 20.0]);
            drag(&mut rt, start, end);
            assert_eq!(rt.state.selection, vec![1]);
            assert!(rt.state.marquee.is_none(), "the band ends with the drag");
            // ⇧ adds to it: a band over the first photo.
            let a = rt.state.items[0].clone();
            rt.physical_input(PhysicalInput::Modifiers(Mods::SHIFT));
            let s2 = to_window([328.0, a.y_mm + 2.0]);
            let e2 = to_window([310.0, a.y_mm + 10.0]);
            drag(&mut rt, s2, e2);
            rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
            let mut sel = rt.state.selection.clone();
            sel.sort();
            assert_eq!(sel, vec![0, 1]);
            // A plain click on the empty sheet deselects.
            let tail = to_window([329.0, rt.state.length_mm() - 1.0]);
            click(&mut rt, tail, Mods::default());
            assert!(rt.state.selection.is_empty());
        }

        #[test]
        fn dragging_one_item_moves_the_group_and_undo_is_one_step() {
            let mut rt = app(1.0, [0.0, 0.0]);
            rt.update(|s, _| {
                for it in &mut s.items {
                    it.w_mm = it.w_mm.min(120.0);
                }
                s.items[0].x_mm = 2.0;
                // The second photo ends 2 mm inside the printable edge (the
                // film less its guard).
                s.items[1].x_mm = s.roll_mm - s.items[1].w_mm - 2.0;
                s.select_all();
            });
            rt.frame(1.0 / 60.0);
            let before: Vec<(f32, f32)> = rt.state.items.iter().map(|i| (i.x_mm, i.y_mm)).collect();
            let (cx, cy) = mid(rect(&rt, "placed-0"));
            drag(&mut rt, (cx, cy), (cx + 6.0, cy + 30.0));
            let after: Vec<(f32, f32)> = rt.state.items.iter().map(|i| (i.x_mm, i.y_mm)).collect();
            // Both moved by the same amount; the group stops at the printable
            // edge (2 mm away), so relative positions hold.
            let d0 = (after[0].0 - before[0].0, after[0].1 - before[0].1);
            let d1 = (after[1].0 - before[1].0, after[1].1 - before[1].1);
            assert!((d0.0 - d1.0).abs() < 1e-3 && (d0.1 - d1.1).abs() < 1e-3);
            assert!((d0.1 - 30.0).abs() < 0.6 && d0.0 > 0.0 && d0.0 <= 2.0 + 1e-3);
            assert_eq!(rt.state.selection.len(), 2, "still both selected");
            rt.update(|s, _| {
                assert!(s.undo());
            });
            let undone: Vec<(f32, f32)> = rt.state.items.iter().map(|i| (i.x_mm, i.y_mm)).collect();
            assert_eq!(undone, before);
        }

        #[test]
        fn a_plain_click_inside_a_group_picks_that_item() {
            let mut rt = app(1.0, [0.0, 0.0]);
            rt.update(|s, _| s.select_all());
            let b = mid(rect(&rt, "placed-1"));
            click(&mut rt, b, Mods::default());
            assert_eq!(rt.state.selection, vec![1]);
        }
    }

    fn three(s: &mut State) {
        // 20, 30 and 50 mm wide, 10 mm tall boxes at uneven spots.
        for (x, y, w) in [(10.0, 5.0, 20.0), (40.0, 50.0, 30.0), (150.0, 20.0, 50.0)] {
            let mut it = Item::new("box", image::RgbaImage::new(w as u32 * 10, 100), w);
            it.x_mm = x;
            it.y_mm = y;
            s.items.push(it);
        }
    }

    #[test]
    fn selection_model_toggle_range_and_primary() {
        let mut s = State::default();
        three(&mut s);
        s.items.push(s.items[0].clone());
        s.select(Some(1));
        s.toggle_select(3);
        assert_eq!(s.selection, vec![1, 3]);
        assert_eq!(s.primary(), Some(3));
        s.toggle_select(1);
        assert_eq!(s.selection, vec![3]);
        // ⇧-click range from the anchor (primary), which stays primary.
        s.select_range(0);
        assert_eq!(s.selection, vec![0, 1, 2, 3]);
        assert_eq!(s.primary(), Some(3));
        s.select_range(2);
        assert_eq!(s.selection, vec![2, 3]);
        // Mods route clicks: ⌘ toggles, ⇧ toggles on the canvas, ranges in the list.
        s.click_item(0, rune::Mods::CMD, true);
        assert_eq!(s.selection, vec![2, 3, 0]);
        s.click_item(1, rune::Mods::SHIFT, false);
        assert_eq!(s.selection, vec![2, 3, 0, 1]);
        s.click_item(2, rune::Mods::default(), true);
        assert_eq!(s.selection, vec![2]);
        s.select_all();
        assert_eq!(s.selection.len(), 4);
        assert_eq!(s.primary(), Some(2), "⌘A keeps the primary");
        s.escape();
        assert!(s.selection.is_empty());
    }

    #[test]
    fn marquee_hits_intersecting_items_only() {
        let mut s = State::default();
        three(&mut s);
        assert_eq!(marquee_hits(&s.items, [0.0, 0.0, 45.0, 52.0]), vec![0, 1]);
        assert_eq!(
            marquee_hits(&s.items, [31.0, 0.0, 5.0, 100.0]),
            Vec::<usize>::new()
        );
        assert_eq!(marquee_hits(&s.items, [199.0, 29.0, 1.0, 1.0]), vec![2]);
        // The state drag: plain replaces, ⇧ adds to what was selected.
        s.select(Some(2));
        s.marquee_drag(rune::Phase::Down, [0.0, 0.0], [0.0, 0.0], false);
        s.marquee_drag(rune::Phase::Move, [0.0, 0.0], [25.0, 25.0], false);
        assert_eq!(s.selection, vec![0]);
        s.marquee_drag(rune::Phase::Up, [0.0, 0.0], [25.0, 25.0], false);
        s.marquee_drag(rune::Phase::Down, [60.0, 60.0], [60.0, 60.0], true);
        s.marquee_drag(rune::Phase::Move, [60.0, 60.0], [45.0, 45.0], true);
        assert_eq!(s.selection, vec![0, 1]);
    }

    #[test]
    fn align_to_the_selection_bounds() {
        let mut s = State::default();
        three(&mut s);
        s.select_all();
        s.align(Align::Left);
        assert!(s.items.iter().all(|i| i.x_mm == 10.0));
        s.align(Align::Right);
        // Bounds were 10..60 after the left align (widest is 50).
        assert_eq!(
            s.items.iter().map(|i| i.x_mm + i.w_mm).collect::<Vec<_>>(),
            vec![60.0; 3]
        );
        s.align(Align::HCenter);
        assert!(
            s.items
                .iter()
                .all(|i| (i.x_mm + i.w_mm / 2.0 - 35.0).abs() < 1e-3)
        );
        s.align(Align::Top);
        assert!(s.items.iter().all(|i| i.y_mm == 5.0));
        // One undo step per align.
        assert!(s.undo());
        assert_eq!(s.items[1].y_mm, 50.0);
        s.align(Align::VMiddle);
        assert!(
            s.items
                .iter()
                .all(|i| (i.y_mm + i.h_mm() / 2.0 - 32.5).abs() < 1e-3)
        );
        assert!(s.undo());
        s.align(Align::Bottom);
        assert!(
            s.items
                .iter()
                .all(|i| (i.y_mm + i.h_mm() - 60.0).abs() < 1e-3)
        );
    }

    #[test]
    fn align_to_the_media() {
        let mut s = State::default();
        three(&mut s);
        let roll = s.roll_mm;
        // One item: always the media.
        s.select(Some(1));
        s.align(Align::Right);
        assert!((s.items[1].x_mm - (roll - 30.0)).abs() < 1e-3);
        s.align(Align::HCenter);
        assert!((s.items[1].x_mm - (roll - 30.0) / 2.0).abs() < 1e-3);
        s.align(Align::Left);
        assert_eq!(s.items[1].x_mm, 0.0);
        // Several with "Align to: Media": each item to the media.
        s.select_all();
        s.align_media = true;
        s.align(Align::HCenter);
        for it in &s.items {
            assert!((it.x_mm - (roll - it.w_mm) / 2.0).abs() < 1e-3);
        }
        s.align(Align::Top);
        assert!(s.items.iter().all(|i| i.y_mm == 0.0));
    }

    #[test]
    fn centring_two_stacked_photos_centers_the_group_on_the_roll() {
        // The user's case: two 12.5 in photos stacked at x 0.
        let mut s = State::default();
        scenes::two_photos(&mut s);
        // 11.5 in wide: inside a stock printer's printable 12.02 in.
        for it in &mut s.items {
            it.w_mm = 11.5 * 25.4;
        }
        s.select_all();
        s.align(Align::HCenter);
        let want = (s.roll_mm - 11.5 * 25.4) / 2.0;
        for it in &s.items {
            assert!((it.x_mm - want).abs() < 1e-3, "{}", it.x_mm);
        }
        let ys: Vec<f32> = s.items.iter().map(|i| i.y_mm).collect();
        assert_eq!(ys[0], 0.0, "vertical layout kept");
        assert!(s.undo());
        assert!(s.items.iter().all(|i| i.x_mm == 0.0));
    }

    #[test]
    fn distribute_makes_equal_gaps() {
        let mut s = State::default();
        three(&mut s);
        s.select(Some(0));
        s.toggle_select(1);
        assert!(!s.can_distribute(), "needs three");
        s.distribute(true);
        assert_eq!(s.items[1].x_mm, 40.0);
        s.select_all();
        s.distribute(true);
        // 10..200 span, widths 100: gaps of 45.
        let xs: Vec<f32> = s.items.iter().map(|i| i.x_mm).collect();
        assert_eq!(xs, vec![10.0, 75.0, 150.0]);
        s.distribute(false);
        // Ordered by y: 5 (0), 20 (2), 50 (1); span 5..60, heights 30: gaps 12.5.
        let h = s.items[0].h_mm();
        assert!((h - 10.0).abs() < 1e-3);
        assert!((s.items[2].y_mm - 27.5).abs() < 1e-3);
        assert!((s.items[1].y_mm - 50.0).abs() < 1e-3);
        assert!(s.undo());
        assert_eq!(s.items[2].y_mm, 20.0);
    }

    #[test]
    fn delete_duplicate_and_nudge_act_on_the_whole_selection() {
        let mut s = State::default();
        three(&mut s);
        s.select(Some(0));
        s.toggle_select(1);
        // Duplicate: the pair is copied as a group beside itself.
        s.duplicate_selection();
        assert_eq!(s.items.len(), 5);
        assert_eq!(s.selection, vec![3, 4]);
        let gap = s.spacing_mm;
        // Bounds 10..70 → copies shifted by 60 + gap.
        assert!((s.items[3].x_mm - (10.0 + 60.0 + gap)).abs() < 1e-3);
        assert!((s.items[4].x_mm - (40.0 + 60.0 + gap)).abs() < 1e-3);
        assert_eq!(s.items[4].y_mm, 50.0);
        // Nudge moves both, stopping the group (not each item) at the edge.
        s.nudge(-1000.0, 0.0);
        assert!((s.items[3].x_mm - 0.0).abs() < 1e-3);
        assert!((s.items[4].x_mm - 30.0).abs() < 1e-3);
        // Delete both; one undo brings both back.
        s.remove_selection();
        assert_eq!(s.items.len(), 3);
        assert!(s.undo());
        assert_eq!(s.items.len(), 5);
        assert_eq!(s.selection, vec![3, 4]);
        // Group X field moves the group; W is read-only for groups.
        s.set_inch(false);
        s.commit_field(0, Some(100.0));
        assert!((s.items[3].x_mm - 100.0).abs() < 1e-3);
        assert!((s.items[4].x_mm - 130.0).abs() < 1e-3);
        let w = s.items[3].w_mm;
        s.commit_field(2, Some(5.0));
        assert_eq!(s.items[3].w_mm, w);
    }

    #[test]
    fn fit_shows_the_whole_sheet() {
        let mut s = State::default();
        scenes::two_photos(&mut s);
        s.set_media(|m| m.roll_length_mm = Some(40.0 * 25.4));
        s.view_size = [820.0, 700.0];
        s.zoom_fit();
        let r = s.ruler_w();
        let o = s.sheet_origin();
        // The whole film is fitted: the guard strip left of the sheet too.
        let g = s.film_guard_mm() * s.zoom;
        let o = [o[0] - g, o[1]];
        let (w, h) = (s.film_mm() * s.zoom, s.length_mm() * s.zoom);
        assert!(o[1] - r >= pan::FIT_MARGIN - 0.5);
        assert!(
            ((o[1] - r) - (700.0 - o[1] - h)).abs() < 0.5,
            "centered down"
        );
        assert!(
            ((o[0] - r) - (820.0 - o[0] - w)).abs() < 0.5,
            "centered across"
        );
        // Fit selection: the first photo fills the width.
        s.select(Some(0));
        s.zoom_fit_selection();
        let b = s.selection_bounds().unwrap();
        assert!((b[2] * s.zoom - (820.0 - r - 2.0 * pan::FIT_MARGIN)).abs() < 0.5);
    }

    fn photo(s: &mut State) {
        scenes::add_photo(s);
    }

    /// The canvas is the film: the printable width is the film less the
    /// film guard (the profile's 12.5 mm on both M1630s), and less what the
    /// carriage can't reach; align right ends at the printable edge, a move
    /// into a strip stops at the edge, and the print job's last drop is the
    /// printable width's last column.
    #[test]
    fn the_canvas_is_the_printable_part_of_the_film() {
        use opendtf_protocol::model::PrinterModel;
        for model in [PrinterModel::Pro, PrinterModel::Original] {
            let mut s = State::default();
            s.set_printer_model(model);
            assert_eq!(s.film_guard_mm(), 12.5, "{model:?}");
            assert_eq!(s.film_mm(), 330.2);
            assert_eq!(s.far_guard_mm(), 12.5, "{model:?}");
            let want = (330.2f32 - 12.5 - 12.5).min(s.printable_mm());
            assert!(
                (s.roll_mm - want).abs() < 1e-3,
                "{model:?}: {} vs {want}",
                s.roll_mm
            );
            assert!((s.out_of_reach_mm() - (330.2 - 25.0 - s.roll_mm)).abs() < 1e-3);
            photo(&mut s);
            s.select_all();
            s.align(Align::Right);
            let it = &s.items[0];
            assert!(
                (it.x_mm + it.w_mm - s.roll_mm).abs() < 0.01,
                "align right ends at the printable edge"
            );
            s.move_selection(500.0, 0.0);
            let it = &s.items[0];
            assert!(
                it.x_mm + it.w_mm <= s.roll_mm + 0.01,
                "a drop into the strip slides back"
            );
            s.align(Align::Left);
            assert_eq!(s.items[0].x_mm, 0.0, "align left starts at the print start");
        }
        // Without printer tools (design only) the canvas is the whole film.
        let mut s = State::default();
        s.prefs.prefs.printer_tools = false;
        s.refresh_roll();
        assert_eq!((s.film_guard_mm(), s.roll_mm), (0.0, 330.2));
    }

    /// Fit shows the whole film: the guard strip and an out-of-reach strip
    /// too (a 150 mm print start leaves film the carriage can't reach),
    /// with the canvas measured and before it is.
    #[test]
    fn fit_shows_both_film_strips() {
        for view in [[1200.0f32, 800.0], [0.0, 0.0]] {
            let mut s = State::default();
            photo(&mut s);
            s.set_print(|p| p.margin_mm = 150.0);
            assert!(s.out_of_reach_mm() > 5.0, "{}", s.out_of_reach_mm());
            s.view_size = view;
            s.zoom_fit();
            let o = s.sheet_origin();
            let z = s.zoom;
            let left = o[0] - s.film_guard_mm() * z;
            let right = o[0] + (s.roll_mm + s.out_of_reach_mm() + s.far_guard_mm()) * z;
            let w = if view[0] > 100.0 { view[0] } else { 820.0 };
            assert!(left >= s.ruler_w() - 0.5, "{view:?}: guard strip at {left}");
            assert!(
                right <= w + 0.5,
                "{view:?}: far strip ends at {right} of {w}"
            );
            assert!(
                ((left - s.ruler_w()) - (w - right)).abs() < 1.0,
                "{view:?}: centered: {left} {right}"
            );
        }
    }

    /// Zoom goes to 3200 %; past the display copy's resolution the Image
    /// view shows a crisp full-resolution crop of only the part on screen.
    #[test]
    fn high_zoom_shows_the_designs_own_pixels() {
        let mut s = State::default();
        let img = image::RgbaImage::from_fn(3200, 2000, |x, y| {
            image::Rgba([(x % 256) as u8, (y % 256) as u8, 90, 255])
        });
        s.items.push(Item::new("big.png", img, 120.0));
        s.items[0].x_mm = 10.0;
        s.items[0].y_mm = 10.0;
        s.items[0].process_now();
        s.original_view = true;
        s.view_size = [1200.0, 800.0];
        s.set_zoom_pct(Some(5000.0));
        assert!((s.zoom - ZOOM_MAX).abs() < 1e-4, "capped at 3200 %");
        assert!((ZOOM_MAX / ZOOM_100 - 32.0).abs() < 1e-4);
        let render = |s: State| {
            let mut rt =
                rune::Runtime::new(s, view::view, (1200.0, 800.0), rune::Env::new(true, 1.0));
            rt.frame(1.0 / 60.0);
            rt.elements()
                .into_iter()
                .any(|e| e.key.as_deref() == Some("hires-0"))
        };
        // At 100 % the display copy is enough.
        let mut a = State::default();
        a.items.push(s.items[0].clone());
        a.original_view = true;
        a.view_size = [1200.0, 800.0];
        a.set_zoom_pct(Some(100.0));
        assert!(!render(a), "no crop at 100 %");
        // At 1600 % over the design: a crop, bounded to what's on screen.
        s.set_zoom_pct(Some(1600.0));
        s.pan = crate::pan::center_on([40.0, 30.0], s.zoom, s.view_size, s.ruler_w());
        assert!(render(s), "a full-resolution crop at 1600 %");
    }

    /// Both film guards shade the canvas and bound the printable width;
    /// align right ends at the far guard's edge. Without a far guard (the
    /// owner's Pro: 0 mm) the canvas is 1.12.1's: film − home guard, no far
    /// strip.
    #[test]
    fn both_film_guards_shade_and_bound_the_printable_width() {
        let mut s = State::default();
        s.set_printer_model(opendtf_protocol::model::PrinterModel::Pro);
        photo(&mut s);
        s.items[0].w_mm = 100.0;
        let near = (330.2f32 - 25.0).min(s.printable_mm());
        assert!((s.roll_mm - near).abs() < 1e-3, "{}", s.roll_mm);
        s.select_all();
        s.align(Align::Right);
        assert!((s.items[0].x_mm + 100.0 - s.roll_mm).abs() < 0.01);
        let mut rt = rune::Runtime::new(s, view::view, (1440.0, 900.0), rune::Env::new(true, 1.0));
        rt.frame(1.0 / 60.0);
        let keys: Vec<String> = rt.elements().into_iter().filter_map(|e| e.key).collect();
        assert!(
            keys.iter().any(|k| k == "film-guard") && keys.iter().any(|k| k == "far-film-guard")
        );
        // No far guard: today's behavior.
        TEST_FAR_ADJUST.with(|c| c.set(-125));
        let mut s = State::default();
        s.set_printer_model(opendtf_protocol::model::PrinterModel::Pro);
        assert_eq!(s.far_guard_mm(), 0.0);
        let near = (330.2f32 - 12.5).min(s.printable_mm());
        assert!((s.roll_mm - near).abs() < 1e-3, "{}", s.roll_mm);
        let mut rt = rune::Runtime::new(s, view::view, (1440.0, 900.0), rune::Env::new(true, 1.0));
        rt.frame(1.0 / 60.0);
        let keys: Vec<String> = rt.elements().into_iter().filter_map(|e| e.key).collect();
        assert!(!keys.iter().any(|k| k == "far-film-guard"));
        TEST_FAR_ADJUST.with(|c| c.set(0));
    }

    /// A sheet made on the old 13 in canvas opens with every design where
    /// it was on the film (never moved); what now lies past the printable
    /// width is clipped when printed and Preflight names it.
    #[test]
    fn an_old_full_width_sheet_keeps_its_designs_and_warns() {
        let mut s = State::default();
        s.set_printer_model(opendtf_protocol::model::PrinterModel::Pro);
        photo(&mut s);
        let w = s.items[0].w_mm;
        let mut f = s.project_file(None, project::Embed::All).unwrap();
        f.items[0].x_mm = 330.2 - w;
        s.load_project(f, None);
        assert!((s.items[0].x_mm - (330.2 - w)).abs() < 1e-3, "not moved");
        let items = s.sheet_items();
        let prep =
            print::prepare_with(&items, s.roll_mm, false, 105.0, s.job_weave(), 13_900).unwrap();
        assert!(
            prep.plan
                .warnings
                .iter()
                .any(|m| m.contains("past the film edge")),
            "{:?}",
            prep.plan.warnings
        );
    }

    #[test]
    fn undo_and_redo_restore_moves_edits_and_deletes() {
        let mut s = State::default();
        photo(&mut s);
        let x0 = s.items[0].x_mm;
        s.nudge(10.0, 0.0);
        assert_eq!(s.items[0].x_mm, x0 + 10.0);
        assert!(s.undo());
        assert_eq!(s.items[0].x_mm, x0);
        assert!(s.redo());
        assert_eq!(s.items[0].x_mm, x0 + 10.0);
        // An edit, then delete; undo twice brings both back.
        s.edit(|e| e.invert = true);
        assert!(s.items[0].edits.invert);
        s.remove_selection();
        assert!(s.items.is_empty());
        assert!(s.undo());
        assert_eq!(s.items.len(), 1);
        assert!(s.items[0].edits.invert);
        assert!(s.undo());
        assert!(!s.items[0].edits.invert);
        // A new change clears redo.
        s.nudge(0.0, 1.0);
        assert!(!s.can_redo());
    }

    #[test]
    fn a_slider_drag_is_one_undo_step() {
        let mut s = State::default();
        photo(&mut s);
        for v in [10.0, 20.0, 30.0] {
            s.edit_live(false, |e| e.adjust.contrast = v);
        }
        s.edit_live(true, |e| e.adjust.contrast = 40.0);
        assert_eq!(s.items[0].edits.adjust.contrast, 40.0);
        assert!(s.undo());
        assert_eq!(s.items[0].edits.adjust.contrast, 0.0);
        assert!(!s.can_undo());
    }

    #[test]
    fn prints_use_the_edits() {
        let mut s = State::default();
        photo(&mut s);
        s.edit(|e| {
            e.rotate_cw();
            e.crop_within([0.0, 0.0, 0.5, 0.5]);
        });
        // Not processed yet: the print job finishes it on the worker.
        let jobs = s.sheet_jobs();
        let (_, pending) = &jobs[0];
        let (src, e, h) = pending.clone().expect("stale item carries its edits");
        let out = process(src, e, h).out;
        assert_eq!(
            out.dimensions(),
            (400, 600),
            "rotated 800×1200, then quarter"
        );
        // Processed: the working image itself is the edited one.
        s.items[0].process_now();
        assert!(!s.items[0].stale());
        assert_eq!(s.sheet_items()[0].image.dimensions(), (400, 600));
    }

    #[test]
    fn rotate_keeps_scale_and_crop_keeps_position() {
        let mut s = State::default();
        photo(&mut s);
        let (w, h) = (s.items[0].w_mm, s.items[0].h_mm());
        s.rotate_selected();
        s.items[0].process_now();
        assert!((s.items[0].w_mm - h).abs() < 0.5);
        assert!((s.items[0].h_mm() - w).abs() < 0.5);
        let (x, y) = (s.items[0].x_mm, s.items[0].y_mm);
        s.crop = [0.5, 0.5, 0.5, 0.5];
        let (w, h) = (s.items[0].w_mm, s.items[0].h_mm());
        s.apply_crop();
        s.items[0].process_now();
        assert!((s.items[0].x_mm - (x + w / 2.0)).abs() < 0.01);
        assert!((s.items[0].y_mm - (y + h / 2.0)).abs() < 0.01);
        assert!((s.items[0].h_mm() - h / 2.0).abs() < 0.5);
        s.clear_crop();
        s.items[0].process_now();
        assert!((s.items[0].x_mm - x).abs() < 0.5);
        assert!((s.items[0].w_mm - w).abs() < 0.5);
    }

    /// Wait (briefly) for background jobs, polling like the window does.
    fn settle_jobs(s: &mut State, until: impl Fn(&State) -> bool) {
        let t = Instant::now();
        while !until(s) && t.elapsed() < Duration::from_secs(20) {
            s.poll_jobs();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(until(s), "background work didn't finish");
    }

    /// The owner's 2026-12-27 case: one PNG with soft edges placed twice
    /// (Duplicate). Remove ghost pixels clears both copies (it used to fix
    /// the first one only and keep "Applying edits…" forever), and undo
    /// brings both back.
    #[test]
    fn remove_ghost_pixels_clears_every_duplicate() {
        let mut s = State::default();
        let img =
            image::RgbaImage::from_fn(120, 80, |x, _| image::Rgba([200, 40, 30, (x * 2) as u8]));
        s.items.push(Item::new("soft.png", img, 40.0));
        s.select(Some(0));
        s.duplicate_selection();
        assert_eq!(s.items.len(), 2);
        assert!(
            Arc::ptr_eq(&s.items[0].source, &s.items[1].source),
            "a duplicate shares its source"
        );
        let ghosts = |s: &State| s.items.iter().map(|i| i.semi_px).collect::<Vec<_>>();
        assert!(ghosts(&s).iter().all(|&g| g > 0), "{:?}", ghosts(&s));
        s.make_edges_solid();
        settle_jobs(&mut s, |s| {
            !s.processing && s.items.iter().all(|i| !i.stale())
        });
        assert_eq!(ghosts(&s), [0, 0], "both copies cleared");
        assert!(s.undo());
        settle_jobs(&mut s, |s| {
            !s.processing && s.items.iter().all(|i| !i.stale())
        });
        assert!(
            ghosts(&s).iter().all(|&g| g > 0),
            "undo brings both back: {:?}",
            ghosts(&s)
        );
    }

    /// The photo at roughly the user's size (12.6 × 7.1 in at 305 dpi).
    fn big_photo(s: &mut State) {
        let mut it = Item::new("big", scenes::night_photo(3850, 2160), 320.0);
        it.x_mm = 5.0;
        it.y_mm = 5.0;
        s.items.push(it);
        s.select(Some(0));
    }

    #[test]
    fn dragging_updates_the_proxy_without_waiting_for_full_resolution() {
        let mut s = State::default();
        big_photo(&mut s);
        s.set_tool(Tool::Adjust);
        assert!(s.shows_image(), "editing shows the edited image");
        let mean = |p: &Pixels| {
            let v = p.rgba();
            v.iter().map(|&b| b as f64).sum::<f64>() / v.len().max(1) as f64
        };
        let before = mean(&s.items[0].art);
        s.edit_live(false, |e| e.adjust.exposure = 1.45);
        // Mid-drag: no full-resolution job has started.
        assert!(!s.processing, "full resolution waits for the release");
        assert!(s.items[0].stale());
        settle_jobs(&mut s, |s| !s.items[0].live_stale());
        // The proxy landed while the working image is still the old one.
        assert!(s.items[0].stale(), "full resolution still pending");
        assert!(Arc::ptr_eq(&s.items[0].image, &s.items[0].source));
        let after = mean(&s.items[0].art);
        assert!(
            after > before + 10.0,
            "+1.45 EV brightened the canvas: {before:.1} → {after:.1}"
        );
        let ms = s.live_ms.expect("timed");
        eprintln!("proxy update: {ms:.1} ms");
        // More steps coalesce: the newest edits always end up on screen.
        for v in [1.5, 1.6, 1.7, 1.8] {
            s.edit_live(false, |e| e.adjust.exposure = v);
        }
        settle_jobs(&mut s, |s| !s.items[0].live_stale());
        assert_eq!(s.items[0].live_made.0.adjust.exposure, 1.8);
        // Release: the full-resolution image is made (and then its preview).
        s.edit_live(true, |e| e.adjust.exposure = 1.45);
        assert!(s.processing);
        settle_jobs(&mut s, |s| !s.items[0].stale() && !s.items[0].live_stale());
        assert_eq!(s.items[0].image.dimensions(), (3850, 2160));
        assert!(s.can_undo());
    }

    #[test]
    fn a_pause_mid_drag_makes_the_full_resolution_image() {
        let mut s = State::default();
        photo(&mut s);
        s.edit_live(false, |e| e.adjust.contrast = 30.0);
        assert!(!s.processing);
        // The settle timer fires after the pause and starts full resolution.
        settle_jobs(&mut s, |s| !s.items[0].stale());
        assert_eq!(s.items[0].made.0.adjust.contrast, 30.0);
    }

    #[test]
    fn print_uses_full_resolution_edits_after_a_live_drag() {
        let mut s = State::default();
        photo(&mut s);
        s.edit_live(false, |e| e.adjust.exposure = 1.45);
        settle_jobs(&mut s, |s| !s.items[0].live_stale());
        // Only the proxy is made: the print job must still apply the edits
        // to the full-resolution source, not use the proxy.
        let jobs = s.sheet_jobs();
        let (item, pending) = &jobs[0];
        if let Some((src, e, h)) = pending.clone() {
            assert_eq!(e.adjust.exposure, 1.45);
            let out = process(src, e, h).out;
            assert_eq!(out.dimensions(), (1200, 800));
            let want = edit::apply(&s.items[0].source, &s.items[0].edits);
            assert!(*out == want);
        } else {
            // The pause already made it: then the working image is full res.
            assert_eq!(item.image.dimensions(), (1200, 800));
            assert!(!s.items[0].stale());
        }
        assert!(s.items[0].proxy.width() < 1200 * 2);
    }

    /// The physical crop box proportions (width / height) of item 0.
    fn crop_shape(s: &State) -> f32 {
        let [_, _, w, h] = s.crop;
        (w * s.items[0].w_mm) / (h * s.items[0].h_mm())
    }

    #[test]
    fn options_bar_crop_presets_original_swap_and_typed_ratio() {
        let mut s = State::default();
        photo(&mut s); // 3:2 landscape
        s.set_tool(Tool::Crop);
        // Presets from the bar's menu: Free, Original, 1:1, 4:3, 3:2, 16:9.
        assert_eq!(
            view_options::crop_menu(),
            ["Free", "Original", "1:1", "4:3", "3:2", "16:9"]
        );
        view_options::apply_crop_menu(&mut s, 3); // 4:3
        assert!((crop_shape(&s) - 4.0 / 3.0).abs() < 0.01);
        assert_eq!(view_options::crop_choice_label(&s), "4:3");
        assert_eq!(s.crop_ratio_fields[0].value(), Some(4.0));
        // ⇄ turns it into 3:4.
        s.swap_crop_ratio();
        assert!((crop_shape(&s) - 3.0 / 4.0).abs() < 0.01);
        assert_eq!(view_options::crop_choice_label(&s), "3:4");
        // Original: the artwork's own proportions (the whole image).
        view_options::apply_crop_menu(&mut s, 1);
        assert_eq!(view_options::crop_choice_label(&s), "Original");
        assert!((crop_shape(&s) - s.items[0].w_mm / s.items[0].h_mm()).abs() < 0.01);
        // A typed ratio: W 5, then H 1.
        s.commit_crop_ratio(0, Some(5.0));
        s.commit_crop_ratio(1, Some(1.0));
        assert!((crop_shape(&s) - 5.0).abs() < 0.02);
        assert_eq!(view_options::crop_choice_label(&s), "5:1");
        // Free clears the ratio fields; a free box swaps its own shape.
        view_options::apply_crop_menu(&mut s, 0);
        assert_eq!(s.crop_ratio_fields[0].value(), None);
        let before = crop_shape(&s);
        s.swap_crop_ratio();
        assert!((crop_shape(&s) - 1.0 / before).abs() < 0.02);
        assert_eq!(view_edit::swap_ratio([16.0, 9.0]), [9.0, 16.0]);
        assert_eq!(view_edit::preset_ratio("16:9"), Some([16.0, 9.0]));
        assert_eq!(view_edit::preset_ratio("Free"), None);
    }

    #[test]
    fn only_ink_on_ink_counts_as_overlap() {
        // 100 × 100 px art, 10 mm wide: opaque only in its left half.
        let half = RgbaImage::from_fn(100, 100, |x, _| {
            image::Rgba([200, 30, 30, if x < 50 { 255 } else { 0 }])
        });
        let mut a = Item::new("a", half.clone(), 10.0);
        let mut b = Item::new("b", half, 10.0);
        (a.x_mm, a.y_mm, b.y_mm) = (0.0, 0.0, 0.0);
        // b's box starts at 6 mm: it covers a's transparent right half only.
        b.x_mm = 6.0;
        assert!(!ink_overlap(&a, &b), "transparent margin over a's box");
        // At 3 mm, b's ink (3..8 mm) lands on a's ink (0..5 mm).
        b.x_mm = 3.0;
        assert!(ink_overlap(&a, &b));
        // Apart: no overlap.
        b.x_mm = 20.0;
        assert!(!ink_overlap(&a, &b));
        let s = State {
            items: vec![a, {
                let mut c = b.clone();
                c.x_mm = 3.0;
                c
            }],
            ..State::default()
        };
        assert_eq!(s.ink_overlaps(), vec![(0, 1)]);
        assert!(s.preflight_checks().iter().any(|(ok, m, f)| !ok
            && m.ends_with(INK_OVERLAP_TAIL)
            && *f == Some(PreflightFix::SelectOverlapping)));
    }

    #[test]
    fn a_turned_item_is_checked_in_its_turned_orientation() {
        // 200 × 100 px, 20 mm wide: ink only in the left quarter (an L-free
        // bar), soft-edged (an alpha ramp) like lifted cut-outs.
        let art = RgbaImage::from_fn(200, 100, |x, _| {
            let a = if x < 50 {
                255
            } else if x < 60 {
                (255 - (x - 50) * 25) as u8
            } else {
                0
            };
            image::Rgba([30, 120, 200, a])
        });
        let mut a = Item::new("a", art, 20.0);
        // A quarter turn clockwise: 10 mm wide, 20 mm tall, the ink now in
        // the TOP quarter (y 0..5 mm).
        a.turn(1);
        a.process_now();
        assert!(!a.stale());
        (a.x_mm, a.y_mm) = (0.0, 0.0);
        assert!((a.w_mm - 10.0).abs() < 0.01 && (a.h_mm() - 20.0).abs() < 0.01);
        let solid = RgbaImage::from_pixel(40, 40, image::Rgba([0, 0, 0, 255]));
        let mut b = Item::new("b", solid, 4.0);
        b.process_now();
        // b in a's bottom part (y 12..16 mm): transparent there once turned.
        // (Sampling the unturned source, as before, read the left-quarter
        // ink across a's whole height and called this an overlap.)
        (b.x_mm, b.y_mm) = (1.0, 12.0);
        assert!(!ink_overlap(&a, &b), "a's turned ink is at the top");
        // b on a's top quarter: a real overlap.
        b.y_mm = 1.0;
        assert!(ink_overlap(&a, &b));
    }

    #[test]
    fn a_shape_nest_of_soft_edged_turned_art_has_no_ink_overlap() {
        // Irregular, soft-edged art (a ring segment and a wedge) that the
        // nester turns to pack: Preflight must not flag its own layout.
        let ring = RgbaImage::from_fn(240, 120, |x, y| {
            let (dx, dy) = (x as f32 - 120.0, y as f32 - 120.0);
            let r = (dx * dx + dy * dy).sqrt();
            let d = (r - 95.0).abs();
            let a = if d < 18.0 {
                255.0
            } else {
                (255.0 - (d - 18.0) * 40.0).max(0.0)
            };
            image::Rgba([220, 60, 60, a as u8])
        });
        let wedge = RgbaImage::from_fn(160, 220, |x, y| {
            let edge = x as f32 - y as f32 * 0.6;
            let a = if edge < 0.0 {
                255.0
            } else {
                (255.0 - edge * 30.0).max(0.0)
            };
            image::Rgba([60, 160, 90, a as u8])
        });
        let mut s = State::default();
        for i in 0..8 {
            let (img, w) = if i % 2 == 0 {
                (ring.clone(), 70.0)
            } else {
                (wedge.clone(), 45.0)
            };
            s.items.push(Item::new(format!("art-{i}"), img, w));
        }
        s.gang.mode = gang::Mode::Shapes;
        s.gang.turns = gang::Turns::Any;
        s.nest_now();
        scenes::render_all_now(&mut s);
        assert!(
            s.items.iter().any(|it| it.edits.quarter_turns % 4 != 0),
            "the nest turned some art"
        );
        assert_eq!(s.ink_overlaps(), Vec::<(usize, usize)>::new());
    }

    #[test]
    fn options_bar_shows_each_tools_controls() {
        use view_options::{BarKind, bar_kind};
        assert_eq!(bar_kind(Tool::Select), BarKind::Select);
        assert_eq!(bar_kind(Tool::Pan), BarKind::Select);
        assert_eq!(bar_kind(Tool::Text), BarKind::Text);
        assert_eq!(bar_kind(Tool::Crop), BarKind::Crop);
        for t in [Tool::Adjust, Tool::Halftone, Tool::Wand] {
            assert_eq!(bar_kind(t), BarKind::Edit);
        }
    }

    #[test]
    fn options_bar_text_size_align_and_outline_are_live() {
        let mut s = State::default();
        s.set_text_size(48.0);
        assert_eq!(s.text.size_pt, 48.0);
        assert_eq!(s.bar_text_size.value(), Some(48.0));
        s.set_text_align(textart::TextAlign::Right);
        assert_eq!(s.text.align, textart::TextAlign::Right);
        s.set_text_stroke(3.0);
        assert_eq!(s.bar_stroke.value(), Some(3.0));
        s.set_text_stroke(99.0);
        assert_eq!(s.text.stroke_pt, 12.0, "capped like the panel's slider");
        // Old projects (no alignment saved) keep their centered lines.
        let old: textart::TextSpec = serde_json::from_str(r#"{"text":"A"}"#).unwrap();
        assert_eq!(old.align, textart::TextAlign::Center);
    }

    #[test]
    fn reset_and_crop_aspect() {
        let mut s = State::default();
        photo(&mut s);
        s.set_tool(Tool::Adjust);
        assert!(!s.can_reset_tool());
        s.edit(|e| e.adjust.saturation = 40.0);
        assert!(s.can_reset_tool());
        s.reset_tool();
        assert!(s.items[0].edits.adjust.is_identity());
        s.set_tool(Tool::Crop);
        s.set_crop_aspect(1); // 1:1 on a 3:2 photo
        let [_, _, w, h] = s.crop;
        let (iw, ih) = (s.items[0].w_mm, s.items[0].h_mm());
        assert!(((w * iw) / (h * ih) - 1.0).abs() < 0.01);
        assert!((h - 1.0).abs() < 1e-4);
        // Dragging a corner keeps the shape.
        let r = s.crop_ratio().unwrap();
        let c = fit_aspect([0.1, 0.1, 0.5, 0.3], 4, r);
        assert!(((c[2] * iw) / (c[3] * ih) - 1.0).abs() < 0.01, "{c:?}");
        assert_eq!([c[0], c[1]], [0.1, 0.1]);
        // Esc leaves the tool.
        s.crop = FULL;
        s.escape();
        assert_eq!(s.tool, Tool::Select);
        // Back to the select tool: the canvas follows the preview mode.
        assert!(s.shows_image(), "Image is the default mode");
        s.set_preview(1);
        assert!(!s.shows_image());
    }

    #[test]
    #[ignore]
    fn bench_slider_step() {
        // cargo test -p opendtf-app --release bench_slider_step -- --ignored --nocapture
        let src = Arc::new(scenes::night_photo(3850, 2160));
        let mut e = Edits::default();
        e.adjust.exposure = 1.45;
        let t = Instant::now();
        let p = process(src.clone(), e, None);
        eprintln!("full-res apply: {:?}", t.elapsed());
        let t = Instant::now();
        let r = render::render(
            &p.out,
            Settings {
                width_mm: 320.0,
                ..Default::default()
            },
        );
        eprintln!("print preview render: {:?} ok={}", t.elapsed(), r.is_ok());
        let it = Item::new("big", (*src).clone(), 320.0);
        for (name, e) in [
            ("exposure", e),
            (
                "exposure+color",
                Edits {
                    adjust: edit::Adjust {
                        saturation: 30.0,
                        hue: 10.0,
                        vibrance: 20.0,
                        ..e.adjust
                    },
                    ..e
                },
            ),
            (
                "exposure+sharpen",
                Edits {
                    adjust: edit::Adjust {
                        sharpen: 80.0,
                        ..e.adjust
                    },
                    ..e
                },
            ),
        ] {
            let mut best = f32::MAX;
            for _ in 0..5 {
                let d = live_process(LiveJob {
                    index: 0,
                    source: it.source.clone(),
                    proxy: it.proxy.clone(),
                    scale: it.proxy_scale(),
                    edits: e,
                    halftone: None,
                    seq: 1,
                });
                best = best.min(d.ms);
            }
            eprintln!(
                "proxy {name} ({}x{}): {best:.1} ms",
                it.proxy.width(),
                it.proxy.height()
            );
        }
    }

    #[test]
    fn select_all_delete_and_restack() {
        let mut s = State::default();
        photo(&mut s);
        photo(&mut s);
        photo(&mut s);
        s.items[0].name = "a".into();
        s.items[2].name = "c".into();
        s.select(Some(0));
        assert!(s.restack(1));
        assert_eq!(s.items[1].name, "a");
        assert_eq!(s.selection, vec![1]);
        s.select_all();
        s.duplicate_selection();
        assert_eq!(s.items.len(), 6);
        s.select_all();
        s.remove_selection();
        assert!(s.items.is_empty());
        assert!(s.undo());
        assert_eq!(s.items.len(), 6);
    }

    #[test]
    fn rolls_have_no_length_cap_and_sheets_are_fixed() {
        let mut s = State::default();
        photo(&mut s);
        s.items[0].y_mm = 9000.0;
        assert!(s.length_mm() > 9000.0, "a 9 m roll is fine");
        s.set_media(|m| m.roll_length_mm = Some(2000.0));
        assert_eq!(s.length_mm(), 2000.0);
        s.set_media(|m| {
            m.kind = MediaKind::Sheet;
            m.sheet_preset = 0;
        });
        // The canvas's printable width: the sheet less the film guard.
        assert_eq!(s.film_mm(), 210.0);
        assert_eq!(s.roll_mm, 210.0 - s.film_guard_mm() - s.far_guard_mm());
        assert_eq!(s.length_mm(), 297.0);
        assert!(s.items[0].x_mm + s.items[0].w_mm <= s.roll_mm + 1e-3);
        s.request_print();
        assert!(
            matches!(s.print_flow, PrintFlow::Refused(_)),
            "past the sheet end"
        );
    }

    #[test]
    fn delete_key_removes_the_selection_but_not_while_typing() {
        use rune::{Key, KeyEvent};
        let key = |k| KeyEvent {
            key: k,
            mods: Default::default(),
        };
        let mut s = State::default();
        photo(&mut s);
        photo(&mut s);
        s.select(Some(0));
        // Typing in a field (e.g. W): Backspace edits the text, not the sheet.
        assert!(!keys::may_run(&s, true));
        // A modifier chord is left for menus/shortcuts.
        let mut cmd = key(Key::Backspace);
        cmd.mods.cmd = true;
        assert_eq!(keys::action(&cmd), None);
        assert_eq!(
            keys::action(&key(Key::Backspace)),
            Some(keys::Action::Delete)
        );
        assert_eq!(keys::action(&key(Key::Delete)), Some(keys::Action::Delete));
        s.remove_selection();
        assert_eq!(s.items.len(), 1);
    }

    #[test]
    fn a_hold_pressed_during_a_clicks_step_waits_for_it_instead_of_being_refused() {
        let mut s = State {
            print_flow: PrintFlow::Manual {
                op: print::ManualOp::Jog(20.0),
                progress: Default::default(),
            },
            ..State::default()
        };
        s.begin_hold(print::HoldMove::CarriageAway);
        assert!(s.hold_queued, "queued behind the step");
        assert!(s.hold.is_some() && s.message.is_none());
        // Released before the step finished: nothing starts.
        s.end_hold();
        assert!(!s.hold_queued && s.hold.is_none());
        // Anything else busy (maintenance): refused as before.
        s.print_flow = PrintFlow::Manual {
            op: print::ManualOp::HomeAndCap,
            progress: Default::default(),
        };
        s.begin_hold(print::HoldMove::CarriageAway);
        assert!(!s.hold_queued && s.hold.is_none() && s.message.is_some());
    }

    #[test]
    fn a_hold_needs_a_ready_printer_and_ending_it_releases_the_worker() {
        let mut s = State::default();
        // No printer: refused, nothing held.
        s.begin_hold(print::HoldMove::CarriageAway);
        assert!(s.hold.is_none());
        assert!(s.message.is_some());
        // A hold in flight: ending it releases the worker's signal at once.
        let signal = std::sync::Arc::new(print::HoldSignal::default());
        s.hold = Some((print::HoldMove::FilmForward, signal.clone()));
        s.end_hold();
        assert!(s.hold.is_none() && signal.released() && !signal.keep());
        // Ending twice is harmless.
        s.end_hold();
    }
}

#[cfg(test)]
mod garment_tests {
    use super::*;
    use std::time::Instant;

    /// One red square item with its preview rendered.
    fn red_sheet() -> State {
        let img = RgbaImage::from_fn(60, 60, |x, y| {
            if (10..50).contains(&x) && (10..50).contains(&y) {
                image::Rgba([220, 30, 30, 255])
            } else {
                image::Rgba([0, 0, 0, 0])
            }
        });
        let mut s = State::default();
        s.push_item(Item::new("red", img, 40.0));
        scenes::render_all_now(&mut s);
        s
    }

    /// Poll background work until `done` or a few seconds pass.
    fn wait(s: &mut State, done: impl Fn(&State) -> bool) {
        let t = Instant::now();
        while !done(s) {
            assert!(t.elapsed() < Duration::from_secs(10), "timed out");
            s.poll_jobs();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn proof_colors(s: &State) -> Vec<([u8; 3], bool)> {
        let p = s.items[0].preview.as_ref().unwrap();
        p.proofs.iter().map(|g| (g.garment, g.fresh)).collect()
    }

    const RED: [u8; 3] = [200, 20, 30];
    const BLUE: [u8; 3] = [20, 40, 160];

    #[test]
    fn a_quick_run_through_garments_only_proofs_the_last() {
        let mut s = red_sheet();
        s.set_garment(Some(RED));
        s.set_garment(Some(BLUE));
        // Nothing yet: the change is still settling.
        assert!(proof_colors(&s).is_empty());
        wait(&mut s, |s| !proof_colors(s).is_empty());
        assert_eq!(proof_colors(&s), [(BLUE, true)]);
        // Settled: no red proof follows.
        std::thread::sleep(PROOF_DEBOUNCE * 2);
        s.poll_jobs();
        assert_eq!(proof_colors(&s), [(BLUE, true)]);
    }

    #[test]
    fn back_to_film_cancels_a_waiting_proof() {
        let mut s = red_sheet();
        s.set_garment(Some(RED));
        s.set_garment(None);
        std::thread::sleep(PROOF_DEBOUNCE * 2);
        s.poll_jobs();
        assert!(proof_colors(&s).is_empty());
        let p = s.items[0].preview.as_ref().unwrap();
        assert!(std::ptr::eq(p.garment_px(None), &p.garment));
    }

    #[test]
    fn proofs_are_cached_by_color_and_kept_until_a_new_one_is_ready() {
        let mut s = red_sheet();
        s.set_garment(Some(RED));
        s.proofs_now();
        s.set_garment(Some(BLUE));
        // Blue is on its way: the red proof shows meanwhile.
        {
            let p = s.items[0].preview.as_ref().unwrap();
            assert!(std::ptr::eq(p.garment_px(Some(BLUE)), &p.proofs[0].px));
            assert_eq!(p.proofs[0].garment, RED);
        }
        s.proofs_now();
        assert_eq!(proof_colors(&s), [(BLUE, true), (RED, true)]);
        // Back to red: cached, nothing to make.
        s.set_garment(Some(RED));
        assert!(!s.items[0].preview.as_ref().unwrap().wants_proof(RED));
        // A re-render keeps the old proofs (stale) until fresh ones arrive.
        s.queue.push_back(0);
        s.pump();
        wait(&mut s, |s| !s.rendering());
        assert_eq!(proof_colors(&s), [(BLUE, false), (RED, false)]);
        let p = s.items[0].preview.as_ref().unwrap();
        assert!(std::ptr::eq(p.garment_px(Some(RED)), &p.proofs[1].px));
        wait(&mut s, |s| proof_colors(s).contains(&(RED, true)));
    }

    #[test]
    fn the_proof_shows_the_garment_where_white_is_thin() {
        // Cells: full white, half white, no ink. No profile.
        let c = render::ProofCells {
            w: 3,
            h: 1,
            cells: vec![
                [0.0, 0.0, 0.0, 0.0, 1.0],
                [0.0, 0.0, 0.0, 0.0, 0.5],
                [0.0; 5],
            ],
            proof: None,
        };
        let on = render::composite(&c, Some(BLUE));
        // Drawn over the garment-filled sheet the way the canvas does.
        let over = |i: usize| -> [f32; 3] {
            let a = on.data[i * 4 + 3] as f32 / 255.0;
            std::array::from_fn(|ch| on.data[i * 4 + ch] as f32 * a + BLUE[ch] as f32 * (1.0 - a))
        };
        let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 2.0);
        assert!(near(over(0), [255.0; 3]), "solid white: {:?}", over(0));
        // Half white: halfway between the shirt and white.
        let half = BLUE.map(|v| (v as f32 + 255.0) / 2.0);
        assert!(near(over(1), half), "{:?} vs {half:?}", over(1));
        assert_eq!(on.data[11], 0, "no ink: the shirt shows");
        // The film look is unchanged.
        let film = render::composite(&c, None);
        assert_eq!(film.data[3], 255);
        assert_eq!(film.data[11], 0);
    }

    #[test]
    fn a_rendered_proof_keeps_the_art_color_on_the_garment() {
        let mut s = red_sheet();
        s.set_garment(Some(BLUE));
        s.proofs_now();
        let p = s.items[0].preview.as_ref().unwrap();
        let on = render::composite(&p.cells, Some(BLUE));
        let film = render::composite(&p.cells, None);
        let (w, h) = (p.cells.w as usize, p.cells.h as usize);
        let mid = (h / 2 * w + w / 2) * 4;
        // Solid art over a full white base: the same color on any shirt.
        assert_eq!(&on.data[mid..mid + 4], &film.data[mid..mid + 4]);
        assert!(on.data[mid] > 200 && on.data[mid + 1] < 60);
        assert_eq!(on.data[3], 0, "outside the art: the shirt shows");
    }

    fn halftoned() -> State {
        let mut s = red_sheet();
        s.select(Some(0));
        s.set_halftone(true);
        s
    }

    fn from_light(s: &State) -> bool {
        s.items[0].halftone.unwrap().from_light
    }

    #[test]
    fn dots_from_follows_the_shirt_until_set_by_hand() {
        let mut s = halftoned();
        assert!(!from_light(&s), "no shirt known: unchanged");
        assert!(!s.dots_auto());
        s.set_garment(Some([20, 20, 24]));
        assert!(from_light(&s), "dark shirt: dots from the light areas");
        assert!(s.dots_auto());
        s.set_garment(Some([240, 240, 235]));
        assert!(!from_light(&s), "light shirt: dots from the dark areas");
        s.set_garment(Some(RED));
        assert!(from_light(&s), "red is a dark shirt (L* < 50)");
        // By hand: pinned, and it stays put.
        s.set_dots_from(false);
        assert!(s.items[0].dots_pinned);
        assert!(!s.dots_auto());
        s.set_garment(Some([10, 10, 10]));
        assert!(!from_light(&s));
        // A new halftone follows the shirt again.
        s.set_halftone(false);
        s.set_halftone(true);
        assert!(!s.items[0].dots_pinned);
        assert!(from_light(&s));
    }

    #[test]
    fn the_knockout_shirt_wins_over_the_preview_garment() {
        let mut s = halftoned();
        s.set_garment(Some([250, 250, 250]));
        assert!(!from_light(&s));
        s.set_knockout(Some([15, 15, 20]));
        assert!(from_light(&s), "knocked out for a black shirt");
    }

    #[test]
    fn dark_shirts_are_below_l_star_50() {
        assert!(dark_shirt([0, 0, 0]));
        assert!(dark_shirt([30, 40, 90])); // navy
        assert!(dark_shirt([118, 118, 118])); // L* ≈ 49.7
        assert!(!dark_shirt([120, 120, 120])); // L* ≈ 50.4
        assert!(!dark_shirt([255, 255, 255]));
    }
}

/// The Windows driver switch through the app (Settings › General › Printer tools'
/// "Install driver…" and "Close Colorbox and install driver…", Settings ›
/// M1630's "Use with OpenDTF" and its Colorbox button all land here),
/// with a fake switch: never PowerShell, UAC or a printer.
#[cfg(test)]
mod driver_switch_tests {
    use super::*;
    use crate::driver::{self, Colorbox, DriverKind, Fake, Target};

    fn app(fake: &Fake) -> State {
        let s = State {
            driver_fake: Some(fake.clone()),
            ..State::default()
        };
        // Nothing left over from an earlier test.
        driver::take_finished();
        driver::take_staged_change();
        s
    }

    /// Wait for the switch thread, then let the app pick up the result.
    fn settle(s: &mut State) {
        for _ in 0..400 {
            if driver::idle() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(driver::idle(), "the switch finished");
        s.poll_driver();
    }

    fn without_logs(f: &Fake) -> Vec<String> {
        f.calls()
            .into_iter()
            .filter(|c| !c.starts_with("log "))
            .collect()
    }

    #[test]
    fn colorbox_running_blocks_the_switch_before_windows_is_asked() {
        let _g = driver::test_lock();
        let fake = Fake {
            colorbox_open: true,
            closes: true,
            code: Some(0),
            ..Fake::default()
        };
        let mut s = app(&fake);
        // "Install driver…" (Printer tools) and "Use with OpenDTF"
        // (Connection) both call this.
        s.switch_driver(Target::OpenDtf);
        settle(&mut s);
        assert_eq!(without_logs(&fake), ["check"], "no close, no UAC");
        assert!(!fake.asked_windows());
        assert_eq!(s.message.as_deref(), Some(driver::COLORBOX_OPEN_NOTE));
        let d = driver::peek();
        assert_eq!(d.colorbox, Some(Colorbox::Open));
        assert_eq!(
            driver::colorbox_prompt(&d).map(|p| p.0),
            Some("Colorbox is open and holding the printer.")
        );
        assert!(!s.device.lock().unwrap().hands_off, "the printer is back");
        assert!(
            fake.calls().iter().any(|c| c.starts_with("log driver:")),
            "logged"
        );
    }

    #[test]
    fn colorbox_is_closed_only_after_the_confirmation() {
        let _g = driver::test_lock();
        let fake = Fake {
            colorbox_open: true,
            closes: true,
            code: Some(0),
            after: Some(DriverKind::NotPlugged),
            ..Fake::default()
        };
        let mut s = app(&fake);
        // The button only asks.
        s.ask_close_colorbox();
        assert!(s.driver_close_confirm && s.modal_open());
        assert!(fake.calls().is_empty(), "nothing closed yet");
        // Cancel: nothing happens.
        s.dismiss_close_colorbox();
        assert!(!s.driver_close_confirm);
        assert!(driver::idle());
        assert!(fake.calls().is_empty(), "cancel does nothing");
        // Confirmed: close, then the switch (Windows asks), then the query.
        s.ask_close_colorbox();
        s.confirm_close_colorbox();
        assert!(!s.driver_close_confirm);
        settle(&mut s);
        assert_eq!(without_logs(&fake), ["close", "run OpenDtf", "query"]);
        assert!(
            s.message
                .as_deref()
                .is_some_and(|m| m.contains("connects by itself"))
        );
        // Staged: remembered, and the row stops offering the install.
        assert!(s.prefs.prefs.driver_staged);
        let row = driver::tools_row(&driver::peek()).unwrap();
        assert_eq!(row.title, "Windows: the printer driver is installed.");
        assert_eq!(row.action, driver::RowAction::None);
        driver::set_staged(false);
    }

    #[test]
    fn colorbox_that_wont_close_never_reaches_windows() {
        let _g = driver::test_lock();
        let fake = Fake {
            colorbox_open: true,
            closes: false,
            code: Some(0),
            ..Fake::default()
        };
        let mut s = app(&fake);
        s.ask_close_colorbox();
        s.confirm_close_colorbox();
        settle(&mut s);
        assert_eq!(without_logs(&fake), ["close"]);
        assert!(!fake.asked_windows(), "never UAC");
        assert_eq!(
            s.message.as_deref(),
            Some(driver::COLORBOX_DIDNT_CLOSE_NOTE)
        );
        assert_eq!(driver::peek().colorbox, Some(Colorbox::DidntClose));
    }

    #[test]
    fn a_declined_permission_prompt_is_reported() {
        let _g = driver::test_lock();
        let fake = Fake {
            code: Some(driver::EXIT_DECLINED),
            after: Some(DriverKind::Lancelot),
            ..Fake::default()
        };
        let mut s = app(&fake);
        s.switch_driver(Target::OpenDtf);
        settle(&mut s);
        assert_eq!(without_logs(&fake), ["check", "run OpenDtf", "query"]);
        assert_eq!(
            s.message.as_deref(),
            Some("Windows didn't get permission; nothing changed.")
        );
        let log = fake
            .calls()
            .into_iter()
            .find(|c| c.starts_with("log driver: switch to OpenDTF finished"))
            .unwrap();
        assert!(log.contains("exit 1223"), "{log}");
        assert!(!s.prefs.prefs.driver_staged);
    }

    #[test]
    fn colorbox_isnt_closed_while_the_queue_runs() {
        let _g = driver::test_lock();
        let fake = Fake {
            colorbox_open: true,
            closes: true,
            ..Fake::default()
        };
        let mut s = app(&fake);
        s.jobs.armed = true;
        s.ask_close_colorbox();
        assert!(!s.driver_close_confirm, "refused, not asked");
        s.confirm_close_colorbox();
        assert!(fake.calls().is_empty());
        assert!(
            s.message
                .as_deref()
                .unwrap_or("")
                .contains("queue is running")
        );
    }
}
