//! The text tool: lay out a line (or lines) of text in a system font and
//! rasterize it to an RGBA artwork with transparent background, so it goes
//! through the same preview and print path as any other item.
//!
//! Outlines come from `rune-font` (pure Rust); the antialiased fill is a
//! signed-area accumulation rasterizer (as in font-rs).

use image::{Rgba, RgbaImage};
use rune_font::{FontRef, GlyphScratch, OutlineSink, outline_glyph};

/// Text is rasterized at this resolution (the item starts at 300 dpi).
pub const TEXT_DPI: f32 = 300.0;

/// System fonts offered by the text tool: name and candidate files
/// (macOS, Linux, Windows). The first one that exists is used.
pub const FONTS: [(&str, &[&str]); 8] = [
    (
        "Arial",
        &[
            "/System/Library/Fonts/Supplemental/Arial.ttf",
            "/usr/share/fonts/truetype/msttcorefonts/Arial.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "C:\\Windows\\Fonts\\arial.ttf",
        ],
    ),
    (
        "Arial Bold",
        &[
            "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
            "/usr/share/fonts/truetype/msttcorefonts/Arial_Bold.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
            "C:\\Windows\\Fonts\\arialbd.ttf",
        ],
    ),
    (
        "Arial Black",
        &[
            "/System/Library/Fonts/Supplemental/Arial Black.ttf",
            "C:\\Windows\\Fonts\\ariblk.ttf",
        ],
    ),
    (
        "Impact",
        &[
            "/System/Library/Fonts/Supplemental/Impact.ttf",
            "/usr/share/fonts/truetype/msttcorefonts/Impact.ttf",
            "C:\\Windows\\Fonts\\impact.ttf",
        ],
    ),
    (
        "Georgia",
        &[
            "/System/Library/Fonts/Supplemental/Georgia.ttf",
            "/usr/share/fonts/truetype/msttcorefonts/Georgia.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf",
            "C:\\Windows\\Fonts\\georgia.ttf",
        ],
    ),
    (
        "Times New Roman",
        &[
            "/System/Library/Fonts/Supplemental/Times New Roman.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf",
            "C:\\Windows\\Fonts\\times.ttf",
        ],
    ),
    (
        "Verdana",
        &[
            "/System/Library/Fonts/Supplemental/Verdana.ttf",
            "/usr/share/fonts/truetype/msttcorefonts/Verdana.ttf",
            "C:\\Windows\\Fonts\\verdana.ttf",
        ],
    ),
    (
        "Comic Sans MS",
        &[
            "/System/Library/Fonts/Supplemental/Comic Sans MS.ttf",
            "/usr/share/fonts/truetype/msttcorefonts/Comic_Sans_MS.ttf",
            "C:\\Windows\\Fonts\\comic.ttf",
        ],
    ),
];

/// What the text tool makes.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct TextSpec {
    pub text: String,
    /// Index into [`FONTS`] (used when `font_file` is `None`).
    pub font: usize,
    /// An installed font picked from the system's fonts ([`system_fonts`]),
    /// and its face in a collection (`.ttc`). Read at run time, never bundled.
    pub font_file: Option<std::path::PathBuf>,
    pub face: u32,
    /// Size in points (1/72 in) at 100 %.
    pub size_pt: f32,
    pub color: [u8; 3],
    /// Letter spacing, in thousandths of an em (like Photoshop's tracking).
    pub tracking: f32,
    /// Line spacing as a multiple of the font's own line height.
    pub line_height: f32,
    /// Outline around the letters (outside), in points; 0 = none.
    pub stroke_pt: f32,
    pub stroke_color: [u8; 3],
    /// Horizontal scale of the letters relative to their height (freeform
    /// size: 2 = twice as wide). Set by "Fit box" and by resizing the item
    /// with its proportions unlocked; the text is then redrawn, so it stays
    /// sharp.
    pub scale_x: f32,
    /// "Fit box" mode: the text fills exactly this width × height (mm).
    pub fit_mm: Option<[f32; 2]>,
    /// How lines of different length line up (multi-line text). Centered
    /// by default, as text has always been drawn.
    pub align: TextAlign,
    /// The resolution the item's artwork was last drawn at (pixels per inch
    /// at `size_pt`); OpenDTF redraws it at print resolution for its size.
    pub dpi: f32,
    /// Box text (dragged out with the Text tool): lines wrap at this width,
    /// and the box is at least this tall, in points at `size_pt` (so the box
    /// scales with the text). `None` = point text: a line per paragraph.
    pub box_pt: Option<[f32; 2]>,
}

impl Default for TextSpec {
    fn default() -> Self {
        Self {
            text: String::new(),
            font: 1,
            font_file: None,
            face: 0,
            size_pt: 72.0,
            color: [255, 255, 255],
            tracking: 0.0,
            line_height: 1.0,
            stroke_pt: 0.0,
            stroke_color: [0, 0, 0],
            scale_x: 1.0,
            fit_mm: None,
            align: TextAlign::Center,
            dpi: TEXT_DPI,
            box_pt: None,
        }
    }
}

/// Paragraph alignment of a text item's lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextAlign {
    Left,
    #[default]
    Center,
    Right,
}

impl TextAlign {
    pub const ALL: [TextAlign; 3] = [TextAlign::Left, TextAlign::Center, TextAlign::Right];

    pub fn name(self) -> &'static str {
        match self {
            TextAlign::Left => "Align left",
            TextAlign::Center => "Center",
            TextAlign::Right => "Align right",
        }
    }

    /// Where a line `width` wide starts in a block `block` wide.
    pub fn offset(self, block: f32, width: f32) -> f32 {
        let free = (block - width).max(0.0);
        match self {
            TextAlign::Left => 0.0,
            TextAlign::Center => free / 2.0,
            TextAlign::Right => free,
        }
    }
}

impl TextSpec {
    /// The font file this spec draws with.
    pub fn font_path(&self) -> Option<std::path::PathBuf> {
        self.font_file
            .clone()
            .filter(|p| p.is_file())
            .or_else(|| font_file(self.font))
    }

    /// The font's display name.
    pub fn font_name(&self) -> String {
        match &self.font_file {
            Some(p) => system_fonts()
                .iter()
                .find(|f| &f.path == p && f.face == self.face)
                .map(|f| f.name.clone())
                .unwrap_or_else(|| {
                    p.file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default()
                }),
            None => FONTS
                .get(self.font)
                .map(|f| f.0.to_string())
                .unwrap_or_default(),
        }
    }
}

/// One installed font (a face of a font file).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontEntry {
    /// Full name from the font's name table, e.g. "Arial Bold".
    pub name: String,
    pub path: std::path::PathBuf,
    pub face: u32,
}

