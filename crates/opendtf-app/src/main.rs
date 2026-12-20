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

mod color;
mod cost;
mod device;
mod edit;
mod gang;
mod icons;
mod keys;
mod media;
mod menus;
mod pan;
mod panel;
mod prefs;
mod presets;
mod print;
mod project;
mod render;
mod scenes;
mod scope;
mod textart;
mod theme;
mod tools;
mod view;
mod view_edit;
mod view_gang;
mod view_kit;
mod view_prefs;
mod view_preview;
mod view_project;
mod view_tools;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use image::RgbaImage;
use rune::{AppSpec, Latest, Pixels, TextEdit, Tx};
use rune_kit::{MenubarState, NumberFieldState};

use edit::{Edits, RemoveBg};
use media::{Media, MediaKind};
use opendtf_protocol::weave::{PrintDirection, WeaveParams, WeaveStep, WhiteVolume};
use opendtf_rip::art_halftone::{self, ArtHalftone, Pattern};
use opendtf_rip::histogram::Histogram;
use opendtf_rip::underbase::{SpotPlane, WhiteMode};
use render::{Rendered, Settings};
use textart::TextSpec;

/// Canvas points per millimetre shown as "100 %".
pub const ZOOM_100: f32 = 1.6;
pub const ZOOM_MIN: f32 = 0.1;
pub const ZOOM_MAX: f32 = 8.0;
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

