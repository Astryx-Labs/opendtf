//! Non-destructive photo edits. An app keeps the loaded artwork untouched and
//! an [`Edits`] stack; [`apply`] turns the two into the working image that the
//! preview and the print both use.
//!
//! Order: upscale → orientation (rotate, flip) → crop → denoise → tone and
//! color → invert → color replace → sharpen → background removal → edge
//! choke → edge feather → solid edges → garment knockout.
//!
//! Point operations (levels, exposure, white balance, brightness, contrast,
//! gamma, curves, saturation, vibrance, hue, invert) run as one fused pass:
//! tone curves are 256-entry tables and the pass is split across threads by
//! rows. A display-size proxy runs the same stack with [`apply_scaled`]
//! (pixel sizes follow the proxy), so live slider drags stay interactive on
//! large photos.

use image::{RgbaImage, imageops};

pub use crate::filters::{ColorReplace, Denoise, Upscale};
pub use crate::tone::{CURVE_MAX, Curve, Levels};

/// Tone and color adjustments. Every field at its default leaves the image
/// unchanged.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(default)
)]
pub struct Adjust {
    /// Exposure in stops, −3…+3.
    pub exposure: f32,
    /// −100…+100.
    pub brightness: f32,
    /// −100…+100.
    pub contrast: f32,
    /// −100…+100 (−100 = grayscale).
    pub saturation: f32,
    /// −100…+100: saturation that spares already-saturated colors.
    pub vibrance: f32,
    /// Hue rotation in degrees, −180…+180.
    pub hue: f32,
    /// Midtone gamma, 0.2…3 (1 = none; above 1 brightens).
    pub gamma: f32,
    /// Legacy input black point, 0…254 (the old Black point slider). Still
    /// honored: it maps onto the master [`Levels`] (see
    /// [`Adjust::migrate_legacy`]); new edits use `levels`.
    pub black: f32,
    /// Legacy input white point, 1…255 (see `black`).
    pub white: f32,
    /// Levels: master (RGB), then red, green, blue.
    pub levels: [Levels; 4],
    /// Tone curves: master (RGB), then red, green, blue.
    pub curves: [Curve; 4],
    /// Warm (+) / cool (−), −100…+100.
    pub temperature: f32,
    /// Magenta (+) / green (−), −100…+100.
    pub tint: f32,
    /// Unsharp mask amount in percent, 0…300.
    pub sharpen: f32,
    /// Unsharp mask radius in pixels, 0.5…5.
    pub radius: f32,
}

impl Default for Adjust {
    fn default() -> Self {
        Self {
            exposure: 0.0,
            brightness: 0.0,
            contrast: 0.0,
            saturation: 0.0,
            vibrance: 0.0,
            hue: 0.0,
            gamma: 1.0,
            black: 0.0,
            white: 255.0,
            temperature: 0.0,
            tint: 0.0,
            sharpen: 0.0,
            radius: 1.0,
            levels: [Levels::default(); 4],
            curves: [Curve::default(); 4],
        }
    }
}

impl Adjust {
    pub fn is_identity(&self) -> bool {
        let d = Self::default();
        Self {
            radius: d.radius,
            ..*self
        } == d
    }
    /// Move the legacy black / white points into the master levels (when
    /// those are untouched) and clear them. Old edit stacks made before
    /// Levels existed come out the same.
    pub fn migrate_legacy(&mut self) {
        if self.black == 0.0 && self.white == 255.0 {
            return;
        }
        let m = &mut self.levels[0];
        if m.in_black == 0.0 && m.in_white == 255.0 {
            m.in_black = self.black;
            m.in_white = self.white;
        } else {
            // Both set: the tighter range wins on each end.
            m.in_black = m.in_black.max(self.black);
            m.in_white = m.in_white.min(self.white);
        }
        self.black = 0.0;
        self.white = 255.0;
    }

    /// `self` with [`Adjust::migrate_legacy`] applied.
    pub fn migrated(&self) -> Adjust {
        let mut a = *self;
        a.migrate_legacy();
        a
    }

    fn tone_identity(&self) -> bool {
        self.levels.iter().all(Levels::is_identity)
            && self.curves.iter().all(Curve::is_identity)
            && self.exposure == 0.0
            && self.brightness == 0.0
            && self.contrast == 0.0
            && self.gamma == 1.0
            && self.black == 0.0
            && self.white == 255.0
            && self.temperature == 0.0
            && self.tint == 0.0
    }
    fn color_identity(&self) -> bool {
        self.saturation == 0.0 && self.vibrance == 0.0 && self.hue == 0.0
    }
}

/// How background removal finds the pixels to clear.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "lowercase")
)]
pub enum BgMode {
    /// Every pixel close to the color, anywhere in the image.
    Global,
    /// Only pixels connected to the seed (or to the image border without one).
    Flood,
}

/// One cleared area of background removal: the color it clears, how close
/// a pixel must be, and where it was clicked. Several areas make one cutout
/// ([`RemoveBg`]).
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(default)
)]
pub struct BgArea {
    pub color: [u8; 3],
    /// Color distance in percent of the RGB cube diagonal, 0…100.
    pub tolerance: f32,
    pub mode: BgMode,
    /// Flood seed, normalized to the cropped image (0…1). `None` floods
    /// from every matching border pixel.
    pub seed: Option<[f32; 2]>,
}

impl Default for BgArea {
    fn default() -> Self {
        Self {
            color: [255, 255, 255],
            tolerance: 12.0,
            mode: BgMode::Flood,
            seed: None,
        }
    }
}

/// Most areas one design's background removal keeps.
pub const MAX_BG_AREAS: usize = 8;

/// Background removal: the union of up to [`MAX_BG_AREAS`] cleared areas,
/// each with its own color, tolerance, mode and click point. Always at
/// least one area (no removal is `Edits::remove_bg == None`).
///
/// Project files: the first area is written as the flat `color`,
/// `tolerance`, `mode` and `seed` fields of the one-area format older
/// versions read and write; `areas` lists every area when there are more.
/// An old file (flat fields only) loads as one area.
#[derive(Debug, Clone, Copy)]
pub struct RemoveBg {
    areas: [BgArea; MAX_BG_AREAS],
    len: u8,
}

impl Default for RemoveBg {
    fn default() -> Self {
        Self::one(BgArea::default())
    }
}

impl PartialEq for RemoveBg {
    fn eq(&self, o: &Self) -> bool {
        self.areas() == o.areas()
    }
}