/// Where each OS keeps installed fonts.
pub fn font_dirs() -> Vec<std::path::PathBuf> {
    use std::path::PathBuf;
    let var = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let home = var(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    let mut d = Vec::new();
    if cfg!(target_os = "macos") {
        d.push(PathBuf::from("/System/Library/Fonts"));
        d.push(PathBuf::from("/Library/Fonts"));
        if let Some(h) = &home {
            d.push(h.join("Library/Fonts"));
        }
    } else if cfg!(windows) {
        let win = var("WINDIR").unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        d.push(win.join("Fonts"));
        if let Some(l) = var("LOCALAPPDATA") {
            d.push(l.join(r"Microsoft\Windows\Fonts"));
        }
    } else {
        d.push(PathBuf::from("/usr/share/fonts"));
        d.push(PathBuf::from("/usr/local/share/fonts"));
        if let Some(h) = &home {
            d.push(h.join(".local/share/fonts"));
            d.push(h.join(".fonts"));
        }
    }
    d
}

/// Every font face under `dirs` (four folder levels deep), sorted by name,
/// one entry per name. Unreadable files are skipped.
pub fn scan_fonts(dirs: &[std::path::PathBuf]) -> Vec<FontEntry> {
    fn walk(dir: &std::path::Path, depth: usize, out: &mut Vec<std::path::PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                if depth > 0 {
                    walk(&p, depth - 1, out);
                }
            } else if p.extension().is_some_and(|x| {
                ["ttf", "otf", "ttc", "otc"]
                    .iter()
                    .any(|k| x.eq_ignore_ascii_case(k))
            }) {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    for d in dirs {
        walk(d, 4, &mut files);
    }
    let mut out = Vec::new();
    for p in files {
        let Ok(data) = std::fs::read(&p) else {
            continue;
        };
        let faces = rune_font::face_count(&data).unwrap_or(0).min(64);
        for face in 0..faces {
            let Ok(f) = FontRef::from_index(&data, face) else {
                continue;
            };
            // Only fonts the text tool can draw: outlines and a character map.
            if f.cmap().is_err() || f.head().is_err() {
                continue;
            }
            let name = f
                .name()
                .ok()
                .and_then(|n| n.full_name().or_else(|| n.family_name()))
                .unwrap_or_else(|| {
                    p.file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default()
                });
            if name.trim().is_empty() || name.starts_with('.') {
                continue;
            }
            out.push(FontEntry {
                name,
                path: p.clone(),
                face,
            });
        }
    }
    out.sort_by_key(|f| f.name.to_lowercase());
    out.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name));
    out
}

/// The installed fonts (scanned once, on first use).
pub fn system_fonts() -> &'static [FontEntry] {
    static FONTS_CACHE: std::sync::OnceLock<Vec<FontEntry>> = std::sync::OnceLock::new();
    FONTS_CACHE.get_or_init(|| scan_fonts(&font_dirs()))
}

/// The font file to use for `index`, falling back to any font on the list.
pub fn font_file(index: usize) -> Option<std::path::PathBuf> {
    let own = FONTS.get(index).map(|f| f.1).unwrap_or(&[]);
    own.iter()
        .chain(FONTS.iter().flat_map(|f| f.1.iter()))
        .map(std::path::PathBuf::from)
        .find(|p| p.is_file())
}

/// Accumulation rasterizer: signed area per cell, summed along rows.
struct Raster {
    w: usize,
    h: usize,
    a: Vec<f32>,
}

impl Raster {
    fn new(w: usize, h: usize) -> Self {
        Self {
            w,
            h,
            a: vec![0.0; w * h + 4],
        }
    }

    fn line(&mut self, p0: (f32, f32), p1: (f32, f32)) {
        if (p0.1 - p1.1).abs() <= f32::EPSILON {
            return;
        }
        let maxx = (self.w - 2) as f32;
        let p0 = (p0.0.clamp(0.0, maxx), p0.1);
        let p1 = (p1.0.clamp(0.0, maxx), p1.1);
        let (dir, p0, p1) = if p0.1 < p1.1 {
            (1.0, p0, p1)
        } else {
            (-1.0, p1, p0)
        };
        let dxdy = (p1.0 - p0.0) / (p1.1 - p0.1);
        let mut x = p0.0;
        if p0.1 < 0.0 {
            x -= p0.1 * dxdy;
        }
        let y0 = p0.1.max(0.0) as usize;
        let y1 = self.h.min(p1.1.ceil().max(0.0) as usize);
        for y in y0..y1 {
            let ls = y * self.w;
            let dy = ((y + 1) as f32).min(p1.1) - (y as f32).max(p0.1);
            let xnext = x + dxdy * dy;
            let d = dy * dir;
            let (x0, x1) = if x < xnext { (x, xnext) } else { (xnext, x) };
            let x0f = x0.floor();
            let x0i = x0f as usize;
            let x1c = x1.ceil();
            let x1i = x1c as usize;
            if x1i <= x0i + 1 {
                let xmf = 0.5 * (x + xnext) - x0f;
                self.a[ls + x0i] += d - d * xmf;
                self.a[ls + x0i + 1] += d * xmf;
            } else {
                let s = (x1 - x0).recip();
                let fx0 = x0 - x0f;
                let a0 = 0.5 * s * (1.0 - fx0) * (1.0 - fx0);
                let fx1 = x1 - x1c + 1.0;
                let am = 0.5 * s * fx1 * fx1;
                self.a[ls + x0i] += d * a0;
                if x1i == x0i + 2 {
                    self.a[ls + x0i + 1] += d * (1.0 - a0 - am);
                } else {
                    let a1 = s * (1.5 - fx0);
                    self.a[ls + x0i + 1] += d * (a1 - a0);
                    for xi in x0i + 2..x1i - 1 {
                        self.a[ls + xi] += d * s;
                    }
                    let a2 = a1 + (x1i - x0i - 3) as f32 * s;
                    self.a[ls + x1i - 1] += d * (1.0 - a2 - am);
                }
                self.a[ls + x1i] += d * am;
            }
            x = xnext;
        }
    }

    /// Coverage 0…1 per pixel.
    fn coverage(&self) -> impl Iterator<Item = f32> + '_ {
        let mut acc = 0.0;
        self.a[..self.w * self.h].iter().map(move |v| {
            acc += v;
            acc.abs().min(1.0)
        })
    }
}

/// Outline sink placing one glyph: font units → pixels, curves flattened.
struct Pen<'a> {
    r: &'a mut Raster,
    scale: f32,
    /// Horizontal scale on top of `scale` (freeform width).
    sx: f32,
    ox: f32,
    oy: f32,
    start: (f32, f32),
    cur: (f32, f32),
}