#[derive(Clone)]
pub struct Preview {
    pub garment: Pixels,
    pub layers: [Pixels; 5],
    pub coverage: [f32; 5],
    /// Ink use in separation terms (the Preview panel's ink bars).
    pub ink: render::Ink,
}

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
    pub x_mm: f32,
    pub y_mm: f32,
    pub w_mm: f32,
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
        let proxy = Arc::new(art_img(&source));
        let before = Pixels::from_rgba(proxy.width(), proxy.height(), proxy.as_raw().clone());
        let semi = semi_px_of(&source);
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
            semi_px: semi,
            image: source.clone(),
            edited_w: source.width(),
            source,
            edits: Edits::default(),
            halftone: None,
            made: (Edits::default(), None),
            x_mm: 0.0,
            y_mm: 0.0,
            w_mm,
            preview: None,
            preview_w: 0.0,
            text: None,
            vector: None,
        }
    }
    pub fn h_mm(&self) -> f32 {
        let (w, h) = self.out_px();
        self.w_mm * h as f32 / w.max(1) as f32
    }
    /// The working image's size in pixels, or (while it is still being
    /// made after a rotation or crop) the size it will have, so layout
    /// math never sees the old orientation.
    pub fn out_px(&self) -> (u32, u32) {
        let g = |e: &Edits| (e.quarter_turns % 4, e.crop);
        if g(&self.made.0) == g(&self.edits) {
            return self.image.dimensions();
        }
        let (mut w, mut h) = self.source.dimensions();
        if self.edits.quarter_turns % 2 == 1 {
            std::mem::swap(&mut w, &mut h);
        }
        match self.edits.crop {
            Some(r) if w > 0 && h > 0 => {
                let c = edit::crop_px(w, h, r);
                (c[2], c[3])
            }
            _ => (w, h),
        }
    }
    /// Turn the artwork `turns` quarter turns clockwise through the edit
    /// stack (like Transform → Rotate 90°), keeping its scale.
    pub fn turn(&mut self, turns: u8) {
        for _ in 0..turns % 4 {
            self.w_mm = self.h_mm();
            self.edits.rotate_cw();
        }
    }
    pub fn dpi(&self) -> f32 {
        self.image.width() as f32 / (self.w_mm / 25.4)
    }
    /// Resolution of the edited artwork before the halftone: what the
    /// halftone and knockout screens are sized for.
    pub fn edit_dpi(&self) -> f32 {
        self.edited_w as f32 / (self.w_mm / 25.4)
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
        // A NaN halftone never equals anything, so the item is stale until re-made.
        let never = Some(ArtHalftone {
            pattern: Pattern::from_index(0),
            lpi: f32::NAN,
            angle_deg: 0.0,
            knockout: false,
            px_per_inch: f32::NAN,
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
        let img = edit::apply_scaled(&j.proxy, &j.edits, j.scale);
        match j.halftone {
            Some(mut o) => {
                // Same dots per inch as the full-resolution result.
                o.px_per_inch *= edit::proxy_factor(&j.proxy, &j.edits, j.scale);
                art_halftone::apply(&img, &o)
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
        let img = edit::apply(&source, &edits);
        if canceled() {
            return None;
        }
        let w = img.width();
        (
            Arc::new(match &halftone {
                Some(o) => art_halftone::apply(&img, o),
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
    /// Preview the artwork on this garment color (canvas and Preview panel,
    /// Image view); `None` = the film look. View only: prints don't change.
    pub garment: Option<[u8; 3]>,
}

impl Print {
    /// The weave this sheet prints with: feather step, white volume,
    /// direction.
    pub fn weave(&self) -> WeaveParams {
        WeaveParams::new(self.feather, self.white_volume, self.direction)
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
            auto_cut: false,
            large_drops: true,
            dark_reduce: 0.0,
            black_knockout: 0.1,
            margin_mm: 105.0,
            white_volume: WhiteVolume::Normal,
            white_off: false,
            white_screen: None,
            garment: None,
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

/// Artistic halftone settings (tool options bar).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Halftone {
    pub pattern: usize,
    pub lpi: f32,
    pub angle: f32,
    pub knockout: bool,
}

impl Halftone {
    /// The panel settings of an item's halftone.
    pub fn of(h: &ArtHalftone) -> Self {
        Self {
            pattern: Pattern::ALL
                .iter()
                .position(|p| *p == h.pattern)
                .unwrap_or(0),
            lpi: h.lpi,
            angle: h.angle_deg,
            knockout: h.knockout,
        }
    }

    /// Engine options for an item whose source is `px_per_inch`.
    pub fn options(&self, px_per_inch: f32) -> ArtHalftone {
        ArtHalftone {
            pattern: Pattern::from_index(self.pattern),
            lpi: self.lpi,
            angle_deg: self.angle,
            knockout: self.knockout,
            px_per_inch,
        }
    }
}

impl Default for Halftone {
    fn default() -> Self {
        Self {
            pattern: 0,
            lpi: 35.0,
            angle: 22.0,
            knockout: true,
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
/// worker thread.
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
pub const SECTIONS: [&str; 6] = ["Arrange", "Ink volume", "White", "Color", "Output", "Media"];

/// What undo restores: the items (with their edits, images and previews)
/// and the selection.
#[derive(Clone)]
struct Snapshot {
    items: Vec<Item>,
    selection: Vec<usize>,
    ink_gen: u64,
}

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
    /// The in-window menu bar (when the OS has no native one).
    pub menubar: MenubarState,
    pub help: Option<Help>,
    /// The status bar's zoom % field and its presets menu.
    pub zoom_field: NumberFieldState,
    pub zoom_menu: bool,
    /// X, Y, W, H fields for the selected item, in display units.
    pub fields: [NumberFieldState; 4],
    pub gesture: Option<Gesture>,
    pub message: Option<String>,
    pub usb: Option<String>,
    /// Printer state from the service thread (start-up, ready, ...).
    pub link: device::Link,
    /// Crop tool: the box, normalized to the selected item's working image.
    pub crop: [f32; 4],
    /// Crop X, Y, W, H fields (display units, from the item's top-left).
    pub crop_fields: [NumberFieldState; 4],
    /// Remove-background tool settings (applied to the selection).
    pub bg: RemoveBg,
    /// Text tool settings and the text being typed.
    pub text: TextSpec,
    pub text_edit: TextEdit,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// Before a gesture: committed to undo if the gesture changed something.
    pending: Option<Snapshot>,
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
    /// Numbers live and full-resolution requests (see `Item::art_seq`).
    seq: u64,
    /// Time the last proxy update took, ms.
    pub live_ms: Option<f32>,
    /// Editing: the canvas shows the artwork before the edits.
    pub before_view: bool,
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
    /// "Cancel printing?" is asked (the job keeps running meanwhile).
    pub cancel_confirm: bool,
    /// The printer's panel asked "Cancel print?" (RETURN during a job).
    panel_cancel_asked: bool,
    /// The jog & feed panel (toolbar) is open.
    pub jog_open: bool,
    /// Carriage jog step (index into `opendtf_usb::jog::JOG_STEPS_MM`).
    pub jog_step: usize,
    /// Film feed step (index into `opendtf_usb::jog::FEED_STEPS_MM`).
    pub feed_step: usize,
    /// Curves, levels and color-replace panel state.
    pub tools: tools::ToolState,
    prepare_job: Latest<Result<print::Prepared, String>>,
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
    /// Preferences (defaults, theme, behavior) and their window.
    pub prefs: prefs::PrefsUi,
}

/// Edits still to apply to an item for printing: source, edits, halftone.
type Pending = (Arc<RgbaImage>, Edits, Option<ArtHalftone>);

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
            fields: std::array::from_fn(|_| NumberFieldState::new(None)),
            gesture: None,
            message: None,
            usb: None,
            link: device::Link::Absent,
            crop: FULL,
            crop_fields: std::array::from_fn(|_| NumberFieldState::new(None)),
            bg: RemoveBg::default(),
            text_edit: TextEdit::new(&text.text),
            text,
            undo: Vec::new(),
            redo: Vec::new(),
            pending: None,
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
            seq: 0,
            live_ms: None,
            before_view: false,
            folded: Vec::new(),
            crop_aspect: 0,
            print_flow: PrintFlow::Idle,
            banner: None,
            banner_title: "Print failed".into(),
            maint_open: false,
            cancel_confirm: false,
            panel_cancel_asked: false,
            jog_open: false,
            jog_step: 1,
            feed_step: 1,
            tools: tools::ToolState::default(),
            prepare_job: Latest::default(),
            print_progress: None,
            device: device::Handle::default(),
            waker: None,
            project: project::Session::default(),
            presets: presets::Presets::default(),
            price_fields: cost::price_fields(&prices),
            prices,
            cost_open: false,
            prefs: prefs::PrefsUi::default(),
        };
        s.project.mark_saved(s.fingerprint());
        s
    }
}

/// The whole image as a crop box.
pub const FULL: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

impl State {
    fn new() -> Self {
        let mut s = Self::default();
        if !headless() {
            s.color.load_saved();
            if let Some(p) = s.color.auto_printer() {
                s.message = Some(format!(
                    "Loaded your printer profile {} (Color → Printer to change it).",
                    p.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                ));
                s.color.save();
            }
            if s.color.printer.is_some() {
                // A remembered printer profile: full-scale ink as when it
                // was chosen (see view::PROFILE_DOT_MAX), and its reference
                // chain if none was chosen yet (first launch on this
                // machine, or a settings file from before auto-reference).
                s.print.dot_max = view::PROFILE_DOT_MAX;
                if s.color.reference.is_none() {
                    let dirs = s.color.reference_dirs();
                    if s.color.auto_reference(&dirs) {
                        s.color.save();
                    }
                }
            }
            if let Some(dir) = project::settings_dir() {
                s.project.open_store(&dir);
                s.presets.load(&dir);
                s.prices = cost::Prices::load(&dir);
                s.price_fields = cost::price_fields(&s.prices);
                s.init_prefs(&dir);
            }
        }
        s.scan_usb();
        s.sync_media_fields();
        s.project.mark_saved(s.fingerprint());
        s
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
        matches!(self.print_flow, PrintFlow::Idle) && !print::busy()
    }

    /// A modal dialog or panel is up (shortcuts wait).
    pub fn modal_open(&self) -> bool {
        self.project.dialog_open()
            || self.print_flow.dialog_open()
            || matches!(self.print_flow, PrintFlow::MaintConfirm(_))
            || self.help.is_some()
            || self.maint_open
            || self.cancel_confirm
            || self.jog_open
            || self.prefs.open
            || self.gang.dialog_open()
    }

    /// "Start printer": run the saved start-up script, or (with `capture`)
    /// extract it from the user's capture, save it and run it. Runs on the
    /// printer service thread; refused there while a job prints.
    pub fn request_start(&mut self, capture: Option<PathBuf>) {
        if let Ok(mut d) = self.device.lock() {
            d.request = Some(match capture {
                Some(p) => device::Request::StartFrom(p),
                None => device::Request::Start,
            });
        }
        self.message = Some("Starting the printer…".into());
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
        if !matches!(self.print_flow, PrintFlow::Idle) || print::busy() {
            return;
        }
        self.banner = None;
        if let Some(msg) = self.fit_problem() {
            self.print_flow = PrintFlow::Refused(msg);
            return;
        }
        self.print_flow = PrintFlow::Preparing;
        let job = (
            self.sheet_jobs(),
            self.roll_mm,
            self.print.mirror,
            self.print.margin_mm,
            (self.print.weave(), self.print.auto_cut),
        );
        self.prepare_job
            .request(job, |(jobs, roll, mirror, margin, (weave, auto_cut))| {
                let items: Vec<print::SheetItem> = jobs
                    .into_iter()
                    .map(|(mut it, pending)| {
                        if let Some((src, e, h)) = pending {
                            it.image = process(src, e, h).out;
                        }
                        it
                    })
                    .collect();
                print::prepare(&items, roll, mirror, margin, weave).map(|mut p| {
                    p.set_auto_cut(auto_cut);
                    p
                })
            });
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
        if !matches!(self.print_flow, PrintFlow::Idle) || print::busy() {
            return;
        }
        self.banner = None;
        self.print_flow = PrintFlow::Confirm(Box::new(print::nozzle_check_job()));
    }

    /// Maintenance panel → an operation: open its confirmation.
    pub fn request_maint(&mut self, op: print::MaintOp) {
        self.maint_open = false;
        if !matches!(self.print_flow, PrintFlow::Idle) || print::busy() {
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
        if !self.idle() || device::starting() {
            return Err("Busy: wait for the running job or start-up to finish.");
        }
        if self.link != device::Link::Ready {
            return Err("Start the printer first (it must be ready).");
        }
        Ok(())
    }

    /// Run a jog / feed / home & cap on the print worker.
    pub fn manual(&mut self, op: print::ManualOp) {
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
        }
    }

    /// The user confirmed at the printer: start the job on the print worker.
    pub fn confirm_print(&mut self) {
        let flow = std::mem::replace(&mut self.print_flow, PrintFlow::Idle);
        let PrintFlow::Confirm(prep) = flow else {
            self.print_flow = flow;
            return;
        };
        let plan = prep.plan.clone();
        match print::start(*prep, self.waker.clone()) {
            Ok(shared) => {
                let progress = shared.lock().map(|p| p.clone()).unwrap_or_default();
                self.print_progress = Some(shared);
                self.print_flow = PrintFlow::Printing { plan, progress };
            }
            Err(e) => {
                self.banner_title = "Print failed".into();
                self.banner = Some(print::explain(&e));
            }
        }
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
            if let Some(done) = now.finished.clone() {
                self.print_progress = None;
                let maint = self.print_flow.maintaining().map(|(op, _)| op);
                let manual = self.print_flow.manual();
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
                            })
                        }
                        Err(e) => {
                            self.banner_title = format!("{} failed", op.title());
                            self.banner = Some(print::explain(&e));
                        }
                    }
                    return true;
                }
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
        self.sync_crop_fields();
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
                let it = &self.items[sel];
                let w = mm * it.image.width() as f32 / it.image.height() as f32;
                self.set_width(w, true);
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

    /// Esc: cancel the crop, then leave the tool, then deselect.
    pub fn escape(&mut self) {
        if self.tool == Tool::Crop && self.crop != FULL {
            self.crop = FULL;
            self.sync_crop_fields();
        } else if self.tool != Tool::Select {
            self.set_tool(Tool::Select);
        } else {
            self.select(None);
        }
    }

    pub fn set_tool(&mut self, t: Tool) {
        self.tool = t;
        self.tools.pick = tools::Pick::None;
        self.maint_open = false;
        self.before_view = false;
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

    /// The editing panel's Reset applies to something now.
    pub fn can_reset_tool(&self) -> bool {
        let Some(it) = self.item() else { return false };
        let e = &it.edits;
        match self.tool {
            Tool::Adjust => {
                !e.adjust.is_identity()
                    || e.adjust.radius != edit::Adjust::default().radius
                    || e.denoise.is_some()
                    || e.color_replace.is_some()
            }
            Tool::RemoveBg | Tool::Wand => {
                e.remove_bg.is_some()
                    || e.choke_px > 0
                    || e.feather_px > 0.0
                    || e.solid_edges.is_some()
            }
            Tool::Crop => e.crop.is_some() || self.crop != FULL,
            Tool::Halftone => it.halftone.is_some() || e.knockout.is_some(),
            _ => false,
        }
    }

    /// The editing panel's Reset: undo this tool's edits on the selection
    /// (one undo step).
    pub fn reset_tool(&mut self) {
        if !self.can_reset_tool() {
            return;
        }
        match self.tool {
            Tool::Adjust => self.edit(|e| {
                e.adjust = edit::Adjust::default();
                e.denoise = None;
                e.color_replace = None;
            }),
            Tool::RemoveBg | Tool::Wand => self.edit(|e| {
                e.remove_bg = None;
                e.choke_px = 0;
                e.feather_px = 0.0;
                e.solid_edges = None;
            }),
            Tool::Crop => {
                self.crop = FULL;
                self.clear_crop();
                self.sync_crop_fields();
            }
            Tool::Halftone => {
                // Halftone and knockout off together: one undo step.
                let Some(i) = self.primary() else { return };
                self.checkpoint();
                self.items[i].halftone = None;
                self.edit_selected(|e| e.knockout = None);
            }
            _ => {}
        }
    }

    /// Crop aspect (width / height) in normalized crop units for the
    /// selected item, oriented like the artwork; None = free.
    pub fn crop_ratio(&self) -> Option<f32> {
        let a = view_edit::CROP_ASPECTS.get(self.crop_aspect)?.1;
        let it = self.item()?;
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
        if let Some(r) = self.crop_ratio() {
            // r = normalized width / normalized height.
            let (w, h) = if r >= 1.0 { (1.0, 1.0 / r) } else { (r, 1.0) };
            self.crop = clamp_crop([(1.0 - w) / 2.0, (1.0 - h) / 2.0, w, h]);
            self.sync_crop_fields();
        }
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
        }
    }

    /// Remember the sheet before a change (one undo step).
    pub fn checkpoint(&mut self) {
        let snap = self.snapshot();
        self.push_undo(snap);
    }

    fn push_undo(&mut self, snap: Snapshot) {
        self.undo.push(snap);
        if self.undo.len() > UNDO_MAX {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.last_nudge = None;
    }

    /// Start of a pointer gesture: undoable if it changes something.
    pub fn begin_gesture(&mut self) {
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

    pub fn undo(&mut self) -> bool {
        let Some(snap) = self.undo.pop() else {
            return false;
        };
        let now = self.snapshot();
        self.redo.push(now);
        self.restore(snap);
        self.message = Some("Undone.".into());
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(snap) = self.redo.pop() else {
            return false;
        };
        let now = self.snapshot();
        self.undo.push(now);
        self.restore(snap);
        self.message = Some("Redone.".into());
        true
    }

    fn restore(&mut self, snap: Snapshot) {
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
            if snap.ink_gen != self.ink_gen
                || it.preview.is_none()
                || (it.preview_w - it.w_mm).abs() >= 0.5
            {
                self.enqueue(i);
            }
        }
        self.pump_proc();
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
        // Like Colorbox: the first item sits at 0, 0. The job is cropped to the
        // artwork both ways, so an edge offset prints nothing different; the
        // gap only separates items.
        (
            0.0,
            if self.items.is_empty() {
                0.0
            } else {
                self.content_bottom() + self.spacing_mm
            },
        )
    }

    /// Place a new item at the next free spot and select it.
    fn push_item(&mut self, mut it: Item) {
        let (x, y) = self.next_spot();
        it.x_mm = x;
        it.y_mm = y;
        it.w_mm = it.w_mm.clamp(5.0, self.roll_mm.max(5.0));
        self.items.push(it);
        self.enqueue(self.items.len() - 1);
    }

    pub fn add(&mut self, paths: &[PathBuf]) {
        let mut added = 0;
        let mut first = true;
        for p in paths {
            // SVG / PDF: keep the vector, rasterize at the print size.
            match opendtf_rip::vector::VectorArt::open(p) {
                Ok(Some(v)) => {
                    match tools::vector_item(v, self.roll_mm) {
                        Ok(it) => {
                            if first {
                                self.checkpoint();
                                first = false;
                            }
                            self.push_item(it);
                            added += 1;
                        }
                        Err(e) => {
                            self.message = Some(format!("Couldn't open {}: {e}", p.display()))
                        }
                    }
                    continue;
                }
                Ok(None) => {}
                Err(e) => {
                    self.message = Some(format!("Couldn't open {}: {e}", p.display()));
                    continue;
                }
            }
            match load_artwork(p) {
                Ok(Artwork {
                    image: img,
                    spot,
                    icc,
                }) => {
                    if first {
                        self.checkpoint();
                        first = false;
                    }
                    let w_mm = (img.width() as f32 / 300.0 * 25.4).round();
                    let name = p
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let mut it = Item::new(name, img, w_mm);
                    it.spot = spot;
                    it.path = Some(p.clone());
                    self.push_item(it);
                    // Embedded profile is keyed to the untouched source image,
                    // so edits (which make a new working image) keep it.
                    let source = self.items[self.items.len() - 1].source.clone();
                    self.color.register_embedded(&source, icc);
                    added += 1;
                }
                Err(e) => self.message = Some(e),
            }
        }
        if added > 0 {
            self.select(Some(self.items.len() - 1));
        }
    }

    /// Text tool: add the typed text as a new item.
    pub fn add_text(&mut self) {
        let spec = TextSpec {
            text: self.text_edit.text.clone(),
            ..self.text.clone()
        };
        match textart::render(&spec) {
            Ok(img) => {
                self.checkpoint();
                let w_mm = img.width() as f32 / textart::TEXT_DPI * 25.4;
                let mut it = Item::new(format!("Text · {}", first_line(&spec.text)), img, w_mm);
                it.text = Some(spec);
                self.push_item(it);
                self.select(Some(self.items.len() - 1));
                self.message = None;
            }
            Err(e) => self.message = Some(e),
        }
    }

    /// Text tool: re-draw the selected text item with the current settings
    /// (its edits, position and scale stay).
    pub fn update_text(&mut self) {
        let Some(i) = self.primary() else { return };
        if self.items[i].text.is_none() {
            return;
        }
        let spec = TextSpec {
            text: self.text_edit.text.clone(),
            ..self.text.clone()
        };
        match textart::render(&spec) {
            Ok(img) => {
                self.checkpoint();
                let it = &mut self.items[i];
                // Keep the scale: same mm per pixel as before.
                let mm_per_px = it.w_mm / it.source.width().max(1) as f32;
                it.w_mm = img.width() as f32 * mm_per_px;
                it.name = format!("Text · {}", first_line(&spec.text));
                it.set_source(img);
                it.text = Some(spec);
                self.pump_proc();
            }
            Err(e) => self.message = Some(e),
        }
    }

    /// Load the selected text item's settings into the text tool.
    pub fn pick_text_item(&mut self) {
        if let Some(spec) = self.item().and_then(|it| it.text.clone()) {
            self.text_edit = TextEdit::new(&spec.text);
            self.text = spec;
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
        let (dx, dy) = if b[0] + 2.0 * b[2] + gap <= self.roll_mm + 0.01 {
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
        for (it, p) in self.items.iter_mut().zip(&l.at) {
            it.x_mm = p.x;
            it.y_mm = p.y;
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
        let roll = self.roll_mm;
        let len = self.length_mm();
        let h = how.horizontal();
        let (lo, span) = match (self.aligns_to_selection(), h) {
            (true, true) => (b[0], b[2]),
            (true, false) => (b[1], b[3]),
            (false, true) => (0.0, roll),
            (false, false) => (0.0, len),
        };
        let target = |it: &Item| {
            if h {
                how.place(lo, span, it.w_mm)
                    .clamp(0.0, (roll - it.w_mm).max(0.0))
            } else {
                how.place(lo, span, it.h_mm()).max(0.0)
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
            let (glo, gsize, mlen) = if h {
                (b[0], b[2], roll)
            } else {
                (b[1], b[3], len)
            };
            let d = how.place(0.0, mlen, gsize).max(0.0) - glo;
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
        f(&mut self.media);
        let mm = self.media.width_mm().max(10.0);
        self.roll_mm = mm;
        for it in &mut self.items {
            it.w_mm = it.w_mm.min(mm);
            it.x_mm = it.x_mm.clamp(0.0, (mm - it.w_mm).max(0.0));
        }
        self.sync_fields();
        self.sync_media_fields();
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

    /// How far from the carriage's home end ink may land today.
    pub fn printable_mm(&self) -> f32 {
        media::printable_width_mm(
            self.print.margin_mm,
            opendtf_protocol::profile::PrinterProfile::load()
                .0
                .max_travel,
        )
    }

    /// How wide the artwork is across the film: the widest extent of all
    /// items (the job is cropped to it, so this is what has to fit the
    /// printable width, not the roll).
    pub fn artwork_span_mm(&self) -> f32 {
        self.bounds_of(&(0..self.items.len()).collect::<Vec<_>>())
            .map_or(0.0, |b| b[2])
    }

    pub fn set_print(&mut self, f: impl FnOnce(&mut Print)) {
        let before = self.print;
        f(&mut self.print);
        let p = self.print;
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
        let roll = self.roll_mm;
        let it = &mut self.items[i];
        it.w_mm = w.clamp(5.0, roll - it.x_mm).max(5.0);
        if commit {
            self.enqueue(i);
        }
        self.sync_fields();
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
        let r = [0.0, 0.0, self.roll_mm, self.length_mm()];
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
            let w = if w > 100.0 { w } else { 820.0 };
            (self.zoom, self.pan) = pan::fit(w, self.roll_mm, self.ruler_w(), (ZOOM_MIN, ZOOM_MAX));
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
        let hit: Vec<usize> = (0..self.items.len())
            .filter(|&i| self.items[i].semi_px > 0 && self.items[i].edits.solid_edges.is_none())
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

    /// Remove background at a point of item `i` (remove-bg tool, magic wand).
    pub fn remove_bg_at(&mut self, i: usize, u: f32, v: f32, flood: bool) {
        let Some(c) = self
            .items
            .get(i)
            .and_then(|it| edit::sample(&it.image, u, v))
        else {
            return;
        };
        self.select(Some(i));
        self.bg.color = c;
        if flood {
            self.bg.mode = edit::BgMode::Flood;
        }
        self.bg.seed = (self.bg.mode == edit::BgMode::Flood).then_some([u, v]);
        let bg = self.bg;
        self.edit(|e| e.remove_bg = Some(bg));
        self.message = Some(format!(
            "Removed {} around #{:02X}{:02X}{:02X} (tolerance {:.0}).",
            if bg.mode == edit::BgMode::Flood {
                "the connected area"
            } else {
                "every pixel"
            },
            c[0],
            c[1],
            c[2],
            bg.tolerance
        ));
    }

    /// Remove background: the quick "white" / "black" actions (global).
    pub fn remove_color(&mut self, color: [u8; 3]) {
        self.bg.color = color;
        self.bg.seed = None;
        let bg = self.bg;
        self.edit(|e| e.remove_bg = Some(bg));
    }

    /// Remove-bg settings changed: re-apply to the selection if it uses them.
    pub fn bg_changed(&mut self, done: bool) {
        let bg = self.bg;
        if self.item().is_some_and(|it| it.edits.remove_bg.is_some()) {
            self.edit_live(done, |e| {
                if let Some(r) = &mut e.remove_bg {
                    r.tolerance = bg.tolerance;
                    r.mode = bg.mode;
                    if bg.mode == edit::BgMode::Global {
                        r.seed = None;
                    }
                }
            });
        }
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

    /// Turn the selected item's halftone on (with the panel's settings) or
    /// off. Non-destructive; one undo step.
    pub fn set_halftone(&mut self, on: bool) {
        let Some(i) = self.primary() else { return };
        let opts = self.halftone.options(self.items[i].edit_dpi());
        self.checkpoint();
        self.items[i].halftone = on.then_some(opts);
        self.message = None;
        self.pump_proc();
    }

    /// Halftone the selected item with the panel's settings.
    pub fn apply_halftone(&mut self) {
        self.set_halftone(true);
    }

    /// Change a halftone setting: kept for the next item, and applied live
    /// to the selected item's halftone when it has one, like any other
    /// slider (the proxy follows each step; full resolution on release or a
    /// pause; one undo step per drag).
    pub fn halftone_live(&mut self, done: bool, f: impl FnOnce(&mut Halftone)) {
        if let Some(h) = self.item().and_then(|it| it.halftone) {
            self.halftone = Halftone::of(&h);
        }
        f(&mut self.halftone);
        let Some(i) = self.primary().filter(|&i| self.items[i].halftone.is_some()) else {
            return;
        };
        self.slide(done);
        self.items[i].halftone = Some(self.halftone.options(self.items[i].edit_dpi()));
        self.pump_live();
        if done {
            self.settle.cancel();
            self.pump_proc();
        } else {
            self.proc_epoch.fetch_add(1, Ordering::Relaxed);
            self.settle.request((), |_| ());
        }
    }

    /// The halftone settings the panel shows: the selected item's own, or
    /// the ones a new halftone starts with.
    pub fn halftone_shown(&self) -> Halftone {
        self.item()
            .and_then(|it| it.halftone)
            .map_or(self.halftone, |h| Halftone::of(&h))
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
    fn poll_jobs(&mut self) -> bool {
        let mut changed = false;
        if let Some(r) = self.live_job.take() {
            self.live_done(r);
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
        changed |= self.poll_nest();
        changed
    }

    /// Install a finished working image on every item it was made for.
    fn proc_done(&mut self, p: Processed) {
        self.processing = false;
        let want = (p.edits, p.halftone);
        let hit = self
            .items
            .iter()
            .position(|it| Arc::ptr_eq(&it.source, &p.source) && (it.edits, it.halftone) == want);
        if let Some(i) = hit {
            self.items[i].install(p);
            self.enqueue(i);
        }
        self.pump_proc();
    }

    // ── previews ──────────────────────────────────────────────────────

    pub fn enqueue(&mut self, i: usize) {
        // A resized vector item gets a fresh raster first; its preview is
        // queued once the working image is made again.
        if self.refresh_vector(i) {
            self.pump_proc();
            return;
        }
        if !self.queue.contains(&i) {
            self.queue.push_back(i);
        }
        self.pump();
    }

    /// The sheet's white mode.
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
        }
    }

    /// Change color management: save the choice and re-render every item.
    pub fn set_color(&mut self, f: impl FnOnce(&mut color::ColorSettings)) {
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
                it.preview = Some(Preview {
                    garment: px(r.garment),
                    layers: [px(k), px(c), px(m), px(y), px(wh)],
                    coverage: r.coverage,
                    ink: r.ink,
                });
                it.preview_w = w;
            }
            (_, Err(e)) => self.message = Some(format!("Preview failed: {e}")),
            _ => {}
        }
        self.pump();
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

    /// Pre-flight findings with the fix each one offers.
    pub fn preflight_checks(&self) -> Vec<(bool, String, Option<PreflightFix>)> {
        let (checks, semi_at) = self.preflight_findings();
        checks
            .into_iter()
            .enumerate()
            .map(|(i, (ok, m))| {
                let fix = (!ok && Some(i) == semi_at).then_some(PreflightFix::SolidEdges);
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
            (true, "Resolution ≥ 150 dpi on all items".into())
        } else {
            (
                false,
                format!(
                    "{low} {} below 150 dpi",
                    if low == 1 { "item" } else { "items" }
                ),
            )
        });
        let semi: u64 = self.items.iter().map(|i| i.semi_px).sum();
        semi_at = Some(out.len());
        out.push(if semi == 0 {
            (true, "No semi-transparent pixels".into())
        } else {
            (
                false,
                format!(
                    "{semi} semi-transparent pixels: soft edges print as a speckled white halo"
                ),
            )
        });
        let off = self
            .items
            .iter()
            .filter(|i| i.x_mm + i.w_mm > self.roll_mm + 0.5)
            .count();
        out.push(if off == 0 {
            (true, "Everything fits the media width".into())
        } else {
            (
                false,
                format!(
                    "{off} {} past the media edge",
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
        // The job is cropped to the artwork across the film (like Colorbox),
        // so what counts is the artwork's span, not where it sits on the canvas.
        let limit = self.printable_mm();
        let span = self.artwork_span_mm();
        if span > limit + 0.5 {
            out.push((
                false,
                format!(
                    "Artwork spans {} across the film; printable width is ≈ {}",
                    self.fmt_len(span),
                    self.fmt_len(limit)
                ),
            ));
        }
        (out, semi_at)
    }
}

/// A one-click fix a preflight finding offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreflightFix {
    /// Make soft edges solid ([`State::make_edges_solid`]).
    SolidEdges,
}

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

fn first_line(t: &str) -> String {
    let l = t.lines().next().unwrap_or("").trim();
    if l.chars().count() > 24 {
        format!("{}…", l.chars().take(24).collect::<String>())
    } else {
        l.to_string()
    }
}

/// Headless (`--snap`) renders never start background threads.
fn headless() -> bool {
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
    let imgs: Vec<std::path::PathBuf> = files
        .iter()
        .filter(|f| view::is_image(f))
        .cloned()
        .collect();
    if imgs.is_empty() {
        s.message = Some("Drop PNG, TIFF, JPEG, WebP, GIF, HEIC, SVG or PDF files.".into());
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

fn main() {
    let spec = AppSpec {
        scenes: scenes::SCENES,
        // Runs for keys the focused control didn't take (or every key while
        // nothing has focus); `keys::on_key` leaves focused fields alone.
        on_key: Some(keys::on_key),
        setup: Some(|s: &mut State, waker| {
            s.latest.set_waker(waker.clone());
            s.proc_job.set_waker(waker.clone());
            s.live_job.set_waker(waker.clone());
            s.settle.set_waker(waker.clone());
            s.prepare_job.set_waker(waker.clone());
            s.gang.job.set_waker(waker.clone());
            s.waker = Some(waker.clone());
            if !headless() {
                if let Ok(mut d) = s.device.lock() {
                    d.margin_mm = s.print.margin_mm;
                    d.name = s.usb.clone();
                    d.link = s.link.clone();
                }
                project::spawn_ticker(waker.clone());
                device::spawn(s.device.clone(), waker);
            }
        }),
        poll: Some(|s: &mut State, _, tx: &mut Tx| {
            let mut changed = s.poll_jobs();
            changed |= s.poll_print();
            changed |= project::tick(s, tx);
            menus::refresh(s);
            changed
        }),
        ..AppSpec::new("OpenDTF", (1440.0, 900.0), State::new, view::view)
    };
    let init = State::default();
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
        .color_scheme(launch_prefs.theme.scheme())
        // The app draws its own titlebar: the toolbar. macOS puts the traffic
        // lights in that band's vertical middle, in line with the logo.
        .titlebar(
            rune::Titlebar::new(view::TOOLBAR_H)
                .traffic_lights(16.0, (view::TOOLBAR_H - 14.0) / 2.0),
        );
    menus::install(app.handle(), &init);
    app.run();
}

#[cfg(test)]
mod tests {
    use super::*;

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
            let left = sheet[0] - stage[0] - view::RULER;
            let right = stage[0] + stage[2] - (sheet[0] + sheet[2]);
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
                s.items[0].x_mm = 2.0;
                s.items[1].x_mm = 8.0;
                s.select_all();
            });
            rt.frame(1.0 / 60.0);
            let before: Vec<(f32, f32)> = rt.state.items.iter().map(|i| (i.x_mm, i.y_mm)).collect();
            let (cx, cy) = mid(rect(&rt, "placed-0"));
            drag(&mut rt, (cx, cy), (cx + 6.0, cy + 30.0));
            let after: Vec<(f32, f32)> = rt.state.items.iter().map(|i| (i.x_mm, i.y_mm)).collect();
            // Both moved by the same amount; the group stops at the roll edge
            // (8 + 317.5 + dx <= 330.2), so relative positions hold.
            let d0 = (after[0].0 - before[0].0, after[0].1 - before[0].1);
            let d1 = (after[1].0 - before[1].0, after[1].1 - before[1].1);
            assert!((d0.0 - d1.0).abs() < 1e-3 && (d0.1 - d1.1).abs() < 1e-3);
            assert!((d0.1 - 30.0).abs() < 0.6 && d0.0 > 0.0 && d0.0 <= 6.0);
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
        s.select_all();
        s.align(Align::HCenter);
        let want = (s.roll_mm - 12.5 * 25.4) / 2.0;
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
        let (w, h) = (s.roll_mm * s.zoom, s.length_mm() * s.zoom);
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
        assert_eq!(s.roll_mm, 210.0);
        assert_eq!(s.length_mm(), 297.0);
        assert!(s.items[0].x_mm + s.items[0].w_mm <= 210.0 + 1e-3);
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
}