impl From<BgArea> for RemoveBg {
    fn from(a: BgArea) -> Self {
        Self::one(a)
    }
}

impl RemoveBg {
    /// One area.
    pub fn one(a: BgArea) -> Self {
        let mut areas = [BgArea::default(); MAX_BG_AREAS];
        areas[0] = a;
        Self { areas, len: 1 }
    }

    /// The areas from a list: `None` when it is empty; past
    /// [`MAX_BG_AREAS`] the rest are dropped.
    pub fn from_areas(list: &[BgArea]) -> Option<Self> {
        let (first, rest) = list.split_first()?;
        let mut r = Self::one(*first);
        for a in rest {
            r.push(*a);
        }
        Some(r)
    }

    pub fn areas(&self) -> &[BgArea] {
        &self.areas[..self.len as usize]
    }

    pub fn areas_mut(&mut self) -> &mut [BgArea] {
        &mut self.areas[..self.len as usize]
    }

    /// The first area (an old project's only one).
    pub fn first(&self) -> &BgArea {
        &self.areas[0]
    }

    pub fn len(&self) -> usize {
        self.len as usize
    }

    /// Never: there is always one area. (For the `len` lint.)
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn is_full(&self) -> bool {
        self.len() >= MAX_BG_AREAS
    }

    pub fn get(&self, i: usize) -> Option<&BgArea> {
        self.areas().get(i)
    }

    pub fn get_mut(&mut self, i: usize) -> Option<&mut BgArea> {
        self.areas_mut().get_mut(i)
    }

    /// Add an area: its index, or `None` when full.
    pub fn push(&mut self, a: BgArea) -> Option<usize> {
        if self.is_full() {
            return None;
        }
        let i = self.len();
        self.areas[i] = a;
        self.len += 1;
        Some(i)
    }

    /// Remove area `i`. `None` when it was the last one (no removal left).
    pub fn without(&self, i: usize) -> Option<Self> {
        if i >= self.len() {
            return Some(*self);
        }
        let mut list: Vec<BgArea> = self.areas().to_vec();
        list.remove(i);
        Self::from_areas(&list)
    }
}

#[cfg(feature = "serde")]
#[derive(serde::Serialize)]
struct RemoveBgOut<'a> {
    color: [u8; 3],
    tolerance: f32,
    mode: BgMode,
    seed: Option<[f32; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    areas: Option<&'a [BgArea]>,
}

#[cfg(feature = "serde")]
impl serde::Serialize for RemoveBg {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let a = self.first();
        RemoveBgOut {
            color: a.color,
            tolerance: a.tolerance,
            mode: a.mode,
            seed: a.seed,
            areas: (self.len() > 1).then(|| self.areas()),
        }
        .serialize(s)
    }
}

#[cfg(feature = "serde")]
#[derive(serde::Deserialize)]
struct RemoveBgIn {
    color: Option<[u8; 3]>,
    tolerance: Option<f32>,
    mode: Option<BgMode>,
    #[serde(default)]
    seed: Option<[f32; 2]>,
    #[serde(default)]
    areas: Vec<BgArea>,
}

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for RemoveBg {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let w = RemoveBgIn::deserialize(d)?;
        if let Some(r) = Self::from_areas(&w.areas) {
            return Ok(r);
        }
        let def = BgArea::default();
        Ok(Self::one(BgArea {
            color: w.color.unwrap_or(def.color),
            tolerance: w.tolerance.unwrap_or(def.tolerance),
            mode: w.mode.unwrap_or(def.mode),
            seed: w.seed,
        }))
    }
}

/// The whole edit stack of one item.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(default)
)]
pub struct Edits {
    /// Enlarge low-dpi artwork first (full resolution; the proxy simulates it).
    pub upscale: Option<Upscale>,
    /// Edge-preserving noise reduction (after the crop).
    pub denoise: Option<Denoise>,
    /// Replace one color (after the tone and color edits).
    pub color_replace: Option<ColorReplace>,
    /// Clockwise quarter turns, applied before the flips.
    pub quarter_turns: u8,
    pub flip_h: bool,
    pub flip_v: bool,
    /// Crop `[x, y, w, h]`, normalized to the oriented image.
    pub crop: Option<[f32; 4]>,
    /// Freeform size: the height is scaled by this relative to the width
    /// (after the crop), so the artwork fills a box of any proportions.
    /// `None` = the artwork's own proportions.
    pub stretch: Option<f32>,
    pub adjust: Adjust,
    pub invert: bool,
    pub remove_bg: Option<RemoveBg>,
    /// Shrink the opaque area by this many pixels.
    pub choke_px: u32,
    /// Soften the opaque area's edge over this many pixels (inward only).
    pub feather_px: f32,
    /// Solid edges: alpha at or above this cutoff becomes opaque, below it
    /// clear (after choke and feather). DTF can't print partial
    /// transparency: a soft shadow or glow gets thin, scattered white (and
    /// powder) instead, a speckled halo around the art.
    pub solid_edges: Option<u8>,
    /// Garment knockout: the parts that match the shirt color are removed,
    /// fading through halftone dots ([`crate::knockout`]). Runs last, so the
    /// result is fully opaque or fully clear.
    pub knockout: Option<crate::knockout::Knockout>,
    /// How new pixels are made: in the upscale and in the print step
    /// ([`crate::resample::Method`]; Automatic by default).
    pub method: crate::resample::Method,
}

/// The default solid-edges cutoff: 50 % alpha.
pub const SOLID_EDGE_CUTOFF: u8 = 128;

impl Edits {
    pub fn is_identity(&self) -> bool {
        *self == Self::default()
    }

    /// Rotate 90° clockwise, keeping any crop on the same part of the art.
    pub fn rotate_cw(&mut self) {
        self.quarter_turns = (self.quarter_turns + 1) % 4;
        // The pipeline rotates first, then flips: R∘F_h = F_v∘R.
        std::mem::swap(&mut self.flip_h, &mut self.flip_v);
        if let Some([x, y, w, h]) = self.crop {
            self.crop = Some([1.0 - y - h, x, h, w]);
        }
    }

    pub fn flip_horizontal(&mut self) {
        self.flip_h = !self.flip_h;
        if let Some(c) = &mut self.crop {
            c[0] = 1.0 - c[0] - c[2];
        }
    }

    pub fn flip_vertical(&mut self) {
        self.flip_v = !self.flip_v;
        if let Some(c) = &mut self.crop {
            c[1] = 1.0 - c[1] - c[3];
        }
    }