impl Pen<'_> {
    fn pt(&self, x: f32, y: f32) -> (f32, f32) {
        (self.ox + x * self.scale * self.sx, self.oy - y * self.scale)
    }
    fn to(&mut self, p: (f32, f32)) {
        self.r.line(self.cur, p);
        self.cur = p;
    }
}

const CURVE_STEPS: usize = 10;

impl OutlineSink for Pen<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        let p = self.pt(x, y);
        self.start = p;
        self.cur = p;
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.pt(x, y);
        self.to(p);
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (p0, c, p1) = (self.cur, self.pt(cx, cy), self.pt(x, y));
        for i in 1..=CURVE_STEPS {
            let t = i as f32 / CURVE_STEPS as f32;
            let u = 1.0 - t;
            self.to((
                u * u * p0.0 + 2.0 * u * t * c.0 + t * t * p1.0,
                u * u * p0.1 + 2.0 * u * t * c.1 + t * t * p1.1,
            ));
        }
    }
    fn curve_to(&mut self, c1x: f32, c1y: f32, c2x: f32, c2y: f32, x: f32, y: f32) {
        let (p0, c1, c2, p1) = (
            self.cur,
            self.pt(c1x, c1y),
            self.pt(c2x, c2y),
            self.pt(x, y),
        );
        for i in 1..=CURVE_STEPS {
            let t = i as f32 / CURVE_STEPS as f32;
            let u = 1.0 - t;
            let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            self.to((
                a * p0.0 + b * c1.0 + c * c2.0 + d * p1.0,
                a * p0.1 + b * c1.1 + c * c2.1 + d * p1.1,
            ));
        }
    }
    fn close(&mut self) {
        let s = self.start;
        if s != self.cur {
            self.to(s);
        }
    }
}

// ── font name previews (the font picker) ────────────────────────────

/// Wakes the window when a font preview is ready.
static WAKER: std::sync::OnceLock<rune::Waker> = std::sync::OnceLock::new();

/// Let preview rendering wake the window (once, at start-up).
pub fn set_waker(w: rune::Waker) {
    let _ = WAKER.set(w);
}

type PreviewKey = (std::path::PathBuf, u32, [u8; 3]);

/// Font name previews: `None` = being drawn or not drawable.
static PREVIEWS: std::sync::Mutex<
    Option<std::collections::HashMap<PreviewKey, Option<rune::Pixels>>>,
> = std::sync::Mutex::new(None);
static PREVIEW_QUEUE: std::sync::Mutex<Vec<(FontEntry, [u8; 3])>> =
    std::sync::Mutex::new(Vec::new());
static PREVIEW_WORKER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Preview height in pixels (the list shows it at half: sharp on Retina).
pub const PREVIEW_PX: f32 = 40.0;

/// The font's name drawn in the font itself, in `color`, for the font
/// picker. `None` until it's ready (it's drawn on a background thread and
/// the window is woken), or when the font can't draw its own name.
pub fn font_preview(e: &FontEntry, color: [u8; 3]) -> Option<rune::Pixels> {
    let key = (e.path.clone(), e.face, color);
    {
        let mut m = PREVIEWS.lock().unwrap_or_else(|p| p.into_inner());
        let m = m.get_or_insert_with(Default::default);
        if let Some(v) = m.get(&key) {
            return v.clone();
        }
        m.insert(key, None);
    }
    PREVIEW_QUEUE
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .push((e.clone(), color));
    if !PREVIEW_WORKER.swap(true, std::sync::atomic::Ordering::AcqRel) {
        let _ = std::thread::Builder::new()
            .name("opendtf-font-previews".into())
            .spawn(preview_worker);
    }
    None
}

/// Font previews wake the window at most this often (a list of fonts
/// arrives as a few redraws, not one per font).
const PREVIEW_WAKE: std::time::Duration = std::time::Duration::from_millis(200);

fn preview_worker() {
    let mut woke: Option<std::time::Instant> = None;
    let mut unshown = false;
    loop {
        // Newest requests first: the rows on screen now.
        let next = PREVIEW_QUEUE
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .pop();
        let Some((e, color)) = next else {
            // Done for now: show what's still waiting.
            if std::mem::take(&mut unshown)
                && let Some(w) = WAKER.get()
            {
                w();
            }
            PREVIEW_WORKER.store(false, std::sync::atomic::Ordering::Release);
            // A request that raced the exit restarts the worker itself.
            if PREVIEW_QUEUE.lock().map(|q| q.is_empty()).unwrap_or(true)
                || PREVIEW_WORKER.swap(true, std::sync::atomic::Ordering::AcqRel)
            {
                return;
            }
            continue;
        };
        let px = draw_preview(&e, color);
        if let Some(m) = PREVIEWS.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
            m.insert((e.path.clone(), e.face, color), px);
        }
        unshown = true;
        if woke.is_none_or(|t| t.elapsed() >= PREVIEW_WAKE)
            && let Some(w) = WAKER.get()
        {
            woke = Some(std::time::Instant::now());
            unshown = false;
            w();
        }
    }
}

fn draw_preview(e: &FontEntry, color: [u8; 3]) -> Option<rune::Pixels> {
    let data = std::fs::read(&e.path).ok()?;
    let spec = TextSpec {
        text: e.name.clone(),
        color,
        // PREVIEW_PX tall lines: points at 72 dpi are pixels.
        size_pt: PREVIEW_PX * 0.8,
        ..TextSpec::default()
    };
    let c = coverage_face(&data, e.face, &spec, 72.0).ok()?;
    // A font without these letters (symbols, icons) draws boxes: skip it.
    if c.fill.iter().all(|&v| v == 0) {
        return None;
    }
    let img = compose(&c, color, color);
    Some(rune::Pixels::from_rgba(
        img.width(),
        img.height(),
        img.into_raw(),
    ))
}

/// Text is redrawn for print at this resolution at its physical size, so
/// it stays sharp at any size (the printer's grid is 720 × 1440 dpi).
pub const PRINT_TEXT_DPI: f32 = 600.0;

/// Largest text raster (pixels), so a huge size can't exhaust memory.
const MAX_TEXT_PX: usize = 150_000_000;

/// Rasterize `spec` at [`TEXT_DPI`] with a transparent background.
pub fn render(spec: &TextSpec) -> Result<RgbaImage, String> {
    render_at(spec, TEXT_DPI)
}