    /// Crop further: `r` is normalized to the currently cropped image.
    pub fn crop_within(&mut self, r: [f32; 4]) {
        let [cx, cy, cw, ch] = self.crop.unwrap_or([0.0, 0.0, 1.0, 1.0]);
        let full = [cx + r[0] * cw, cy + r[1] * ch, r[2] * cw, r[3] * ch];
        self.crop = if full == [0.0, 0.0, 1.0, 1.0] {
            None
        } else {
            Some(full)
        };
    }
}

/// The orientation and crop of `e` (no tone edits) applied to a single
/// channel that rides along with the artwork, such as a spot white plane, so
/// it stays registered with the working image.
pub fn apply_geometry_gray(src: &image::GrayImage, e: &Edits) -> image::GrayImage {
    let mut img = match e.quarter_turns % 4 {
        1 => imageops::rotate90(src),
        2 => imageops::rotate180(src),
        3 => imageops::rotate270(src),
        _ => src.clone(),
    };
    if e.flip_h {
        imageops::flip_horizontal_in_place(&mut img);
    }
    if e.flip_v {
        imageops::flip_vertical_in_place(&mut img);
    }
    if let Some(r) = e.crop
        && img.width() > 0
        && img.height() > 0
    {
        let [x, y, w, h] = crop_px(img.width(), img.height(), r);
        img = imageops::crop_imm(&img, x, y, w, h).to_image();
    }
    img
}

/// The working image: `src` with `e` applied.
pub fn apply(src: &RgbaImage, e: &Edits) -> RgbaImage {
    let up;
    let src = match &e.upscale {
        Some(u) if u.factor > 1.0 => {
            up = crate::filters::upscale_with(src, u, e.method.resolve(src));
            &up
        }
        _ => src,
    };
    apply_after_upscale(src, e)
}

/// Scale the height by `r` relative to the width (freeform size). Ratios
/// within 0.1 % of 1 leave the image as is.
pub fn stretch(img: &RgbaImage, r: f32) -> RgbaImage {
    let (w, h) = img.dimensions();
    if !(r.is_finite() && r > 0.0) || (r - 1.0).abs() < 1e-3 || w == 0 || h == 0 {
        return img.clone();
    }
    let nh = ((h as f32 * r).round() as u32).clamp(1, 60_000);
    crate::filters::resize_premultiplied(img, w, nh)
}

/// Largest side the proxy grows to when it simulates an upscale.
pub const PROXY_UPSCALE_MAX: u32 = 1600;

/// The edit stack on a display proxy: `proxy` is the source scaled by `k`.
/// Pixel-sized settings follow the proxy. An upscale enlarges the proxy
/// only up to [`PROXY_UPSCALE_MAX`] (the screen can't show more), then its
/// smoothing and sharpening run at the proxy's scale, so the proxy looks
/// like the full-resolution result.
pub fn apply_scaled(proxy: &RgbaImage, e: &Edits, k: f32) -> RgbaImage {
    let Some(u) = e.upscale.filter(|u| u.factor > 1.0) else {
        return apply(proxy, &e.scaled(k));
    };
    let f = u.factor.clamp(1.0, crate::filters::UPSCALE_MAX);
    let fp = proxy_upscale(proxy, f);
    let (nw, nh) = (
        ((proxy.width() as f32 * fp).round() as u32).max(1),
        ((proxy.height() as f32 * fp).round() as u32).max(1),
    );
    // Proxy pixels per working-image pixel.
    let kp = k * fp / f;
    use crate::resample::Method;
    let img = match e.method.resolve(proxy) {
        Method::Automatic | Method::PreserveDetails => {
            let src;
            let p = if u.reduce_noise > 0.0 {
                src = crate::filters::denoise(
                    proxy,
                    &crate::filters::Denoise {
                        strength: u.reduce_noise.clamp(0.0, 100.0),
                        radius: (crate::filters::Denoise::default().radius * k).max(0.6),
                    },
                );
                &src
            } else {
                proxy
            };
            let mut img = crate::filters::resize_premultiplied(p, nw, nh);
            crate::filters::upscale_finish(&mut img, &u, f, kp);
            img
        }
        Method::Nearest => imageops::resize(proxy, nw, nh, imageops::FilterType::Nearest),
        Method::Bilinear => {
            crate::filters::resize_filter(proxy, nw, nh, imageops::FilterType::Triangle)
        }
        Method::Smooth => {
            crate::filters::resize_filter(proxy, nw, nh, imageops::FilterType::CatmullRom)
        }
        Method::Lanczos => crate::filters::resize_premultiplied(proxy, nw, nh),
        Method::Sharp => {
            let mut img = crate::filters::resize_premultiplied(proxy, nw, nh);
            crate::filters::sharpen_after(&mut img, crate::filters::SHARP_AMOUNT, f, kp);
            img
        }
    };
    let rest = Edits {
        upscale: None,
        ..e.scaled(kp)
    };
    apply_after_upscale(&img, &rest)
}

/// The proxy's own enlargement for an upscale of `f`: up to `f`, within the
/// display cap.
fn proxy_upscale(proxy: &RgbaImage, f: f32) -> f32 {
    let long = proxy.width().max(proxy.height()).max(1) as f32;
    f.min((PROXY_UPSCALE_MAX as f32 / long).max(1.0))
}

/// Pixels of [`apply_scaled`]'s result per pixel of the full-resolution
/// [`apply`] result, for a proxy that is the source scaled by `k`. Effects
/// that run after the edit stack (the artistic halftone) scale their pixel
/// sizes by this, as the stack's own settings do.
pub fn proxy_factor(proxy: &RgbaImage, e: &Edits, k: f32) -> f32 {
    match e.upscale.filter(|u| u.factor > 1.0) {
        Some(u) => {
            let f = u.factor.clamp(1.0, crate::filters::UPSCALE_MAX);
            k * proxy_upscale(proxy, f) / f
        }
        None => k,
    }
}

fn apply_after_upscale(src: &RgbaImage, e: &Edits) -> RgbaImage {
    let mut img = match e.quarter_turns % 4 {
        1 => imageops::rotate90(src),
        2 => imageops::rotate180(src),
        3 => imageops::rotate270(src),
        _ => src.clone(),
    };
    if e.flip_h {
        imageops::flip_horizontal_in_place(&mut img);
    }
    if e.flip_v {
        imageops::flip_vertical_in_place(&mut img);
    }
    if let Some(r) = e.crop {
        img = crop(&img, r);
    }
    if let Some(r) = e.stretch {
        img = stretch(&img, r);
    }
    if let Some(d) = &e.denoise {
        img = crate::filters::denoise(&img, d);
    }
    // Invert commutes with the unsharp mask, so it joins the point pass.
    point_ops(&mut img, &e.adjust, e.invert);
    if let Some(cr) = &e.color_replace {
        crate::filters::color_replace(&mut img, cr);
    }
    if e.adjust.sharpen > 0.0 {
        sharpen(&mut img, &e.adjust);
    }
    if let Some(bg) = &e.remove_bg {
        remove_bg(&mut img, bg);
    }
    if e.choke_px > 0 {
        choke(&mut img, e.choke_px);
    }
    if e.feather_px > 0.0 {
        feather(&mut img, e.feather_px);
    }
    if let Some(t) = e.solid_edges {
        solid_edges(&mut img, t);
    }
    if let Some(k) = &e.knockout {
        crate::knockout::apply(&mut img, k);
    }
    img
}

impl Edits {
    /// The same stack for a copy of the source scaled by `k` (a display
    /// proxy): pixel-sized settings (sharpen radius, choke, feather) shrink
    /// with the image so the proxy looks like the full-resolution result.
    pub fn scaled(&self, k: f32) -> Edits {
        let mut e = *self;
        e.adjust.radius = self.adjust.radius * k;
        if self.choke_px > 0 {
            e.choke_px = ((self.choke_px as f32 * k).round() as u32).max(1);
        }
        e.feather_px = self.feather_px * k;
        e.knockout = self.knockout.map(|ko| ko.scaled(k));
        if let Some(d) = &mut e.denoise {
            d.radius = (d.radius * k).max(0.6);
        }
        e
    }

    /// The upscale factor (1 without one).
    pub fn upscale_factor(&self) -> f32 {
        self.upscale.map_or(1.0, |u| u.factor.max(1.0))
    }

    /// Without the color replace (what its eyedropper samples).
    pub fn without_color_replace(&self) -> Edits {
        Edits {
            color_replace: None,
            ..*self
        }
    }
}

/// Run `f` over the image's rows in parallel (whole rows per thread).
pub fn par_rows(img: &mut RgbaImage, f: impl Fn(&mut [u8]) + Sync) {
    let row = img.width() as usize * 4;
    let rows = img.height() as usize;
    if row == 0 || rows == 0 {
        return;
    }
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(16);
    // Small images aren't worth the thread start-up.
    if threads <= 1 || row * rows < 256 * 1024 {
        f(img.as_mut());
        return;
    }
    let per = rows.div_ceil(threads) * row;
    let f = &f;
    std::thread::scope(|sc| {
        for chunk in img.as_mut().chunks_mut(per) {
            sc.spawn(move || f(chunk));
        }
    });
}

/// Tone curves, color and invert in one pass over the pixels.
fn point_ops(img: &mut RgbaImage, a: &Adjust, invert: bool) {
    let a = &a.migrated();
    let tone = !a.tone_identity();
    let color = !a.color_identity();
    if !tone && !color && !invert {
        return;
    }
    let mut luts = if tone {
        tone_luts(a)
    } else {
        [std::array::from_fn(|i| i as u8); 3]
    };
    if !color {
        // Everything left is per channel: fold invert into the tables.
        if invert {
            for l in &mut luts {
                for v in l.iter_mut() {
                    *v = 255 - *v;
                }
            }
        }
        par_rows(img, |px| {
            for p in px.as_chunks_mut::<4>().0 {
                p[0] = luts[0][p[0] as usize];
                p[1] = luts[1][p[1] as usize];
                p[2] = luts[2][p[2] as usize];
            }
        });
        return;
    }
    let hue = (a.hue != 0.0).then(|| hue_matrix(a.hue));
    let sat = 1.0 + a.saturation.clamp(-100.0, 100.0) / 100.0;
    let vib = a.vibrance.clamp(-100.0, 100.0) / 100.0;
    let norm: [f32; 256] = std::array::from_fn(|i| i as f32 / 255.0);
    par_rows(img, |px| {
        for p in px.as_chunks_mut::<4>().0 {
            let mut v = [
                norm[luts[0][p[0] as usize] as usize],
                norm[luts[1][p[1] as usize] as usize],
                norm[luts[2][p[2] as usize] as usize],
            ];
            if let Some(m) = &hue {
                v = [0, 1, 2].map(|r| m[r][0] * v[0] + m[r][1] * v[1] + m[r][2] * v[2]);
            }
            let l = 0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2];
            let k = if vib == 0.0 {
                sat
            } else {
                let spread = v[0].max(v[1]).max(v[2]) - v[0].min(v[1]).min(v[2]);
                sat * (1.0 + vib * (1.0 - spread.clamp(0.0, 1.0)))
            };
            for (out, vi) in p[..3].iter_mut().zip(v) {
                let o = ((l + (vi - l) * k).clamp(0.0, 1.0) * 255.0).round() as u8;
                *out = if invert { 255 - o } else { o };
            }
        }
    });
}

/// Unsharp mask (amount and radius from `a`).
fn sharpen(img: &mut RgbaImage, a: &Adjust) {
    let blurred = imageops::fast_blur(img, a.radius.clamp(0.3, 10.0));
    let amt = a.sharpen / 100.0;
    for (p, b) in img.pixels_mut().zip(blurred.pixels()) {
        for i in 0..3 {
            let v = p.0[i] as f32 + amt * (p.0[i] as f32 - b.0[i] as f32);
            p.0[i] = v.round().clamp(0.0, 255.0) as u8;
        }
    }
}

/// Pixel rectangle `[x, y, w, h]` of a normalized crop on a `w × h` image
/// (at least one pixel).
pub fn crop_px(w: u32, h: u32, r: [f32; 4]) -> [u32; 4] {
    let x0 = (r[0].clamp(0.0, 1.0) * w as f32).round() as u32;
    let y0 = (r[1].clamp(0.0, 1.0) * h as f32).round() as u32;
    let x1 = ((r[0] + r[2]).clamp(0.0, 1.0) * w as f32).round() as u32;
    let y1 = ((r[1] + r[3]).clamp(0.0, 1.0) * h as f32).round() as u32;
    let x0 = x0.min(w.saturating_sub(1));
    let y0 = y0.min(h.saturating_sub(1));
    [
        x0,
        y0,
        x1.max(x0 + 1).min(w) - x0,
        y1.max(y0 + 1).min(h) - y0,
    ]
}