/// Rasterize `spec` at `dpi` (pixels per inch at the spec's point size).
///
/// The glyph coverage is cached per layout ([`LayoutKey`]: everything but
/// the colors), so a color change only recolors the cached coverage.
pub fn render_at(spec: &TextSpec, dpi: f32) -> Result<RgbaImage, String> {
    let path = spec
        .font_path()
        .ok_or("No system font found for the text tool.")?;
    let face = if spec.font_file.as_ref() == Some(&path) {
        spec.face
    } else {
        0
    };
    let key = LayoutKey::new(&path, face, spec, dpi);
    let cov = match cached_coverage(&key) {
        Some(c) => c,
        None => {
            let data = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let c = std::sync::Arc::new(coverage_face(&data, face, spec, dpi)?);
            store_coverage(key, c.clone());
            c
        }
    };
    Ok(compose(&cov, spec.color, spec.stroke_color))
}

/// Everything about a text raster except its colors.
#[derive(Debug, Clone, PartialEq)]
struct LayoutKey {
    path: std::path::PathBuf,
    face: u32,
    text: String,
    nums: [u32; 9],
}

impl LayoutKey {
    fn new(path: &std::path::Path, face: u32, spec: &TextSpec, dpi: f32) -> Self {
        Self {
            path: path.to_path_buf(),
            face,
            text: spec.text.clone(),
            nums: [
                spec.size_pt.to_bits(),
                dpi.to_bits(),
                spec.scale_x.to_bits(),
                spec.tracking.to_bits(),
                spec.line_height.to_bits(),
                spec.stroke_pt.to_bits(),
                spec.align as u32,
                spec.box_pt.map_or(u32::MAX, |b| b[0].to_bits()),
                spec.box_pt.map_or(u32::MAX, |b| b[1].to_bits()),
            ],
        }
    }
}

/// The last few layouts' coverage (newest first).
static COVERAGE: std::sync::Mutex<Vec<(LayoutKey, std::sync::Arc<Coverage>)>> =
    std::sync::Mutex::new(Vec::new());
#[cfg(not(test))]
const COVERAGE_KEEP: usize = 4;
/// Tests render text on many threads at once: room for all of them, so one
/// test's layout isn't pushed out between its two renders (the recolor test).
#[cfg(test)]
const COVERAGE_KEEP: usize = 256;

fn cached_coverage(key: &LayoutKey) -> Option<std::sync::Arc<Coverage>> {
    let mut c = COVERAGE.lock().unwrap_or_else(|p| p.into_inner());
    let i = c.iter().position(|(k, _)| k == key)?;
    let hit = c.remove(i);
    let cov = hit.1.clone();
    c.insert(0, hit);
    Some(cov)
}

fn store_coverage(key: LayoutKey, cov: std::sync::Arc<Coverage>) {
    let mut c = COVERAGE.lock().unwrap_or_else(|p| p.into_inner());
    c.retain(|(k, _)| k != &key);
    c.insert(0, (key, cov));
    c.truncate(COVERAGE_KEEP);
}

thread_local! {
    /// Glyph rasterizations run on this thread (tests check that a color
    /// change doesn't rasterize, and that the UI thread never does).
    static RASTERIZED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many times this thread has rasterized glyphs.
#[cfg(test)]
pub fn rasterized_here() -> usize {
    RASTERIZED.with(|c| c.get())
}

/// A text raster's coverage, cropped to the ink (plus a small margin):
/// the letters and, with an outline, the outline under them, 0–255.
#[derive(Debug, Clone)]
pub struct Coverage {
    pub w: usize,
    pub h: usize,
    fill: Vec<u8>,
    ring: Option<Vec<u8>>,
}

/// The letters in `color` over their outline in `stroke`.
pub fn compose(c: &Coverage, color: [u8; 3], stroke: [u8; 3]) -> RgbaImage {
    let ([cr, cg, cb], [sr, sg, sb]) = (color, stroke);
    let mut img = RgbaImage::new(c.w as u32, c.h as u32);
    for (i, p) in img.pixels_mut().enumerate() {
        let af = c.fill[i] as f32 / 255.0;
        let as_ = c.ring.as_ref().map_or(0.0, |r| r[i] as f32 / 255.0);
        // The letters over their outline.
        let a = af + as_ * (1.0 - af);
        if a <= 0.0 {
            // Clear pixels keep the letter color, so resampling never
            // darkens the edges.
            *p = Rgba([cr, cg, cb, 0]);
            continue;
        }
        let mix = |f: u8, o: u8| ((f as f32 * af + o as f32 * as_ * (1.0 - af)) / a).round() as u8;
        *p = Rgba([
            mix(cr, sr),
            mix(cg, sg),
            mix(cb, sb),
            (a * 255.0).round() as u8,
        ]);
    }
    img
}

/// As [`render`], with the font file's bytes.
#[cfg(test)]
pub fn render_with(data: &[u8], spec: &TextSpec) -> Result<RgbaImage, String> {
    render_face(data, 0, spec, TEXT_DPI)
}

/// Rasterize with face `face` of the font file `data` at `dpi`.
#[cfg(test)]
pub fn render_face(data: &[u8], face: u32, spec: &TextSpec, dpi: f32) -> Result<RgbaImage, String> {
    let c = coverage_face(data, face, spec, dpi)?;
    Ok(compose(&c, spec.color, spec.stroke_color))
}

/// Where every character of a text item sits, in pixels of its artwork
/// (the raster [`coverage_face`] draws, which is exactly `w` × `h`): for the
/// Text tool's caret, selection and clicks. Character indices count `char`s
/// of [`TextSpec::text`].
#[derive(Debug, Clone, PartialEq)]
pub struct TextLayout {
    pub w: usize,
    pub h: usize,
    /// The margin around the text block, across and down (pixels).
    pub pad: [f32; 2],
    pub lines: Vec<TextLine>,
}

/// One drawn line: characters `start..end` (a line break is not part of
/// any line), their left edges `xs` and the end of the last (`xs.len() ==
/// end - start + 1`), and the line's top and bottom.
#[derive(Debug, Clone, PartialEq)]
pub struct TextLine {
    pub start: usize,
    pub end: usize,
    pub xs: Vec<f32>,
    pub top: f32,
    pub bottom: f32,
    /// The baseline (where glyphs sit).
    pub base: f32,
}

impl TextLayout {
    /// The line the caret at character `c` is on: a caret at a soft wrap
    /// goes to the start of the next line, one at a line break stays at the
    /// end of its line.
    pub fn line_of(&self, c: usize) -> usize {
        let n = self.lines.len();
        for (i, l) in self.lines.iter().enumerate() {
            let wraps_here = i + 1 < n && self.lines[i + 1].start == l.end;
            if c >= l.start && (c < l.end || (c == l.end && !wraps_here)) {
                return i;
            }
        }
        // Past the end (or before the first line): the nearest line.
        if self.lines.first().is_some_and(|l| c < l.start) {
            0
        } else {
            n.saturating_sub(1)
        }
    }

    /// The caret at character `c`: its x, and the top and bottom of its line.
    pub fn caret(&self, c: usize) -> (f32, f32, f32) {
        let Some(l) = self.lines.get(self.line_of(c)) else {
            return (0.0, 0.0, 0.0);
        };
        let k = c.clamp(l.start, l.end) - l.start;
        (l.xs[k], l.top, l.bottom)
    }

    /// The character boundary nearest to `(x, y)` (image pixels).
    pub fn index_at(&self, x: f32, y: f32) -> usize {
        let Some(last) = self.lines.last() else {
            return 0;
        };
        let line = self.lines.iter().find(|l| y < l.bottom).unwrap_or(last);
        self.index_on(line, x)
    }

    /// The boundary of `line` nearest to `x`.
    pub fn index_on(&self, line: &TextLine, x: f32) -> usize {
        let k = line
            .xs
            .iter()
            .enumerate()
            .min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs()))
            .map_or(0, |(k, _)| k);
        line.start + k
    }
}