fn crop(img: &RgbaImage, r: [f32; 4]) -> RgbaImage {
    if img.width() == 0 || img.height() == 0 {
        return img.clone();
    }
    let [x, y, w, h] = crop_px(img.width(), img.height(), r);
    imageops::crop_imm(img, x, y, w, h).to_image()
}

fn srgb_to_linear(v: f32) -> f32 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(v: f32) -> f32 {
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

/// Per-channel tone curves as three 256-entry tables: master levels →
/// channel levels → exposure and white balance → brightness → contrast →
/// gamma → channel curve → master curve. `a` is already migrated.
fn tone_luts(a: &Adjust) -> [[u8; 256]; 3] {
    let ev = 2f32.powf(a.exposure);
    let t = a.temperature / 100.0;
    let g = a.tint / 100.0;
    // White balance as channel gains in linear light.
    let gains = [
        ev * (1.0 + 0.25 * t) * (1.0 + 0.1 * g),
        ev * (1.0 - 0.2 * g),
        ev * (1.0 - 0.25 * t) * (1.0 + 0.1 * g),
    ];
    let master = a.curves[0].lut();
    let chan = [a.curves[1].lut(), a.curves[2].lut(), a.curves[3].lut()];
    let lerp = |t: &[f32; 256], v: f32| {
        let x = v.clamp(0.0, 1.0) * 255.0;
        let i = (x as usize).min(254);
        let f = x - i as f32;
        t[i] + (t[i + 1] - t[i]) * f
    };
    let c = a.contrast.clamp(-100.0, 100.0) / 100.0;
    let contrast = if c >= 0.0 {
        1.0 / (1.0 - 0.95 * c)
    } else {
        1.0 + c
    };
    let gamma = a.gamma.clamp(0.1, 5.0);
    std::array::from_fn(|ch| {
        std::array::from_fn(|i| {
            let mut v = a.levels[0].map(i as f32 / 255.0);
            v = a.levels[ch + 1].map(v);
            v = linear_to_srgb((srgb_to_linear(v) * gains[ch]).clamp(0.0, 1.0));
            v += a.brightness / 200.0;
            v = (v - 0.5) * contrast + 0.5;
            v = v.clamp(0.0, 1.0).powf(1.0 / gamma);
            v = lerp(&chan[ch], v);
            v = lerp(&master, v);
            (v * 255.0).round() as u8
        })
    })
}

/// Hue rotation about the gray axis (luminance-preserving matrix).
fn hue_matrix(deg: f32) -> [[f32; 3]; 3] {
    let (s, c) = deg.to_radians().sin_cos();
    let (lr, lg, lb) = (0.213, 0.715, 0.072);
    [
        [
            lr + c * (1.0 - lr) - s * lr,
            lg - c * lg - s * lg,
            lb - c * lb + s * (1.0 - lb),
        ],
        [
            lr - c * lr + s * 0.143,
            lg + c * (1.0 - lg) + s * 0.140,
            lb - c * lb - s * 0.283,
        ],
        [
            lr - c * lr - s * (1.0 - lr),
            lg - c * lg + s * lg,
            lb + c * (1.0 - lb) + s * lb,
        ],
    ]
}

/// Tone, color and sharpening from `a` (no invert).
pub fn adjust(img: &mut RgbaImage, a: &Adjust) {
    if a.is_identity() {
        return;
    }
    point_ops(img, a, false);
    if a.sharpen > 0.0 {
        sharpen(img, a);
    }
}

/// Color distance of pixel `p` (RGB…) from `c`, in percent of the RGB cube
/// diagonal.
pub(crate) fn dist_pct(p: &[u8], c: [u8; 3]) -> f32 {
    let d: f32 = (0..3)
        .map(|i| {
            let x = p[i] as f32 - c[i] as f32;
            x * x
        })
        .sum();
    d.sqrt() / 441.673 * 100.0
}

/// Clear the background: every pixel in any area's cleared region gets
/// alpha 0 (no ink, no white). Each area's region is found on the same
/// input, so the cutout is their union whatever the order
/// ([`crate::bgmask`], which caches each area's mask).
pub fn remove_bg(img: &mut RgbaImage, bg: &RemoveBg) {
    crate::bgmask::clear(img, bg.areas());
}

/// Erode alpha by `n` pixels (square neighbourhood).
pub fn choke(img: &mut RgbaImage, n: u32) {
    let (w, h) = img.dimensions();
    let mut a: Vec<u8> = img.pixels().map(|p| p.0[3]).collect();
    let n = n as i64;
    // Separable running minimum: rows, then columns.
    let mut tmp = a.clone();
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            let lo = (x - n).max(0);
            let hi = (x + n).min(w as i64 - 1);
            tmp[(y * w as i64 + x) as usize] = (lo..=hi)
                .map(|xx| a[(y * w as i64 + xx) as usize])
                .min()
                .unwrap_or(0);
        }
    }
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            let lo = (y - n).max(0);
            let hi = (y + n).min(h as i64 - 1);
            a[(y * w as i64 + x) as usize] = (lo..=hi)
                .map(|yy| tmp[(yy * w as i64 + x) as usize])
                .min()
                .unwrap_or(0);
        }
    }
    for (p, v) in img.pixels_mut().zip(a) {
        p.0[3] = v;
    }
}

/// Soften the edge inward: alpha × blurred alpha, so cleared pixels stay clear.
pub fn feather(img: &mut RgbaImage, r: f32) {
    let (w, h) = img.dimensions();
    let mask = image::GrayImage::from_fn(w, h, |x, y| image::Luma([img.get_pixel(x, y).0[3]]));
    let soft = imageops::fast_blur(&mask, r.max(0.3));
    for (p, m) in img.pixels_mut().zip(soft.pixels()) {
        p.0[3] = ((p.0[3] as u32 * m.0[0] as u32) / 255) as u8;
    }
}

/// Make every pixel fully opaque (alpha ≥ `cutoff`) or fully clear. Color
/// is kept as is: a pixel that becomes opaque prints its own color.
pub fn solid_edges(img: &mut RgbaImage, cutoff: u8) {
    let t = cutoff.max(1);
    for p in img.pixels_mut() {
        p.0[3] = if p.0[3] >= t { 255 } else { 0 };
    }
}