/// Metrics and glyphs [`coverage_face`] needs beyond [`TextLayout`].
struct Shaped {
    layout: TextLayout,
    /// Glyph and x of each drawn character, per line.
    glyphs: Vec<Vec<(rune_font::GlyphId, f32)>>,
    scale: f32,
    sx: f32,
    stroke: f32,
}

/// Lay out `spec` with `font` at `dpi`: lines (wrapped for box text),
/// character positions, the artwork size.
fn shape(font: &FontRef, spec: &TextSpec, dpi: f32) -> Result<Shaped, String> {
    let upem = font
        .head()
        .map_err(|e| format!("font: {e:?}"))?
        .units_per_em as f32;
    let hhea = font.hhea().map_err(|e| format!("font: {e:?}"))?;
    let cmap = font.cmap().map_err(|e| format!("font: {e:?}"))?;
    let hmtx = font.hmtx().map_err(|e| format!("font: {e:?}"))?;
    let px = spec.size_pt.clamp(4.0, 2000.0) / 72.0 * dpi.clamp(10.0, 2400.0);
    let scale = px / upem;
    let sx = if spec.scale_x.is_finite() {
        spec.scale_x.clamp(0.05, 20.0)
    } else {
        1.0
    };
    let asc = hhea.ascender as f32 * scale;
    let desc = -(hhea.descender as f32) * scale;
    let line_h = (asc + desc + hhea.line_gap as f32 * scale) * spec.line_height.clamp(0.3, 5.0);
    let track = spec.tracking.clamp(-500.0, 2000.0) / 1000.0 * px * sx;
    let stroke = (spec.stroke_pt.max(0.0) / 72.0 * dpi).min(px);
    // The margin: wider across when the letters are stretched.
    let pad_y = (px * 0.08).ceil() + 2.0 + stroke.ceil();
    let pad = (px * 0.08 * sx.max(1.0)).ceil() + 2.0 + stroke.ceil();
    // Points at the spec's size to pixels across (they stretch with the text).
    let pt_px = |pt: f32| pt.max(0.0) / 72.0 * dpi * sx;
    let wrap = spec.box_pt.map(|b| pt_px(b[0]).max(px));

    let chars: Vec<char> = spec.text.chars().collect();
    let glyph = |ch: char| {
        let g = cmap.map(ch).or_else(|| cmap.map('?'));
        let adv = g.map_or(0.0, |g| hmtx.advance(g).unwrap_or(0) as f32 * scale * sx);
        (g, adv)
    };
    let advs: Vec<(Option<rune_font::GlyphId>, f32)> = chars.iter().map(|&c| glyph(c)).collect();
    // Paragraphs at line breaks, each wrapped (box text) into lines.
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut ps = 0;
    for (i, &ch) in chars
        .iter()
        .enumerate()
        .chain(std::iter::once((chars.len(), &'\n')))
    {
        if ch != '\n' && i < chars.len() {
            continue;
        }
        let pe = i;
        match wrap {
            None => spans.push((ps, pe)),
            Some(limit) => {
                let mut ls = ps;
                loop {
                    let mut w = 0.0;
                    let mut brk = pe;
                    let mut last_space = None;
                    for j in ls..pe {
                        let add = advs[j].1 + if j > ls { track } else { 0.0 };
                        if chars[j] == ' ' {
                            last_space = Some(j);
                        }
                        if w + add > limit && j > ls && chars[j] != ' ' {
                            // Break after the last space, or inside a word
                            // too long for the box.
                            brk = last_space.map_or(j, |sp| sp + 1);
                            break;
                        }
                        w += add;
                    }
                    spans.push((ls, brk));
                    if brk >= pe {
                        break;
                    }
                    ls = brk;
                }
            }
        }
        ps = pe + 1;
    }
    // Boundaries along each line (from the line's own start).
    let runs: Vec<Vec<f32>> = spans
        .iter()
        .map(|&(a, b)| {
            let mut xs = vec![0.0];
            let mut x = 0.0;
            for (k, adv) in advs[a..b].iter().enumerate() {
                x += adv.1;
                xs.push(x);
                if a + k + 1 < b {
                    x += track;
                }
            }
            xs
        })
        .collect();
    // A line's width for alignment leaves out trailing spaces.
    let visible = |n: usize| {
        let (a, b) = spans[n];
        let mut e = b;
        while e > a && chars[e - 1] == ' ' {
            e -= 1;
        }
        runs[n][e - a]
    };
    let widths: Vec<f32> = (0..spans.len()).map(visible).collect();
    let block = wrap.unwrap_or_else(|| widths.iter().cloned().fold(0.0, f32::max));
    let content_h = (spans.len().saturating_sub(1)) as f32 * line_h + asc + desc;
    let min_h = spec.box_pt.map_or(0.0, |b| b[1].max(0.0) / 72.0 * dpi);
    let w = (block + 2.0 * pad).ceil() as usize;
    let h = (content_h.max(min_h) + 2.0 * pad_y).ceil() as usize;
    if w * h > MAX_TEXT_PX {
        return Err("That text is too large; lower the size.".into());
    }
    let mut lines = Vec::with_capacity(spans.len());
    let mut glyphs = Vec::with_capacity(spans.len());
    for (n, &(a, b)) in spans.iter().enumerate() {
        let ox = pad + spec.align.offset(block, widths[n]);
        let top = pad_y + n as f32 * line_h;
        let base = top + asc;
        let xs: Vec<f32> = runs[n].iter().map(|x| ox + x).collect();
        glyphs.push(
            (a..b)
                .filter_map(|j| advs[j].0.map(|g| (g, xs[j - a])))
                .collect(),
        );
        lines.push(TextLine {
            start: a,
            end: b,
            xs,
            top,
            bottom: base + desc,
            base,
        });
    }
    Ok(Shaped {
        layout: TextLayout {
            w: w.max(4),
            h: h.max(4),
            pad: [pad, pad_y],
            lines,
        },
        glyphs,
        scale,
        sx,
        stroke,
    })
}

/// The layout of `spec` at `dpi` with face `face` of `data`.
pub fn layout_face(
    data: &[u8],
    face: u32,
    spec: &TextSpec,
    dpi: f32,
) -> Result<TextLayout, String> {
    let font = FontRef::from_index(data, face).map_err(|e| format!("font: {e:?}"))?;
    Ok(shape(&font, spec, dpi)?.layout)
}

/// The layout of `spec` at `dpi` with its own font (the font file is read
/// once and kept), for the caret on the UI thread: no glyphs are drawn.
pub fn layout(spec: &TextSpec, dpi: f32) -> Result<TextLayout, String> {
    let path = spec
        .font_path()
        .ok_or("No system font found for the text tool.")?;
    let face = if spec.font_file.as_ref() == Some(&path) {
        spec.face
    } else {
        0
    };
    let data = font_bytes(&path)?;
    layout_face(&data, face, spec, dpi)
}

/// A font file's bytes, from a small cache.
fn font_bytes(path: &std::path::Path) -> Result<std::sync::Arc<Vec<u8>>, String> {
    static FILES: std::sync::Mutex<Vec<(std::path::PathBuf, std::sync::Arc<Vec<u8>>)>> =
        std::sync::Mutex::new(Vec::new());
    let mut f = FILES.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((_, d)) = f.iter().find(|(p, _)| p == path) {
        return Ok(d.clone());
    }
    let d =
        std::sync::Arc::new(std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?);
    f.insert(0, (path.to_path_buf(), d.clone()));
    f.truncate(4);
    Ok(d)
}

/// The glyph coverage of `spec` with face `face` of `data` at `dpi`: the
/// whole layout box ([`TextLayout::w`] × [`TextLayout::h`]), so the caret and
/// the artwork line up and the item doesn't shift as letters are typed.
/// Empty text is a clear box one line tall (the Text tool's new text).
pub fn coverage_face(
    data: &[u8],
    face: u32,
    spec: &TextSpec,
    dpi: f32,
) -> Result<Coverage, String> {
    RASTERIZED.with(|c| c.set(c.get() + 1));
    let font = FontRef::from_index(data, face).map_err(|e| format!("font: {e:?}"))?;
    let sh = shape(&font, spec, dpi)?;
    let mut r = Raster::new(sh.layout.w, sh.layout.h);
    let mut scratch = GlyphScratch::default();
    for (line, glyphs) in sh.layout.lines.iter().zip(&sh.glyphs) {
        for &(g, x) in glyphs {
            let mut pen = Pen {
                r: &mut r,
                scale: sh.scale,
                sx: sh.sx,
                ox: x,
                oy: line.base,
                start: (0.0, 0.0),
                cur: (0.0, 0.0),
            };
            // Glyphs without an outline (space) just advance.
            let _ = outline_glyph(&font, g, &[], &mut scratch, &mut pen);
        }
    }
    let fill: Vec<f32> = r.coverage().collect();
    let ring = (sh.stroke > 0.0).then(|| stroke_coverage(&fill, r.w, r.h, sh.stroke));
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Ok(Coverage {
        w: r.w,
        h: r.h,
        fill: fill.iter().map(|&v| q(v)).collect(),
        ring: ring.map(|r| r.iter().map(|&v| q(v)).collect()),
    })
}

/// Coverage of an outline `radius` pixels wide around the filled shape
/// (and under it): from the exact distance to the shape (a squared
/// Euclidean distance transform), antialiased over one pixel.
fn stroke_coverage(fill: &[f32], w: usize, h: usize, radius: f32) -> Vec<f32> {
    const INF: f32 = 1e20;
    let mut d: Vec<f32> = fill
        .iter()
        .map(|&a| if a >= 0.5 { 0.0 } else { INF })
        .collect();
    let mut f = vec![0f32; w.max(h)];
    let mut out = vec![0f32; w.max(h)];
    let mut v = vec![0usize; w.max(h)];
    let mut z = vec![0f32; w.max(h) + 1];
    // Felzenszwalb & Huttenlocher's 1D transform along columns, then rows.
    let mut pass = |get: &mut dyn FnMut(usize) -> f32, n: usize, out: &mut [f32]| {
        for (q, fq) in f.iter_mut().enumerate().take(n) {
            *fq = get(q);
        }
        let mut k = 0usize;
        v[0] = 0;
        z[0] = -INF;
        z[1] = INF;
        for q in 1..n {
            loop {
                let p = v[k];
                let s = ((f[q] + (q * q) as f32) - (f[p] + (p * p) as f32))
                    / (2.0 * (q as f32 - p as f32));
                if s <= z[k] && k > 0 {
                    k -= 1;
                    continue;
                }
                if s <= z[k] {
                    // k == 0: replace the first parabola.
                    v[0] = q;
                    z[1] = INF;
                    break;
                }
                k += 1;
                v[k] = q;
                z[k] = s;
                z[k + 1] = INF;
                break;
            }
        }
        k = 0;
        for (q, o) in out.iter_mut().enumerate().take(n) {
            while z[k + 1] < q as f32 {
                k += 1;
            }
            let p = v[k];
            *o = (q as f32 - p as f32).powi(2) + f[p];
        }
    };
    for x in 0..w {
        pass(&mut |y| d[y * w + x], h, &mut out);
        for y in 0..h {
            d[y * w + x] = out[y];
        }
    }
    for y in 0..h {
        pass(&mut |x| d[y * w + x], w, &mut out);
        d[y * w..y * w + w].copy_from_slice(&out[..w]);
    }
    d.iter()
        .zip(fill)
        .map(|(&dd, &a)| {
            let ring = (radius + 0.5 - dd.sqrt()).clamp(0.0, 1.0);
            ring.max(a.clamp(0.0, 1.0))
        })
        .collect()
}