/// Shrink to fit `max` × `max`, keeping the aspect ratio (display copies).
/// Lives here, not in the app, so it builds optimised in every profile.
pub fn fit(img: &RgbaImage, max: u32) -> RgbaImage {
    let (w, h) = img.dimensions();
    if w.max(h) <= max {
        return img.clone();
    }
    let k = max as f32 / w.max(h) as f32;
    let (nw, nh) = (
        ((w as f32 * k).round() as u32).max(1),
        ((h as f32 * k).round() as u32).max(1),
    );
    imageops::thumbnail(img, nw, nh)
}

/// Pixels that are neither fully opaque nor fully clear.
pub fn semi_transparent(img: &RgbaImage) -> u64 {
    img.as_raw()
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[3] > 0 && p[3] < 255)
        .count() as u64
}

/// The color at a normalized point of an image (for the eyedropper).
pub fn sample(img: &RgbaImage, u: f32, v: f32) -> Option<[u8; 3]> {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 || !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
        return None;
    }
    let x = ((u * w as f32) as u32).min(w - 1);
    let y = ((v * h as f32) as u32).min(h - 1);
    let p = img.get_pixel(x, y).0;
    Some([p[0], p[1], p[2]])
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn grad() -> RgbaImage {
        RgbaImage::from_fn(40, 20, |x, y| {
            Rgba([(x * 6) as u8, (y * 12) as u8, 100, 255])
        })
    }

    #[test]
    fn identity_edits_change_nothing() {
        let img = grad();
        assert_eq!(apply(&img, &Edits::default()), img);
        assert!(Edits::default().is_identity());
        let a = Adjust {
            radius: 3.0,
            ..Default::default()
        };
        assert!(a.is_identity(), "radius alone does nothing");
    }

    #[test]
    fn rotate_and_flip_compose_like_the_user_did_them() {
        let img = grad();
        // Flip H, then rotate: the stack must equal doing it step by step.
        let mut e = Edits::default();
        e.flip_horizontal();
        e.rotate_cw();
        let mut want = img.clone();
        imageops::flip_horizontal_in_place(&mut want);
        let want = imageops::rotate90(&want);
        assert_eq!(apply(&img, &e), want);
        // Four turns are the identity again.
        let mut e = Edits::default();
        for _ in 0..4 {
            e.rotate_cw();
        }
        assert_eq!(apply(&img, &e), img);
    }

    #[test]
    fn crop_follows_rotation() {
        let img = grad();
        let mut e = Edits::default();
        e.crop_within([0.0, 0.0, 0.5, 1.0]); // left half: 20 × 20
        let left = apply(&img, &e);
        assert_eq!(left.dimensions(), (20, 20));
        e.rotate_cw();
        assert_eq!(apply(&img, &e), imageops::rotate90(&left));
        // Cropping twice composes.
        let mut e = Edits::default();
        e.crop_within([0.5, 0.0, 0.5, 1.0]);
        e.crop_within([0.5, 0.5, 0.5, 0.5]);
        assert_eq!(e.crop, Some([0.75, 0.5, 0.25, 0.5]));
        assert_eq!(apply(&img, &e).dimensions(), (10, 10));
    }

    #[test]
    fn adjustments_move_tones_the_right_way() {
        let px = |a: Adjust| {
            let mut i = RgbaImage::from_pixel(1, 1, Rgba([100, 120, 140, 255]));
            adjust(&mut i, &a);
            i.get_pixel(0, 0).0
        };
        let base = px(Adjust::default());
        assert_eq!(base, [100, 120, 140, 255]);
        let brighter = px(Adjust {
            exposure: 1.0,
            ..Default::default()
        });
        assert!(brighter[0] > base[0] && brighter[2] > base[2]);
        let gray = px(Adjust {
            saturation: -100.0,
            ..Default::default()
        });
        assert!(gray[0].abs_diff(gray[1]) <= 1 && gray[1].abs_diff(gray[2]) <= 1);
        let warm = px(Adjust {
            temperature: 60.0,
            ..Default::default()
        });
        assert!(warm[0] > base[0] && warm[2] < base[2]);
        let lv = px(Adjust {
            black: 100.0,
            ..Default::default()
        });
        assert_eq!(lv[0], 0, "levels black point clips to black");
        let g = px(Adjust {
            gamma: 2.0,
            ..Default::default()
        });
        assert!(g[0] > base[0]);
        let contrast = px(Adjust {
            contrast: 50.0,
            ..Default::default()
        });
        assert!(contrast[0] < base[0] && contrast[2] > base[2]);
        let hue = px(Adjust {
            hue: 180.0,
            ..Default::default()
        });
        assert!(hue[0] > hue[2], "blue-ish turns orange-ish: {hue:?}");
        // Alpha is never touched by tone edits.
        assert_eq!(hue[3], 255);
    }

    #[test]
    fn sharpen_increases_edge_contrast() {
        let mut img = RgbaImage::from_fn(20, 1, |x, _| {
            let v = if x < 10 { 80 } else { 160 };
            Rgba([v, v, v, 255])
        });
        adjust(
            &mut img,
            &Adjust {
                sharpen: 150.0,
                radius: 1.5,
                ..Default::default()
            },
        );
        assert!(img.get_pixel(9, 0).0[0] < 80 && img.get_pixel(10, 0).0[0] > 160);
    }

    #[test]
    fn remove_white_clears_the_border_but_keeps_inner_white() {
        // White page, black ring, white centre.
        let img = RgbaImage::from_fn(30, 30, |x, y| {
            let d = ((x as f32 - 15.0).powi(2) + (y as f32 - 15.0).powi(2)).sqrt();
            if (6.0..10.0).contains(&d) {
                Rgba([0, 0, 0, 255])
            } else {
                Rgba([255, 255, 255, 255])
            }
        });
        let mut flood = img.clone();
        remove_bg(&mut flood, &RemoveBg::default());
        assert_eq!(flood.get_pixel(0, 0).0[3], 0, "outside cleared");
        assert_eq!(flood.get_pixel(15, 15).0[3], 255, "enclosed white kept");
        assert_eq!(flood.get_pixel(15, 7).0[3], 255, "ring kept");
        let mut global = img.clone();
        remove_bg(
            &mut global,
            &RemoveBg::one(BgArea {
                mode: BgMode::Global,
                ..Default::default()
            }),
        );
        assert_eq!(global.get_pixel(15, 15).0[3], 0, "global clears all white");
        // A seed inside the ring floods only the centre.
        let mut seeded = img.clone();
        remove_bg(
            &mut seeded,
            &RemoveBg::one(BgArea {
                seed: Some([0.5, 0.5]),
                ..Default::default()
            }),
        );
        assert_eq!(seeded.get_pixel(15, 15).0[3], 0);
        assert_eq!(seeded.get_pixel(0, 0).0[3], 255);
    }

    #[test]
    fn stretch_scales_only_the_height() {
        let img = RgbaImage::from_pixel(40, 10, image::Rgba([200, 10, 10, 255]));
        let e = Edits {
            stretch: Some(2.5),
            ..Default::default()
        };
        assert!(!e.is_identity());
        assert_eq!(apply(&img, &e).dimensions(), (40, 25));
        let e = Edits {
            stretch: Some(0.5),
            crop: Some([0.0, 0.0, 0.5, 1.0]),
            ..Default::default()
        };
        // After the crop: 20 × 10, then half as tall.
        assert_eq!(apply(&img, &e).dimensions(), (20, 5));
        assert_eq!(stretch(&img, 1.0005).dimensions(), (40, 10));
        assert_eq!(apply(&img, &e).get_pixel(3, 3).0, [200, 10, 10, 255]);
    }

    #[test]
    fn solid_edges_leaves_no_semi_transparent_pixels() {
        let mut img = RgbaImage::from_fn(256, 1, |x, _| image::Rgba([10, 20, 30, x as u8]));
        assert_eq!(semi_transparent(&img), 254);
        let e = Edits {
            solid_edges: Some(SOLID_EDGE_CUTOFF),
            ..Default::default()
        };
        assert!(!e.is_identity());
        let out = apply(&img, &e);
        assert_eq!(semi_transparent(&out), 0);
        assert_eq!(out.get_pixel(127, 0).0, [10, 20, 30, 0]);
        assert_eq!(out.get_pixel(128, 0).0, [10, 20, 30, 255]);
        solid_edges(&mut img, 0);
        assert_eq!(
            img.get_pixel(0, 0).0[3],
            0,
            "a 0 cutoff still keeps clear pixels clear"
        );
    }

    #[test]
    fn choke_and_feather_only_shrink_alpha() {
        let img = RgbaImage::from_fn(40, 40, |x, y| {
            let inside = (5..35).contains(&x) && (5..35).contains(&y);
            Rgba([10, 20, 30, if inside { 255 } else { 0 }])
        });
        let mut c = img.clone();
        choke(&mut c, 2);
        assert_eq!(c.get_pixel(5, 20).0[3], 0);
        assert_eq!(c.get_pixel(7, 20).0[3], 255);
        let mut f = img.clone();
        feather(&mut f, 2.0);
        assert_eq!(f.get_pixel(2, 2).0[3], 0, "cleared stays cleared");
        assert!(f.get_pixel(5, 20).0[3] < 255, "edge softened");
        assert_eq!(f.get_pixel(20, 20).0[3], 255, "inside untouched");
    }

    /// A photo-like test image: smooth gradients plus a few hard edges.
    fn photo(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_fn(w, h, |x, y| {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            let ring = ((u - 0.5).powi(2) + (v - 0.5).powi(2)).sqrt();
            if (0.2..0.24).contains(&ring) {
                return Rgba([230, 200, 40, 255]);
            }
            Rgba([
                (30.0 + 160.0 * u) as u8,
                (20.0 + 120.0 * v) as u8,
                (90.0 + 80.0 * (1.0 - u) * v) as u8,
                255,
            ])
        })
    }

    #[test]
    fn proxy_matches_full_resolution_downscaled() {
        let src = photo(1200, 800);
        let mut e = Edits {
            adjust: Adjust {
                exposure: 1.45,
                contrast: 20.0,
                saturation: 30.0,
                vibrance: 25.0,
                hue: 15.0,
                temperature: 25.0,
                gamma: 1.2,
                sharpen: 60.0,
                radius: 2.0,
                ..Default::default()
            },
            ..Default::default()
        };
        e.rotate_cw();
        e.crop_within([0.1, 0.05, 0.8, 0.9]);
        let full = apply(&src, &e);
        let k = 400.0 / 1200.0;
        let small = imageops::thumbnail(&src, 400, 267);
        let proxy = apply(&small, &e.scaled(k));
        let (pw, ph) = proxy.dimensions();
        assert!(pw.abs_diff((full.width() as f32 * k) as u32) <= 1);
        let down = imageops::thumbnail(&full, pw, ph);
        let n = (pw * ph * 3) as f64;
        let mad: f64 = proxy
            .pixels()
            .zip(down.pixels())
            .map(|(a, b)| (0..3).map(|i| a.0[i].abs_diff(b.0[i]) as f64).sum::<f64>())
            .sum::<f64>()
            / n;
        assert!(
            mad < 3.0,
            "proxy differs from full res by {mad:.2} levels on average"
        );
        // And the edit visibly changed the image.
        let orig = imageops::thumbnail(
            &apply(
                &src,
                &Edits {
                    adjust: Adjust::default(),
                    ..e
                },
            ),
            pw,
            ph,
        );
        let moved: f64 = orig
            .pixels()
            .zip(down.pixels())
            .map(|(a, b)| (0..3).map(|i| a.0[i].abs_diff(b.0[i]) as f64).sum::<f64>())
            .sum::<f64>()
            / n;
        assert!(moved > 20.0, "+1.45 EV moved tones by only {moved:.1}");
    }

    #[test]
    fn fused_invert_matches_invert_after_color() {
        let img = photo(64, 48);
        let a = Adjust {
            exposure: 0.5,
            saturation: -40.0,
            sharpen: 100.0,
            ..Default::default()
        };
        let mut want = img.clone();
        adjust(&mut want, &a);
        for p in want.pixels_mut() {
            for c in &mut p.0[..3] {
                *c = 255 - *c;
            }
        }
        let got = apply(
            &img,
            &Edits {
                adjust: a,
                invert: true,
                ..Default::default()
            },
        );
        let worst = got
            .pixels()
            .zip(want.pixels())
            .flat_map(|(a, b)| (0..3).map(move |i| a.0[i].abs_diff(b.0[i])))
            .max()
            .unwrap();
        assert!(worst <= 1, "{worst}");
    }

    #[test]
    fn parallel_rows_cover_every_pixel() {
        let mut img = RgbaImage::from_pixel(700, 501, Rgba([1, 2, 3, 4]));
        par_rows(&mut img, |px| px.iter_mut().for_each(|v| *v += 1));
        assert!(img.pixels().all(|p| p.0 == [2, 3, 4, 5]));
    }

    #[test]
    fn eyedropper_samples_the_pixel_under_the_pointer() {
        let img = grad();
        assert_eq!(sample(&img, 0.0, 0.0), Some([0, 0, 100]));
        assert_eq!(sample(&img, 0.99, 0.99), Some([234, 228, 100]));
        assert_eq!(sample(&img, 1.5, 0.0), None);
    }

    fn ramp() -> RgbaImage {
        RgbaImage::from_fn(256, 1, |x, _| Rgba([x as u8, x as u8, x as u8, 255]))
    }

    #[test]
    fn curves_fold_into_the_point_pass() {
        let mut a = Adjust::default();
        // An S-curve on the master, red lifted.
        a.curves[0] = Curve::from_points(&[[0.0, 0.0], [0.25, 0.15], [0.75, 0.85], [1.0, 1.0]]);
        a.curves[1] = Curve::from_points(&[[0.0, 0.0], [0.5, 0.7], [1.0, 1.0]]);
        assert!(!a.is_identity());
        let mut img = ramp();
        adjust(&mut img, &a);
        let px = |x: u32| img.get_pixel(x, 0).0;
        // Green follows the master curve alone: darker quarter tones, brighter three-quarter.
        assert!(
            px(64)[1] < 64 && px(192)[1] > 192,
            "{:?} {:?}",
            px(64),
            px(192)
        );
        // Red: the channel curve lifted it before the master.
        assert!(px(128)[0] > px(128)[1] + 20);
        // Endpoints stay put and the output stays monotone.
        assert_eq!(px(0)[1], 0);
        assert_eq!(px(255)[1], 255);
        assert!((1..256).all(|x| px(x)[1] >= px(x - 1)[1]));
        // The table matches the curve itself.
        let want = (a.curves[0].eval(64.0 / 255.0) * 255.0).round() as i32;
        assert!((px(64)[1] as i32 - want).abs() <= 1);
    }

    #[test]
    fn levels_per_channel_and_output_range() {
        let mut a = Adjust::default();
        a.levels[0].in_black = 20.0;
        a.levels[0].in_white = 235.0;
        a.levels[3].out_black = 40.0; // blue never goes below 40
        let mut img = ramp();
        adjust(&mut img, &a);
        let px = |x: u32| img.get_pixel(x, 0).0;
        assert_eq!(px(20)[0], 0);
        assert_eq!(px(235)[0], 255);
        assert_eq!(px(0)[2], 40);
        assert_eq!(px(255)[2], 255);
    }

    #[test]
    fn legacy_black_and_white_points_map_onto_levels() {
        // An edit stack saved before Levels: only the old fields.
        let old = Adjust {
            black: 30.0,
            white: 220.0,
            ..Default::default()
        };
        let mut migrated = old;
        migrated.migrate_legacy();
        assert_eq!(migrated.black, 0.0);
        assert_eq!(migrated.white, 255.0);
        assert_eq!(migrated.levels[0].in_black, 30.0);
        assert_eq!(migrated.levels[0].in_white, 220.0);
        // Same pixels either way.
        let (mut a, mut b) = (ramp(), ramp());
        adjust(&mut a, &old);
        adjust(&mut b, &migrated);
        assert_eq!(a, b);
        assert_eq!(a.get_pixel(30, 0).0[0], 0);
        assert_eq!(a.get_pixel(220, 0).0[0], 255);
        // Untouched stacks don't change; both set: the tighter range wins.
        let mut d = Adjust::default();
        d.migrate_legacy();
        assert_eq!(d, Adjust::default());
        let mut both = old;
        both.levels[0].in_black = 50.0;
        both.migrate_legacy();
        assert_eq!(both.levels[0].in_black, 50.0);
        assert_eq!(both.levels[0].in_white, 220.0);
    }

    #[test]
    fn stack_runs_denoise_and_color_replace() {
        let img = grad();
        let e = Edits {
            denoise: Some(Denoise::default()),
            color_replace: Some(ColorReplace {
                from: [0, 0, 100],
                to: Some([255, 200, 0]),
                fuzz: 10.0,
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(!e.is_identity());
        let out = apply(&img, &e);
        assert_eq!(out.dimensions(), img.dimensions());
        let p = out.get_pixel(0, 0).0;
        assert!(p[0] > 200 && p[2] < 60, "replaced: {p:?}");
        // The picker samples without the replace.
        assert_eq!(e.without_color_replace().color_replace, None);
    }

    #[test]
    fn upscale_runs_first_and_the_proxy_simulates_it() {
        let src = photo(300, 200);
        let mut e = Edits {
            upscale: Some(Upscale {
                factor: 3.0,
                ..Default::default()
            }),
            ..Default::default()
        };
        e.crop_within([0.0, 0.0, 0.5, 1.0]);
        let full = apply(&src, &e);
        assert_eq!(full.dimensions(), (450, 600));
        assert_eq!(e.upscale_factor(), 3.0);
        // A small source: the proxy enlarges like the full image.
        let proxy = apply_scaled(&src, &e, 1.0);
        assert_eq!(proxy.dimensions(), full.dimensions());
        // A big one: the proxy stays within the display cap, same aspect.
        let big = photo(1200, 800);
        let small = imageops::thumbnail(&big, 600, 400);
        let p = apply_scaled(&small, &e, 0.5);
        assert!(p.width().max(p.height()) <= PROXY_UPSCALE_MAX);
        let f = apply(&big, &e);
        let r = |d: (u32, u32)| d.0 as f32 / d.1 as f32;
        assert!((r(p.dimensions()) - r(f.dimensions())).abs() < 0.02);
    }

    #[test]
    fn geometry_on_a_plane_follows_the_artwork() {
        let src = RgbaImage::from_fn(7, 5, |x, y| Rgba([(x * 30) as u8, (y * 40) as u8, 0, 255]));
        let gray = image::GrayImage::from_fn(7, 5, |x, _| image::Luma([(x * 30) as u8]));
        let mut e = Edits::default();
        e.rotate_cw();
        e.flip_horizontal();
        e.crop_within([0.2, 0.1, 0.6, 0.7]);
        let art = apply(&src, &e);
        let plane = apply_geometry_gray(&gray, &e);
        assert_eq!(art.dimensions(), plane.dimensions());
        for (a, p) in art.pixels().zip(plane.pixels()) {
            assert_eq!(a.0[0], p.0[0]);
        }
    }
}