/// The horizontal scale that makes `spec`'s text fill a `w_mm` × `h_mm` box
/// (its inked area, at any font), measured at a draft resolution.
pub fn fit_scale_x(spec: &TextSpec, w_mm: f32, h_mm: f32) -> Result<f32, String> {
    let probe = TextSpec {
        scale_x: 1.0,
        ..spec.clone()
    };
    let img = render_at(&probe, 150.0)?;
    let (iw, ih) = (img.width() as f32, img.height() as f32);
    if iw <= 0.0 || ih <= 0.0 || w_mm <= 0.0 || h_mm <= 0.0 {
        return Err("Fit box: give a width and a height.".into());
    }
    Ok(((w_mm / h_mm) / (iw / ih)).clamp(0.05, 20.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_alignment_offsets() {
        // A 100-wide block, a 40-wide line.
        assert_eq!(TextAlign::Left.offset(100.0, 40.0), 0.0);
        assert_eq!(TextAlign::Center.offset(100.0, 40.0), 30.0);
        assert_eq!(TextAlign::Right.offset(100.0, 40.0), 60.0);
        // The longest line starts at 0 whatever the alignment.
        for a in TextAlign::ALL {
            assert_eq!(a.offset(100.0, 100.0), 0.0);
        }
    }

    #[test]
    fn aligned_lines_move_the_short_line() {
        // Draw "WWWW\nI" left and right aligned: the short line's ink is at
        // the left edge in one and the right edge in the other.
        let base = TextSpec {
            text: "WWWW\nI".into(),
            size_pt: 24.0,
            color: [0, 0, 0],
            ..TextSpec::default()
        };
        let Ok(left) = render_at(
            &TextSpec {
                align: TextAlign::Left,
                ..base.clone()
            },
            72.0,
        ) else {
            return; // no system font here
        };
        let right = render_at(
            &TextSpec {
                align: TextAlign::Right,
                ..base
            },
            72.0,
        )
        .unwrap();
        // Columns with ink in the bottom quarter (the "I" line).
        let ink_cols = |img: &RgbaImage| -> (u32, u32) {
            let (w, h) = img.dimensions();
            let mut xs = (w, 0);
            for y in h * 3 / 4..h {
                for x in 0..w {
                    if img.get_pixel(x, y).0[3] > 128 {
                        xs = (xs.0.min(x), xs.1.max(x));
                    }
                }
            }
            xs
        };
        let (l0, _) = ink_cols(&left);
        let (_, r1) = ink_cols(&right);
        let w = left.width();
        assert!(
            l0 < w / 4,
            "left aligned: the I is at the left ({l0} of {w})"
        );
        assert!(
            r1 > w * 3 / 4,
            "right aligned: the I is at the right ({r1} of {w})"
        );
    }

    #[test]
    fn a_color_change_recolors_without_rasterizing() {
        if font_file(1).is_none() {
            eprintln!("no system font; skipped");
            return;
        }
        let spec = TextSpec {
            text: "RECOLOR".into(),
            stroke_pt: 3.0,
            ..TextSpec::default()
        };
        let a = render_at(&spec, 300.0).unwrap();
        let n = rasterized_here();
        let red = TextSpec {
            color: [255, 0, 0],
            stroke_color: [0, 0, 255],
            ..spec.clone()
        };
        let b = render_at(&red, 300.0).unwrap();
        assert_eq!(rasterized_here(), n, "a new color reuses the coverage");
        assert_eq!(a.dimensions(), b.dimensions());
        // Same shape: identical alpha everywhere.
        assert!(a.pixels().zip(b.pixels()).all(|(p, q)| p.0[3] == q.0[3]));
        assert!(b.pixels().any(|p| p.0 == [255, 0, 0, 255]));
        // Anything else (the text) draws again.
        render_at(
            &TextSpec {
                text: "RECOLOR!".into(),
                ..red
            },
            300.0,
        )
        .unwrap();
        assert_eq!(rasterized_here(), n + 1);
    }

    fn sample_font() -> Option<Vec<u8>> {
        std::fs::read(font_file(1)?).ok()
    }

    #[test]
    fn tracking_line_height_and_scale_change_the_layout() {
        let Some(data) = sample_font() else {
            eprintln!("no system font; skipped");
            return;
        };
        let base = TextSpec {
            text: "HELLO".into(),
            size_pt: 36.0,
            ..Default::default()
        };
        let plain = render_with(&data, &base).unwrap();
        let wide = render_with(
            &data,
            &TextSpec {
                tracking: 300.0,
                ..base.clone()
            },
        )
        .unwrap();
        assert!(
            wide.width() > plain.width() + 100,
            "{} vs {}",
            wide.width(),
            plain.width()
        );
        assert!(wide.height().abs_diff(plain.height()) <= 2);
        let two = TextSpec {
            text: "A\nB".into(),
            ..base.clone()
        };
        let tall = render_with(
            &data,
            &TextSpec {
                line_height: 2.0,
                ..two.clone()
            },
        )
        .unwrap();
        let normal = render_with(&data, &two).unwrap();
        assert!(tall.height() > normal.height() + 60);
        let stretched = render_with(
            &data,
            &TextSpec {
                scale_x: 2.0,
                ..base.clone()
            },
        )
        .unwrap();
        let ratio = stretched.width() as f32 / plain.width() as f32;
        assert!((ratio - 2.0).abs() < 0.15, "{ratio}");
        assert!(stretched.height().abs_diff(plain.height()) <= 2);
    }

    #[test]
    fn fit_box_gives_the_box_proportions() {
        let Some(path) = font_file(1) else {
            eprintln!("no system font; skipped");
            return;
        };
        let spec = TextSpec {
            text: "PEACE LOVE".into(),
            font_file: Some(path),
            ..Default::default()
        };
        // 8 in × 2 in: four times as wide as tall.
        let k = fit_scale_x(&spec, 203.2, 50.8).unwrap();
        let img = render_at(
            &TextSpec {
                scale_x: k,
                ..spec.clone()
            },
            150.0,
        )
        .unwrap();
        let aspect = img.width() as f32 / img.height() as f32;
        assert!((aspect - 4.0).abs() < 0.12, "{aspect}");
    }

    #[test]
    fn outline_surrounds_the_letters() {
        let Some(data) = sample_font() else {
            eprintln!("no system font; skipped");
            return;
        };
        let base = TextSpec {
            text: "O".into(),
            size_pt: 48.0,
            color: [255, 255, 255],
            ..Default::default()
        };
        let plain = render_with(&data, &base).unwrap();
        let lined = render_with(
            &data,
            &TextSpec {
                stroke_pt: 3.0,
                stroke_color: [255, 0, 0],
                ..base.clone()
            },
        )
        .unwrap();
        let inked = |i: &RgbaImage| i.pixels().filter(|p| p.0[3] > 128).count();
        assert!(inked(&lined) > inked(&plain) + 500);
        assert!(lined.width() > plain.width());
        // Both colors are there: white letters, red outline.
        assert!(lined.pixels().any(|p| p.0 == [255, 255, 255, 255]));
        assert!(lined.pixels().any(|p| p.0 == [255, 0, 0, 255]));
    }

    #[test]
    fn distance_outline_is_round() {
        // A single dot grows into a disk of the stroke radius.
        let (w, h) = (21, 21);
        let mut fill = vec![0f32; w * h];
        fill[10 * w + 10] = 1.0;
        let ring = stroke_coverage(&fill, w, h, 5.0);
        assert!(ring[10 * w + 15] > 0.4 && ring[10 * w + 17] == 0.0);
        assert!(ring[15 * w + 10] > 0.4);
        assert!(
            ring[(10 + 4) * w + 10 + 4] == 0.0,
            "corner beyond the radius"
        );
    }

    #[test]
    fn installed_fonts_are_found_and_searchable() {
        let Some(path) = font_file(1) else {
            eprintln!("no system font; skipped");
            return;
        };
        let dir = std::env::temp_dir().join(format!("opendtf-fonts-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::copy(&path, dir.join("sub/Sample.ttf")).unwrap();
        std::fs::write(dir.join("broken.ttf"), b"not a font").unwrap();
        let found = scan_fonts(std::slice::from_ref(&dir));
        assert_eq!(found.len(), 1, "{found:?}");
        let name = found[0].name.clone();
        assert!(!name.is_empty());
        let first = name.split_whitespace().next().unwrap().to_lowercase();
        assert_eq!(crate::fontpick::rows(&found, &[], &first).len(), 1);
        assert!(crate::fontpick::rows(&found, &[], "zzzz-no-such-font").is_empty());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn rasterizer_fills_a_square() {
        let mut r = Raster::new(12, 12);
        let sq = [
            (2.0, 2.0),
            (10.0, 2.0),
            (10.0, 10.0),
            (2.0, 10.0),
            (2.0, 2.0),
        ];
        for w in sq.windows(2) {
            r.line(w[0], w[1]);
        }
        let cov: Vec<f32> = r.coverage().collect();
        assert!((cov[5 * 12 + 5] - 1.0).abs() < 1e-3);
        assert!(cov[12].abs() < 1e-3);
        let total: f32 = cov.iter().sum();
        assert!((total - 64.0).abs() < 0.5, "{total}");
    }

    #[test]
    fn renders_text_in_a_system_font_when_there_is_one() {
        let Some(path) = font_file(1) else {
            eprintln!("no system font; skipped");
            return;
        };
        let data = std::fs::read(path).unwrap();
        let spec = TextSpec {
            text: "HI".into(),
            size_pt: 36.0,
            color: [255, 0, 0],
            ..Default::default()
        };
        let img = render_with(&data, &spec).unwrap();
        // 36 pt at 300 dpi is 150 px: two capitals are wider than tall-ish.
        assert!(
            img.height() > 80 && img.height() < 200,
            "{:?}",
            img.dimensions()
        );
        assert!(img.width() > img.height() / 2);
        let solid = img.pixels().filter(|p| p.0[3] == 255).count();
        let clear = img.pixels().filter(|p| p.0[3] == 0).count();
        assert!(solid > 1000 && clear > 1000, "{solid} solid, {clear} clear");
        assert!(img.pixels().all(|p| p.0[..3] == [255, 0, 0]));
        // Whitespace (the Text tool's new, still empty text) is a clear box
        // one line tall.
        let blank = render_with(
            &data,
            &TextSpec {
                text: " ".into(),
                ..spec.clone()
            },
        )
        .unwrap();
        assert!(blank.pixels().all(|p| p.0[3] == 0));
        assert!(blank.height() > 80, "{:?}", blank.dimensions());
    }

    #[test]
    fn box_text_wraps_at_the_box_and_lines_up() {
        let Some(path) = font_file(1) else {
            eprintln!("no system font; skipped");
            return;
        };
        let data = std::fs::read(path).unwrap();
        let base = TextSpec {
            text: "PEACE LOVE STITCH".into(),
            size_pt: 36.0,
            align: TextAlign::Left,
            ..TextSpec::default()
        };
        let one = layout_face(&data, 0, &base, 72.0).unwrap();
        assert_eq!(one.lines.len(), 1);
        let line_w = one.lines[0].xs.last().unwrap() - one.lines[0].xs[0];
        // A box a little wider than "PEACE LOVE": two lines, broken at a space.
        let boxed = TextSpec {
            box_pt: Some([line_w * 0.7, 10.0]),
            ..base.clone()
        };
        let l = layout_face(&data, 0, &boxed, 72.0).unwrap();
        assert!(l.lines.len() >= 2, "{:?}", l.lines);
        let chars: Vec<char> = base.text.chars().collect();
        assert_eq!(chars[l.lines[1].start - 1], ' ', "breaks after a space");
        // Every line fits the box; the artwork is the box plus its margin.
        let wrap = line_w * 0.7;
        for line in &l.lines {
            let mut e = line.end;
            while e > line.start && chars[e - 1] == ' ' {
                e -= 1;
            }
            assert!(line.xs[e - line.start] - line.xs[0] <= wrap + 0.5);
        }
        assert_eq!(l.w, (wrap + 2.0 * l.pad[0]).ceil() as usize);
        // Right aligned: each line ends at the box's right edge.
        let right = layout_face(
            &data,
            0,
            &TextSpec {
                align: TextAlign::Right,
                ..boxed.clone()
            },
            72.0,
        )
        .unwrap();
        let end = |line: &TextLine| {
            let mut e = line.end;
            while e > line.start && chars[e - 1] == ' ' {
                e -= 1;
            }
            line.xs[e - line.start]
        };
        for line in &right.lines {
            assert!((end(line) - (right.pad[0] + wrap)).abs() < 0.5);
        }
        // A word longer than the box is broken inside it.
        let long = layout_face(
            &data,
            0,
            &TextSpec {
                text: "WWWWWWWWWW".into(),
                box_pt: Some([line_w * 0.2, 0.0]),
                ..base.clone()
            },
            72.0,
        )
        .unwrap();
        assert!(long.lines.len() >= 2);
        // The box is at least as tall as asked.
        let tall = layout_face(
            &data,
            0,
            &TextSpec {
                box_pt: Some([line_w * 2.0, 400.0]),
                ..base.clone()
            },
            72.0,
        )
        .unwrap();
        assert!(tall.h as f32 >= 400.0);
        // The caret walks the characters; a click finds them back.
        let (x3, top, bottom) = one.caret(3);
        assert!(x3 > one.lines[0].xs[0] && bottom > top);
        assert_eq!(one.index_at(x3 + 0.1, (top + bottom) / 2.0), 3);
    }

    #[test]
    fn new_text_starts_empty() {
        assert_eq!(TextSpec::default().text, "");
    }

    #[test]
    fn old_projects_load_as_point_text() {
        let spec: TextSpec = serde_json::from_str(r#"{"text": "Hi", "size_pt": 24.0}"#).unwrap();
        assert_eq!(spec.box_pt, None);
    }
}
