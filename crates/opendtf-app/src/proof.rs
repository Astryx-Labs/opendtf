//! File › Customer proof…: a one-page proof to send a customer for approval
//! before printing: the design on a shirt in the chosen color at its real
//! size for the placement, its print size, the price (Settings › Costs & pricing),
//! a note and an approval line. Saved as PDF (vector text, the mockup as an
//! embedded image), JPG or PNG. Nothing here needs a printer.
//!
//! The design is drawn as it prints: its working image (pending edits
//! finished first, as File › Export… does) cut to solid or clear at the
//! export's alpha thresholds (halftone and knockout dots at half coverage),
//! then scaled onto the shirt and blended over its color, so the shirt shows
//! between dots and through thin parts as it does in the garment preview.
//!
//! The shirt is our own simple silhouette (front and back), drawn here as
//! vector shapes in inches of an adult shirt: about 22 in across the chest,
//! 29 in long. Print areas: full front about 12 in wide starting 6 in below
//! the shoulder line, left chest about 4 in on the wearer's left, back about
//! 12 in starting 3.5 in down.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use image::{Rgb, RgbImage, RgbaImage};
use opendtf_rip::job::ArtworkStage;
use rune::{Latest, Pixels, TextEdit};
use serde::{Deserialize, Serialize};

use crate::pdf::{self, Align, Font, Op};
use crate::{Pending, State, print};

/// Where the design goes on the shirt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Placement {
    #[default]
    FullFront,
    LeftChest,
    Back,
}

impl Placement {
    pub const ALL: [Placement; 3] = [Placement::FullFront, Placement::LeftChest, Placement::Back];
    pub fn name(self) -> &'static str {
        match self {
            Placement::FullFront => "Full front",
            Placement::LeftChest => "Left chest",
            Placement::Back => "Back",
        }
    }
    /// The print area: its center across and its top, shirt inches from the
    /// middle of the shoulder line, and its usual width.
    pub fn area(self) -> (f32, f32, f32) {
        match self {
            Placement::FullFront => (0.0, 6.0, 12.0),
            // The wearer's left: the viewer's right.
            Placement::LeftChest => (4.25, 4.75, 4.0),
            Placement::Back => (0.0, 3.5, 12.0),
        }
    }
    pub fn back(self) -> bool {
        self == Placement::Back
    }
}

/// The proof's file format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    #[default]
    Pdf,
    Jpg,
    Png,
}

impl Format {
    pub const ALL: [Format; 3] = [Format::Pdf, Format::Jpg, Format::Png];
    pub fn name(self) -> &'static str {
        match self {
            Format::Pdf => "PDF",
            Format::Jpg => "JPG",
            Format::Png => "PNG",
        }
    }
    pub fn ext(self) -> &'static str {
        match self {
            Format::Pdf => "pdf",
            Format::Jpg => "jpg",
            Format::Png => "png",
        }
    }
}

/// The default note to the customer.
pub const NOTE: &str = "Colors on screen may differ slightly from the print.";

/// The proof settings remembered between proofs (preferences).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProofPrefs {
    pub shop: String,
    pub note: String,
    pub placement: Placement,
    pub format: Format,
    pub size: bool,
    pub price: bool,
    pub approval: bool,
    pub dots: bool,
}

impl Default for ProofPrefs {
    fn default() -> Self {
        Self {
            shop: String::new(),
            note: NOTE.into(),
            placement: Placement::FullFront,
            format: Format::Pdf,
            size: true,
            price: true,
            approval: true,
            dots: false,
        }
    }
}

/// Resolution of saved images (and of the PDF's mockup), dots per inch.
pub const SAVE_DPI: f32 = 200.0;
/// The dialog's preview, dots per inch of the page.
pub const PREVIEW_DPI: f32 = 96.0;

// ── the page ──────────────────────────────────────────────────────────

/// What the page says (all text already formatted).
#[derive(Debug, Clone, PartialEq)]
pub struct Spec {
    /// Points.
    pub page: [f32; 2],
    pub shop: String,
    pub date: String,
    pub design: String,
    pub size: Option<String>,
    pub shirt_line: String,
    pub price: Option<String>,
    pub note: String,
    pub approval: bool,
    pub dots: bool,
    pub shirt: [u8; 3],
    pub placement: Placement,
    /// The design's print size, inches.
    pub w_in: f32,
    pub h_in: f32,
}

const MARGIN: f32 = 54.0;
const INK: [u8; 3] = [20, 22, 26];
const GRAY: [u8; 3] = [96, 100, 108];
const RULE: [u8; 3] = [200, 203, 208];
/// The mockup's backdrop on the page.
const BACKDROP: [u8; 3] = [0xec, 0xee, 0xf1];

/// The mockup's box on the page, points: x, y, w, h.
pub fn mockup_box(page: [f32; 2]) -> [f32; 4] {
    let w = page[0] - 2.0 * MARGIN;
    [MARGIN, 100.0, w, (page[1] * 0.56).round()]
}

/// The inset with the dots up close: center and radius in the mockup box,
/// points, and how many times actual size it shows.
pub fn inset_geom(boxr: [f32; 4]) -> ([f32; 2], f32, f32) {
    let r = 56.0;
    let c = [boxr[2] - 18.0 - r, boxr[3] - 30.0 - r];
    // A 0.6 in square of the design fills the circle.
    let zoom = (2.0 * r / 72.0) / 0.6;
    (c, r, zoom)
}

/// The page without its mockup image (image 0 is drawn into the box).
pub fn layout(spec: &Spec) -> pdf::Page {
    let [pw, ph] = spec.page;
    let mut ops = vec![Op::Rect {
        at: [0.0, 0.0],
        size: spec.page,
        color: [255, 255, 255],
    }];
    let text = |x: f32, y: f32, size: f32, font: Font, color, align, t: &str| Op::Text {
        x,
        y,
        size,
        font,
        color,
        align,
        text: t.to_string(),
    };
    if !spec.shop.trim().is_empty() {
        ops.push(text(
            MARGIN,
            72.0,
            18.0,
            Font::Bold,
            INK,
            Align::Left,
            spec.shop.trim(),
        ));
    }
    ops.push(text(
        pw - MARGIN,
        72.0,
        10.0,
        Font::Regular,
        GRAY,
        Align::Right,
        &format!("Proof · {}", spec.date),
    ));
    ops.push(Op::Line {
        from: [MARGIN, 84.0],
        to: [pw - MARGIN, 84.0],
        width: 0.75,
        color: RULE,
    });
    let b = mockup_box(spec.page);
    ops.push(Op::Image {
        at: [b[0], b[1]],
        size: [b[2], b[3]],
        image: 0,
    });
    if spec.dots {
        let (c, r, zoom) = inset_geom(b);
        ops.push(text(
            b[0] + c[0] + r,
            b[1] + c[1] + r + 14.0,
            8.0,
            Font::Regular,
            GRAY,
            Align::Right,
            &format!("Halftone dots up close, {zoom:.0}× actual size"),
        ));
    }
    let mut y = b[1] + b[3] + 32.0;
    let mut rows: Vec<(&str, String)> = vec![("Design", spec.design.clone())];
    if let Some(sz) = &spec.size {
        rows.push(("Print size", sz.clone()));
    }
    rows.push(("Shirt", spec.shirt_line.clone()));
    if let Some(p) = &spec.price {
        rows.push(("Price", p.clone()));
    }
    for (k, v) in rows {
        ops.push(text(MARGIN, y, 10.0, Font::Regular, GRAY, Align::Left, k));
        ops.push(text(
            MARGIN + 90.0,
            y,
            11.5,
            Font::Regular,
            INK,
            Align::Left,
            &v,
        ));
        y += 22.0;
    }
    if !spec.note.trim().is_empty() {
        y += 8.0;
        for l in pdf::wrap(spec.note.trim(), 10.0, Font::Regular, pw - 2.0 * MARGIN) {
            ops.push(text(MARGIN, y, 10.0, Font::Regular, GRAY, Align::Left, &l));
            y += 14.0;
        }
    }
    if spec.approval {
        let y = ph - MARGIN - 6.0;
        ops.push(text(
            MARGIN,
            y,
            10.0,
            Font::Regular,
            INK,
            Align::Left,
            "Approved by",
        ));
        let mid = MARGIN + (pw - 2.0 * MARGIN) * 0.62;
        ops.push(Op::Line {
            from: [MARGIN + 66.0, y + 2.0],
            to: [mid - 16.0, y + 2.0],
            width: 0.75,
            color: INK,
        });
        ops.push(text(mid, y, 10.0, Font::Regular, INK, Align::Left, "Date"));
        ops.push(Op::Line {
            from: [mid + 28.0, y + 2.0],
            to: [pw - MARGIN, y + 2.0],
            width: 0.75,
            color: INK,
        });
    }
    pdf::Page {
        size: spec.page,
        ops,
        images: Vec::new(),
        title: format!("Proof: {}", spec.design),
    }
}

// ── drawing ───────────────────────────────────────────────────────────

/// Fill a polygon (even-odd) on `img` with `color` at `alpha`, anti-aliased
/// (4 sub-rows, exact coverage across).
pub fn fill_poly(img: &mut RgbImage, pts: &[[f32; 2]], color: [u8; 3], alpha: f32) {
    if pts.len() < 3 {
        return;
    }
    let (w, h) = (img.width() as i64, img.height() as i64);
    let y0 = pts
        .iter()
        .map(|p| p[1])
        .fold(f32::MAX, f32::min)
        .floor()
        .max(0.0) as i64;
    let y1 = (pts.iter().map(|p| p[1]).fold(f32::MIN, f32::max).ceil() as i64).min(h);
    let x0 = pts
        .iter()
        .map(|p| p[0])
        .fold(f32::MAX, f32::min)
        .floor()
        .max(0.0) as i64;
    let x1 = (pts.iter().map(|p| p[0]).fold(f32::MIN, f32::max).ceil() as i64 + 1).min(w);
    if y0 >= y1 || x0 >= x1 {
        return;
    }
    let mut acc = vec![0f32; (x1 - x0) as usize];
    let mut xs: Vec<f32> = Vec::new();
    const SUB: usize = 4;
    for py in y0..y1 {
        acc.fill(0.0);
        for sy in 0..SUB {
            let y = py as f32 + (sy as f32 + 0.5) / SUB as f32;
            xs.clear();
            for i in 0..pts.len() {
                let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                if (a[1] <= y && y < b[1]) || (b[1] <= y && y < a[1]) {
                    xs.push(a[0] + (y - a[1]) * (b[0] - a[0]) / (b[1] - a[1]));
                }
            }
            xs.sort_by(f32::total_cmp);
            for pair in xs.as_chunks::<2>().0 {
                let (l, r) = (pair[0].max(x0 as f32), pair[1].min(x1 as f32));
                if r <= l {
                    continue;
                }
                let (il, ir) = (l.floor() as i64, (r.ceil() as i64).min(x1));
                for x in il..ir {
                    let cov = (r.min(x as f32 + 1.0) - l.max(x as f32)).max(0.0);
                    acc[(x - x0) as usize] += cov / SUB as f32;
                }
            }
        }
        for (i, a) in acc.iter().enumerate() {
            let a = (a.min(1.0) * alpha).clamp(0.0, 1.0);
            if a <= 0.0 {
                continue;
            }
            let p = img.get_pixel_mut((x0 + i as i64) as u32, py as u32);
            for c in 0..3 {
                p[c] = (p[c] as f32 + (color[c] as f32 - p[c] as f32) * a).round() as u8;
            }
        }
    }
}

/// A polyline `width` px wide.
pub fn stroke(img: &mut RgbImage, pts: &[[f32; 2]], width: f32, color: [u8; 3], alpha: f32) {
    let hw = width / 2.0;
    for s in pts.windows(2) {
        let (a, b) = (s[0], s[1]);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = (dx * dx + dy * dy).sqrt();
        if len <= 0.0 {
            continue;
        }
        let (nx, ny) = (-dy / len * hw, dx / len * hw);
        fill_poly(
            img,
            &[
                [a[0] + nx, a[1] + ny],
                [b[0] + nx, b[1] + ny],
                [b[0] - nx, b[1] - ny],
                [a[0] - nx, a[1] - ny],
            ],
            color,
            alpha,
        );
    }
}

fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    std::array::from_fn(|i| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t).round() as u8)
}

fn light(c: [u8; 3]) -> bool {
    (0.299 * c[0] as f32 + 0.587 * c[1] as f32 + 0.114 * c[2] as f32) > 150.0
}

/// Half an ellipse below the shoulder line (`a` across, `b` down), left to
/// right, with points above `floor(x)` pushed down to it.
fn arc(a: f32, b: f32, n: usize, floor: impl Fn(f32) -> f32) -> Vec<[f32; 2]> {
    (0..=n)
        .map(|i| {
            let t = std::f32::consts::PI * (1.0 - i as f32 / n as f32);
            let (x, y) = (a * t.cos(), b * t.sin());
            [x, y.max(floor(x))]
        })
        .collect()
}

/// The shoulder line's height at `x`, shirt inches.
fn shoulder_y(x: f32) -> f32 {
    ((x.abs() - 3.6) * (1.7 / 6.1)).max(0.0)
}

/// The shirt's shapes in shirt inches (origin at the middle of the shoulder
/// line, y down): the outline, the inside seen through the neck (front
/// only), the collar rib and the sleeve seams.
pub struct Silhouette {
    pub outline: Vec<[f32; 2]>,
    pub inside: Option<Vec<[f32; 2]>>,
    pub rib: Vec<[f32; 2]>,
    pub seams: Vec<Vec<[f32; 2]>>,
}

/// The shirt's extent, shirt inches: left, top, right, bottom.
pub const SHIRT_BOUNDS: [f32; 4] = [-15.4, 0.0, 15.4, 28.7];

pub fn silhouette(back: bool) -> Silhouette {
    let right: Vec<[f32; 2]> = vec![
        [3.6, 0.0],
        [9.7, 1.7],
        [15.4, 7.6],
        [13.0, 10.6],
        [10.7, 8.3],
        [10.5, 14.0],
        [10.6, 20.0],
        [11.0, 28.4],
        [5.5, 28.6],
        [0.0, 28.7],
    ];
    let mut outline = right.clone();
    outline.extend(right.iter().rev().skip(1).map(|p| [-p[0], p[1]]));
    // Across the top: the back of the collar (seen from the front) or the
    // back neckline, left to right, back to the start.
    let top_b = if back { 1.0 } else { 0.9 };
    let top = arc(3.6, top_b, 24, |_| f32::MIN);
    outline.extend(top.iter().skip(1).take(top.len() - 2));
    let (inside, rib) = if back {
        let inner = arc(3.6, 1.0, 24, |_| f32::MIN);
        let outer = arc(4.3, 1.75, 24, shoulder_y);
        let mut rib = inner;
        rib.extend(outer.into_iter().rev());
        (None, rib)
    } else {
        let front = arc(3.6, 3.6, 32, |_| f32::MIN);
        let mut inside = arc(3.6, 0.9, 24, |_| f32::MIN);
        inside.extend(front.iter().rev().copied());
        let outer = arc(4.35, 4.4, 32, shoulder_y);
        let mut rib = front;
        rib.extend(outer.into_iter().rev());
        (Some(inside), rib)
    };
    let seams = vec![
        vec![[9.7, 1.7], [10.3, 5.0], [10.7, 8.3]],
        vec![[-9.7, 1.7], [-10.3, 5.0], [-10.7, 8.3]],
    ];
    Silhouette {
        outline,
        inside,
        rib,
        seams,
    }
}

/// The design as it prints: solid or clear at the export's thresholds.
pub fn hard_image(img: &RgbaImage, screened: bool) -> RgbaImage {
    let t = if screened {
        opendtf_rip::export::DOT_THRESHOLD
    } else {
        opendtf_rip::export::print_threshold()
    };
    let mut out = img.clone();
    for p in out.pixels_mut() {
        p[3] = if p[3] > t { 255 } else { 0 };
    }
    out
}

/// Blend `design` (solid or clear) scaled to `w × h` px at `(x, y)` over
/// `img`: the shirt shows wherever it's clear.
fn blend_design(img: &mut RgbImage, design: &RgbaImage, x: f32, y: f32, w: u32, h: u32) {
    if w == 0 || h == 0 || design.width() == 0 || design.height() == 0 {
        return;
    }
    let st = ArtworkStage::new(design, w, h, false, 0);
    let mut rows = vec![0u8; w as usize * h as usize * 4];
    st.rows(0, &mut rows);
    let (x, y) = (x.round() as i64, y.round() as i64);
    for yy in 0..h as i64 {
        let ty = y + yy;
        if ty < 0 || ty >= img.height() as i64 {
            continue;
        }
        for xx in 0..w as i64 {
            let tx = x + xx;
            if tx < 0 || tx >= img.width() as i64 {
                continue;
            }
            let s = &rows[((yy * w as i64 + xx) * 4) as usize..][..4];
            let a = s[3] as f32 / 255.0;
            if a <= 0.0 {
                continue;
            }
            let p = img.get_pixel_mut(tx as u32, ty as u32);
            for c in 0..3 {
                p[c] = (p[c] as f32 + (s[c] as f32 - p[c] as f32) * a).round() as u8;
            }
        }
    }
}

/// A drawn mockup and where things landed on it (pixels; the geometry is
/// for the tests).
#[cfg_attr(not(test), allow(dead_code))]
pub struct Mockup {
    pub img: RgbImage,
    /// Pixels per shirt inch.
    pub ppi: f32,
    /// Where the shirt's origin (the middle of the shoulder line) is.
    pub origin: [f32; 2],
    /// The design's box: x, y, w, h.
    pub design: [f32; 4],
}

/// The design (solid or clear, [`hard_image`]) `w_in × h_in` at its
/// placement on a shirt in `shirt`, in a `w × h` px box; `inset` (the dots
/// up close) at `inset` = (center, radius, zoom) in px.
#[allow(clippy::too_many_arguments)]
pub fn mockup(
    w: u32,
    h: u32,
    shirt: [u8; 3],
    placement: Placement,
    design: Option<&RgbaImage>,
    w_in: f32,
    h_in: f32,
    inset: Option<([f32; 2], f32, f32)>,
) -> Mockup {
    let mut img = RgbImage::from_pixel(w.max(1), h.max(1), Rgb(BACKDROP));
    let [l, t, r, b] = SHIRT_BOUNDS;
    let pad = 0.06;
    let ppi =
        ((w as f32 * (1.0 - 2.0 * pad)) / (r - l)).min((h as f32 * (1.0 - 2.0 * pad)) / (b - t));
    let origin = [w as f32 / 2.0, (h as f32 - (b - t) * ppi) / 2.0 - t * ppi];
    let to = |p: &[f32; 2]| [origin[0] + p[0] * ppi, origin[1] + p[1] * ppi];
    let sil = silhouette(placement.back());
    let (edge, inside, rib) = if light(shirt) {
        (
            mix(shirt, [0, 0, 0], 0.32),
            mix(shirt, [0, 0, 0], 0.22),
            mix(shirt, [0, 0, 0], 0.07),
        )
    } else {
        (
            mix(shirt, [255, 255, 255], 0.28),
            mix(shirt, [0, 0, 0], 0.4),
            mix(shirt, [255, 255, 255], 0.07),
        )
    };
    let outline: Vec<[f32; 2]> = sil.outline.iter().map(to).collect();
    fill_poly(&mut img, &outline, shirt, 1.0);
    if let Some(ins) = &sil.inside {
        let pts: Vec<[f32; 2]> = ins.iter().map(to).collect();
        fill_poly(&mut img, &pts, inside, 1.0);
    }
    let pts: Vec<[f32; 2]> = sil.rib.iter().map(to).collect();
    fill_poly(&mut img, &pts, rib, 1.0);
    stroke(&mut img, &pts, (ppi * 0.06).max(1.0), edge, 0.6);
    for s in &sil.seams {
        let pts: Vec<[f32; 2]> = s.iter().map(to).collect();
        stroke(&mut img, &pts, (ppi * 0.05).max(1.0), edge, 0.5);
    }
    let mut closed = outline.clone();
    closed.push(outline[0]);
    stroke(&mut img, &closed, (ppi * 0.07).max(1.0), edge, 0.9);
    // The design at its real size, centered on the print area.
    let (cx, top, _) = placement.area();
    let (dw, dh) = (w_in * ppi, h_in * ppi);
    let (dx, dy) = (origin[0] + cx * ppi - dw / 2.0, origin[1] + top * ppi);
    if let Some(d) = design {
        blend_design(
            &mut img,
            d,
            dx,
            dy,
            dw.round().max(1.0) as u32,
            dh.round().max(1.0) as u32,
        );
        if let Some((c, rad, zoom)) = inset {
            draw_inset(&mut img, d, w_in, shirt, c, rad, zoom, edge);
        }
    }
    Mockup {
        img,
        ppi,
        origin,
        design: [dx, dy, dw, dh],
    }
}

/// The dots up close: the middle of the design `zoom` × actual size in a
/// circle of radius `rad` px at `c`, over the shirt color.
#[allow(clippy::too_many_arguments)]
fn draw_inset(
    img: &mut RgbImage,
    design: &RgbaImage,
    w_in: f32,
    shirt: [u8; 3],
    c: [f32; 2],
    rad: f32,
    zoom: f32,
    edge: [u8; 3],
) {
    // The circle shows a 0.6 in square of the design (`zoom` is what that
    // makes on the page; the caption says it).
    let _ = zoom;
    let dpi = design.width() as f32 / w_in.max(0.01);
    let crop = (0.6 * dpi).round().max(4.0) as u32;
    let (cw, ch) = (crop.min(design.width()), crop.min(design.height()));
    let x0 = (design.width() - cw) / 2;
    let y0 = (design.height() - ch) / 2;
    let part = image::imageops::crop_imm(design, x0, y0, cw, ch).to_image();
    let side = (2.0 * rad).round().max(2.0) as u32;
    let mut tile = RgbImage::from_pixel(side, side, Rgb(shirt));
    // Nearest-neighbor: the dots stay crisp.
    let up = image::imageops::resize(&part, side, side, image::imageops::FilterType::Nearest);
    for (x, y, p) in up.enumerate_pixels() {
        if p[3] == 255 {
            tile.put_pixel(x, y, Rgb([p[0], p[1], p[2]]));
        }
    }
    let (ox, oy) = (c[0] - rad, c[1] - rad);
    for y in 0..side {
        for x in 0..side {
            let (dx, dy) = (x as f32 + 0.5 - rad, y as f32 + 0.5 - rad);
            let d = (dx * dx + dy * dy).sqrt();
            let a = (rad - d + 0.5).clamp(0.0, 1.0);
            if a <= 0.0 {
                continue;
            }
            let (tx, ty) = ((ox + x as f32) as i64, (oy + y as f32) as i64);
            if tx < 0 || ty < 0 || tx >= img.width() as i64 || ty >= img.height() as i64 {
                continue;
            }
            let s = tile.get_pixel(x, y);
            let p = img.get_pixel_mut(tx as u32, ty as u32);
            for k in 0..3 {
                p[k] = (p[k] as f32 + (s[k] as f32 - p[k] as f32) * a).round() as u8;
            }
        }
    }
    let ring: Vec<[f32; 2]> = (0..=64)
        .map(|i| {
            let t = i as f32 / 64.0 * std::f32::consts::TAU;
            [c[0] + rad * t.cos(), c[1] + rad * t.sin()]
        })
        .collect();
    stroke(img, &ring, (rad * 0.03).max(1.0), edge, 1.0);
}

/// Draw `page` (its image 0 the mockup) at `dpi`; text through the system's
/// Arial (Helvetica's metrics), skipped if no font is found.
pub fn raster(page: &pdf::Page, dpi: f32) -> RgbImage {
    let k = dpi / 72.0;
    let (w, h) = (
        (page.size[0] * k).round() as u32,
        (page.size[1] * k).round() as u32,
    );
    let mut img = RgbImage::from_pixel(w.max(1), h.max(1), Rgb([255, 255, 255]));
    for op in &page.ops {
        match op {
            Op::Rect { at, size, color } => {
                let (x, y, ww, hh) = (at[0] * k, at[1] * k, size[0] * k, size[1] * k);
                fill_poly(
                    &mut img,
                    &[[x, y], [x + ww, y], [x + ww, y + hh], [x, y + hh]],
                    *color,
                    1.0,
                );
            }
            Op::Line {
                from,
                to,
                width,
                color,
            } => stroke(
                &mut img,
                &[[from[0] * k, from[1] * k], [to[0] * k, to[1] * k]],
                (width * k).max(1.0),
                *color,
                1.0,
            ),
            Op::Image { at, size, image } => {
                let Some(src) = page.images.get(*image) else {
                    continue;
                };
                let (bw, bh) = (
                    (size[0] * k).round().max(1.0) as u32,
                    (size[1] * k).round().max(1.0) as u32,
                );
                let scaled = if src.dimensions() == (bw, bh) {
                    src.clone()
                } else {
                    image::imageops::resize(src, bw, bh, image::imageops::FilterType::Triangle)
                };
                image::imageops::overlay(
                    &mut img,
                    &scaled,
                    (at[0] * k).round() as i64,
                    (at[1] * k).round() as i64,
                );
            }
            Op::Text {
                x,
                y,
                size,
                font,
                color,
                align,
                text,
            } => {
                if text.trim().is_empty() {
                    continue;
                }
                let x = match align {
                    Align::Left => *x,
                    Align::Right => *x - pdf::text_width(text, *size, *font),
                };
                draw_text(&mut img, text, x * k, y * k, *size, *font, *color, dpi);
            }
        }
    }
    img
}

#[allow(clippy::too_many_arguments)]
fn draw_text(
    img: &mut RgbImage,
    t: &str,
    x: f32,
    base: f32,
    size: f32,
    font: Font,
    color: [u8; 3],
    dpi: f32,
) {
    let spec = crate::textart::TextSpec {
        text: t.to_string(),
        font: match font {
            Font::Regular => 0,
            Font::Bold => 1,
        },
        font_file: None,
        size_pt: size,
        color,
        align: crate::textart::TextAlign::Left,
        ..Default::default()
    };
    let (Ok(lay), Ok(px)) = (
        crate::textart::layout(&spec, dpi),
        crate::textart::render_at(&spec, dpi),
    ) else {
        return;
    };
    let Some(line) = lay.lines.first() else {
        return;
    };
    let left = line.xs.first().copied().unwrap_or(0.0);
    let (ox, oy) = ((x - left).round() as i64, (base - line.base).round() as i64);
    for (sx, sy, p) in px.enumerate_pixels() {
        let a = p[3] as f32 / 255.0;
        if a <= 0.0 {
            continue;
        }
        let (tx, ty) = (ox + sx as i64, oy + sy as i64);
        if tx < 0 || ty < 0 || tx >= img.width() as i64 || ty >= img.height() as i64 {
            continue;
        }
        let q = img.get_pixel_mut(tx as u32, ty as u32);
        for c in 0..3 {
            q[c] = (q[c] as f32 + (p[c] as f32 - q[c] as f32) * a).round() as u8;
        }
    }
}

// ── making a proof ────────────────────────────────────────────────────

/// Everything a proof is made from (owned: it runs off the UI thread).
#[derive(Clone)]
pub struct Input {
    pub spec: Spec,
    pub item: print::SheetItem,
    pub pending: Option<Pending>,
    pub screened: bool,
}

/// What a preview was made for.
#[derive(Debug, Clone, PartialEq)]
pub struct Key {
    spec: Spec,
    source: usize,
    stale: bool,
}

/// A made proof page: the page (its mockup as image 0) at `dpi`.
pub struct Made {
    pub page: pdf::Page,
    pub dpi: f32,
}

impl Input {
    /// The design as it prints, solid or clear.
    fn design(&self) -> RgbaImage {
        let img = match &self.pending {
            Some((src, e, h)) => crate::process(src.clone(), *e, *h).out,
            None => self.item.image.clone(),
        };
        let fitted = print::fit_image(&img, self.item.w_mm, self.item.h_mm);
        hard_image(&fitted, self.screened)
    }

    /// The page with its mockup drawn at `dpi`.
    pub fn make(&self, dpi: f32) -> Made {
        let design = self.design();
        let mut page = layout(&self.spec);
        let b = mockup_box(self.spec.page);
        let k = dpi / 72.0;
        let inset = self.spec.dots.then(|| {
            let (c, r, zoom) = inset_geom(b);
            ([c[0] * k, c[1] * k], r * k, zoom)
        });
        let m = mockup(
            (b[2] * k).round() as u32,
            (b[3] * k).round() as u32,
            self.spec.shirt,
            self.spec.placement,
            Some(&design),
            self.spec.w_in,
            self.spec.h_in,
            inset,
        );
        page.images.push(m.img);
        Made { page, dpi }
    }
}

/// The bytes of a saved proof.
pub fn encode(made: &Made, format: Format) -> Result<Vec<u8>, String> {
    match format {
        Format::Pdf => Ok(made.page.to_pdf()),
        Format::Png | Format::Jpg => {
            let img = raster(&made.page, made.dpi);
            let dpi = made.dpi.round().clamp(1.0, 65_535.0) as u32;
            let err = |e: &dyn std::fmt::Display| format!("Couldn't encode the proof: {e}");
            let mut out = Vec::new();
            if format == Format::Png {
                // The page's resolution in pHYs, so it opens at Letter / A4.
                let mut enc = png::Encoder::new(&mut out, img.width(), img.height());
                enc.set_color(png::ColorType::Rgb);
                enc.set_depth(png::BitDepth::Eight);
                let ppm = opendtf_rip::export::dots_per_meter(dpi);
                enc.set_pixel_dims(Some(png::PixelDimensions {
                    xppu: ppm,
                    yppu: ppm,
                    unit: png::Unit::Meter,
                }));
                enc.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
                let mut w = enc.write_header().map_err(|e| err(&e))?;
                w.write_image_data(img.as_raw()).map_err(|e| err(&e))?;
                w.finish().map_err(|e| err(&e))?;
            } else {
                let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 92);
                enc.set_pixel_density(image::codecs::jpeg::PixelDensity::dpi(dpi as u16));
                enc.encode_image(&img).map_err(|e| err(&e))?;
            }
            Ok(out)
        }
    }
}

/// The dialog's preview.
pub struct Preview {
    pub key: Key,
    pub px: RgbImage,
}

/// The Customer proof dialog.
pub struct ProofUi {
    pub open: bool,
    /// The design (sheet index).
    pub item: usize,
    pub shirt: [u8; 3],
    pub shop: TextEdit,
    pub note: TextEdit,
    job: Latest<Preview>,
    asked: Option<Key>,
    pub preview: Option<Pixels>,
    shown: Option<Key>,
    save_job: Latest<Result<PathBuf, String>>,
    pub saving: bool,
    pub done: Option<Result<PathBuf, String>>,
    /// A fixed date for the page (scenes); else today.
    pub date_ms: Option<i64>,
}

impl Default for ProofUi {
    fn default() -> Self {
        Self {
            open: false,
            item: 0,
            shirt: opendtf_rip::knockout::BLACK,
            shop: TextEdit::new(""),
            note: TextEdit::new(""),
            job: Latest::default(),
            asked: None,
            preview: None,
            shown: None,
            save_job: Latest::default(),
            saving: false,
            done: None,
            date_ms: None,
        }
    }
}

impl ProofUi {
    pub fn set_waker(&mut self, w: rune::Waker) {
        self.job.set_waker(w.clone());
        self.save_job.set_waker(w);
    }
}

impl State {
    pub fn proof_prefs(&self) -> &ProofPrefs {
        &self.prefs.prefs.proof
    }

    /// The page size: Letter, or A4 with millimeters as the units.
    pub fn proof_page(&self) -> [f32; 2] {
        if self.inch { pdf::LETTER } else { pdf::A4 }
    }

    /// File › Customer proof…: for the selected design (else the first).
    pub fn open_proof(&mut self) {
        let i = self.primary().unwrap_or(0);
        self.open_proof_for(i);
    }

    /// Customer proof… for design `i`, its shirt starting from the design's
    /// knockout shirt (else the preview garment, else black).
    pub fn open_proof_for(&mut self, i: usize) {
        if i >= self.items.len() {
            self.message = Some("Add artwork first: a proof needs a design.".into());
            return;
        }
        self.export.menu = None;
        self.cost_open = false;
        if self.primary() != Some(i) {
            self.select(Some(i));
        }
        let p = self.prefs.prefs.proof.clone();
        self.proof.item = i;
        self.proof.shirt = self
            .shirt_for(&self.items[i])
            .unwrap_or(opendtf_rip::knockout::BLACK);
        self.proof.shop = TextEdit::new(p.shop);
        self.proof.note = TextEdit::new(p.note);
        self.proof.done = None;
        self.proof.open = true;
        self.refresh_proof();
    }

    pub fn close_proof(&mut self) {
        self.commit_proof_text();
        self.proof.open = false;
        self.proof.job.cancel();
        self.proof.asked = None;
        self.proof.done = None;
        if matches!(
            self.picker.as_ref().map(|p| p.target),
            Some(crate::colorpick::ColorTarget::Proof)
        ) {
            self.close_picker();
        }
    }

    /// Change the remembered proof settings.
    pub fn set_proof(&mut self, f: impl FnOnce(&mut ProofPrefs)) {
        let mut p = self.prefs.prefs.proof.clone();
        f(&mut p);
        if p != self.prefs.prefs.proof {
            self.set_prefs(|q| q.proof = p);
        }
        self.proof.done = None;
        self.refresh_proof();
    }

    /// The shop name and note fields into the preferences.
    pub fn commit_proof_text(&mut self) {
        let (shop, note) = (self.proof.shop.text.clone(), self.proof.note.text.clone());
        let p = &self.prefs.prefs.proof;
        if p.shop != shop || p.note != note {
            self.set_proof(|p| {
                p.shop = shop;
                p.note = note;
            });
        }
    }

    /// The price line: one finished shirt (the transfer as the sheet
    /// prices it, the blank and the pressing).
    pub fn proof_price(&self, i: usize) -> Option<String> {
        let t = self.item_price(i)?;
        Some(format!("{} per shirt", self.money(self.pricing().shirt(t))))
    }

    fn proof_spec(&self) -> Option<Spec> {
        let i = self.proof.item;
        let it = self.items.get(i)?;
        let p = self.proof_prefs();
        let stem = it
            .name
            .rsplit_once('.')
            .map_or(it.name.as_str(), |(s, _)| s)
            .to_string();
        let date =
            crate::pricing::long_date(self.proof.date_ms.unwrap_or_else(crate::queue::now_ms));
        Some(Spec {
            page: self.proof_page(),
            shop: self.proof.shop.text.clone(),
            date,
            design: stem,
            size: p.size.then(|| self.fmt_size(it.w_mm, it.h_mm())),
            shirt_line: format!(
                "{} · {}",
                crate::look::shirt_name(Some(self.proof.shirt)),
                p.placement.name().to_lowercase()
            ),
            price: if p.price { self.proof_price(i) } else { None },
            note: self.proof.note.text.clone(),
            approval: p.approval,
            dots: p.dots,
            shirt: self.proof.shirt,
            placement: p.placement,
            w_in: it.w_mm / 25.4,
            h_in: it.h_mm() / 25.4,
        })
    }

    fn proof_input(&self) -> Option<Input> {
        let spec = self.proof_spec()?;
        let i = self.proof.item;
        let it = &self.items[i];
        let (item, pending) = self.sheet_jobs().swap_remove(i);
        Some(Input {
            spec,
            item,
            pending,
            screened: it.halftone.is_some() || it.edits.knockout.is_some(),
        })
    }

    fn proof_key(&self) -> Option<Key> {
        let it = self.items.get(self.proof.item)?;
        Some(Key {
            spec: self.proof_spec()?,
            source: Arc::as_ptr(&it.image) as usize ^ Arc::as_ptr(&it.source) as usize,
            stale: it.stale(),
        })
    }

    /// Make the preview again if anything on the page changed.
    pub fn refresh_proof(&mut self) {
        if !self.proof.open {
            return;
        }
        let Some(key) = self.proof_key() else {
            return;
        };
        if self.proof.asked.as_ref() == Some(&key) {
            return;
        }
        let Some(input) = self.proof_input() else {
            return;
        };
        self.proof.asked = Some(key.clone());
        let work = move |input: Input| {
            let made = input.make(PREVIEW_DPI * 2.0);
            Preview {
                key,
                px: raster(&made.page, made.dpi),
            }
        };
        if crate::headless() || cfg!(test) {
            let p = work(input);
            self.install_proof(p);
        } else {
            self.proof.job.request(input, work);
        }
    }

    fn install_proof(&mut self, p: Preview) {
        let rgba = image::DynamicImage::ImageRgb8(p.px).to_rgba8();
        self.proof.preview = Some(Pixels::from_rgba(
            rgba.width(),
            rgba.height(),
            rgba.into_raw(),
        ));
        self.proof.shown = Some(p.key);
    }

    /// The preview is for the page as it is now.
    pub fn proof_current(&self) -> bool {
        self.proof.shown.is_some() && self.proof.shown == self.proof_key()
    }

    /// Pick up a finished preview or save. True when something changed.
    pub fn poll_proof(&mut self) -> bool {
        let mut changed = false;
        if let Some(p) = self.proof.job.take() {
            self.install_proof(p);
            changed = true;
        }
        if self.proof.open && self.proof_key() != self.proof.asked {
            self.refresh_proof();
            changed = true;
        }
        if let Some(r) = self.proof.save_job.take() {
            self.proof_saved(r);
            changed = true;
        }
        changed
    }

    fn proof_saved(&mut self, r: Result<PathBuf, String>) {
        self.proof.saving = false;
        self.message = Some(match &r {
            Ok(p) => format!("Saved the proof as {}.", p.display()),
            Err(e) => e.clone(),
        });
        self.proof.done = Some(r);
    }

    /// The default file name: "tiger-proof.pdf".
    pub fn proof_file_name(&self) -> String {
        let stem = self
            .items
            .get(self.proof.item)
            .map(|it| {
                crate::export::sanitize(
                    it.name
                        .rsplit_once('.')
                        .map_or(it.name.as_str(), |(s, _)| s),
                )
            })
            .unwrap_or_else(|| "design".into());
        format!("{stem}-proof.{}", self.proof_prefs().format.ext())
    }

    /// Save proof…: ask where, then make and write it.
    pub fn request_save_proof(&mut self, tx: &mut rune::Tx) {
        if self.proof.saving {
            return;
        }
        self.commit_proof_text();
        let f = self.proof_prefs().format;
        let options = rune::FileDialogOptions {
            title: "Save proof".into(),
            file_name: Some(self.proof_file_name()),
            filters: vec![(
                format!("{} file", f.name()),
                match f {
                    Format::Jpg => vec!["jpg".into(), "jpeg".into()],
                    _ => vec![f.ext().into()],
                },
            )],
            ..Default::default()
        };
        tx.save_file(options, move |s: &mut State, result, _| match result {
            Ok(Some(path)) => {
                let ok = path.extension().is_some_and(|e| {
                    let e = e.to_string_lossy().to_ascii_lowercase();
                    e == f.ext() || (f == Format::Jpg && e == "jpeg")
                });
                let path = if ok {
                    path
                } else {
                    path.with_extension(f.ext())
                };
                s.save_proof_to(&path);
            }
            Ok(None) => {}
            Err(e) => s.message = Some(format!("Save dialog failed: {e}")),
        });
    }

    /// Make the proof and write it to `path` (off the UI thread).
    pub fn save_proof_to(&mut self, path: &Path) {
        let Some(input) = self.proof_input() else {
            return;
        };
        let format = self.proof_prefs().format;
        let path = path.to_path_buf();
        self.proof.saving = true;
        self.proof.done = None;
        let work = move |input: Input| -> Result<PathBuf, String> {
            crate::safety::catching(|| {
                let made = input.make(SAVE_DPI);
                let bytes = encode(&made, format)?;
                crate::project::write_atomic(&path, &bytes)?;
                Ok(path.clone())
            })
            .unwrap_or_else(|m| Err(format!("Making the proof crashed: {m}")))
        };
        if crate::headless() || cfg!(test) {
            let r = work(input);
            self.proof_saved(r);
        } else {
            self.proof.save_job.request(input, work);
        }
    }
}

// ── headless scenes ──────────────────────────────────────────────────

/// The proof dialog: the tiger on a black shirt, full front, priced.
pub fn scene_dialog(s: &mut State) {
    if !crate::scenes::order_sheet(s, true) {
        crate::scenes::scene_sheet_pub(s);
    }
    let i = s
        .items
        .iter()
        .position(|it| it.name.contains("tiger"))
        .unwrap_or(0);
    let dpi = s.items[i].edit_dpi();
    s.items[i].edits.knockout = Some(opendtf_rip::knockout::Knockout::for_garment(
        opendtf_rip::knockout::BLACK,
        dpi,
    ));
    crate::scenes::render_all_now(s);
    s.prefs.prefs.proof = ProofPrefs {
        shop: "Sample Shop".into(),
        ..Default::default()
    };
    s.proof.date_ms = Some(1_797_955_200_000);
    s.open_proof_for(i);
    s.message = None;
    // Render-only: with `OPENDTF_PROOF_OUT` set, also save the page as PNG.
    if let Some(out) = std::env::var_os("OPENDTF_PROOF_OUT") {
        s.prefs.prefs.proof.format = Format::Png;
        s.save_proof_to(Path::new(&out));
        s.prefs.prefs.proof.format = Format::Pdf;
        s.proof.done = None;
        s.message = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Item;
    use image::Rgba;

    const RED: [u8; 3] = [200, 20, 20];

    fn solid(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_pixel(w, h, Rgba([RED[0], RED[1], RED[2], 255]))
    }

    fn px(m: &Mockup, x_in: f32, y_in: f32) -> [u8; 3] {
        let x = (m.origin[0] + x_in * m.ppi) as u32;
        let y = (m.origin[1] + y_in * m.ppi) as u32;
        m.img.get_pixel(x, y).0
    }

    /// Full front and back: a 12 in design is 12 shirt inches wide, centered,
    /// its top 6 in (front) or 3.5 in (back) below the shoulder line; left
    /// chest: a 4 in design centered 4.25 in to the wearer's left.
    #[test]
    fn the_design_sits_at_its_real_size_for_the_placement() {
        let navy = [0x1f, 0x2a, 0x44];
        for (pl, w_in, h_in) in [
            (Placement::FullFront, 12.0, 8.0),
            (Placement::Back, 12.0, 8.0),
            (Placement::LeftChest, 4.0, 3.0),
        ] {
            let d = solid(400, (400.0 * h_in / w_in) as u32);
            let m = mockup(900, 800, navy, pl, Some(&d), w_in, h_in, None);
            let (cx, top, area_w) = pl.area();
            assert!((m.design[2] - w_in * m.ppi).abs() < 1.0, "{pl:?}");
            assert!((m.design[2] / m.ppi - area_w).abs() < 0.01, "{pl:?}");
            let mid_x = (m.design[0] + m.design[2] / 2.0 - m.origin[0]) / m.ppi;
            assert!((mid_x - cx).abs() < 0.05, "{pl:?}: {mid_x}");
            assert!(((m.design[1] - m.origin[1]) / m.ppi - top).abs() < 0.05);
            // The design's middle is the design; beside it, the shirt.
            assert_eq!(px(&m, cx, top + h_in / 2.0), RED, "{pl:?}");
            assert_eq!(px(&m, cx, top + h_in + 2.0), navy, "{pl:?}");
            // Outside the shirt: the backdrop.
            assert_eq!(px(&m, 0.0, -0.5), BACKDROP);
        }
        // The shirt scale is that of a 22 in wide adult shirt: the body at
        // the hem is 22 in across.
        let m = mockup(900, 800, navy, Placement::FullFront, None, 1.0, 1.0, None);
        assert_eq!(px(&m, 10.8, 28.0), navy);
        assert_eq!(px(&m, 11.4, 28.0), BACKDROP);
    }

    /// The front shows the neck opening (the inside of the shirt, darker);
    /// the back has a high back neckline instead.
    #[test]
    fn front_and_back_views_differ_at_the_neck() {
        let white = [245, 245, 245];
        let f = mockup(600, 600, white, Placement::FullFront, None, 1.0, 1.0, None);
        let b = mockup(600, 600, white, Placement::Back, None, 1.0, 1.0, None);
        let fp = px(&f, 0.0, 2.2);
        assert!(fp[0] < 230, "inside the neck: {fp:?}");
        assert_eq!(px(&b, 0.0, 2.2), white);
    }

    /// The shirt shows between halftone dots and through clear parts.
    #[test]
    fn the_shirt_shows_through_clear_parts() {
        // Stripes 40 px wide: ink, clear, ink, clear…
        let d = RgbaImage::from_fn(400, 200, |x, _| {
            Rgba([
                RED[0],
                RED[1],
                RED[2],
                if (x / 40) % 2 == 0 { 255 } else { 0 },
            ])
        });
        let shirt = [10, 10, 12];
        let m = mockup(
            1200,
            1100,
            shirt,
            Placement::FullFront,
            Some(&d),
            12.0,
            6.0,
            None,
        );
        let at = |fx: f32| {
            let x = (m.design[0] + m.design[2] * fx) as u32;
            let y = (m.design[1] + m.design[3] / 2.0) as u32;
            m.img.get_pixel(x, y).0
        };
        assert_eq!(at(0.05), RED);
        assert_eq!(at(0.15), shirt);
        // Soft edges print solid or not at all: the hard image.
        let soft = RgbaImage::from_fn(10, 1, |x, _| Rgba([0, 0, 0, (x * 25) as u8]));
        let h = hard_image(&soft, true);
        assert!(h.pixels().all(|p| p[3] == 0 || p[3] == 255));
        assert_eq!(h.get_pixel(5, 0)[3], 0, "half coverage of dots");
        assert_eq!(
            hard_image(&soft, false).get_pixel(1, 0)[3],
            255,
            "print threshold"
        );
    }

    fn state() -> State {
        let mut s = State::default();
        let img = solid(600, 860);
        s.items.push(Item::new("tiger.png", img, 6.0 * 25.4));
        crate::scenes::render_all_now(&mut s);
        s.select(Some(0));
        s.prefs.prefs.proof = ProofPrefs {
            shop: "Sample Shop".into(),
            ..Default::default()
        };
        s.proof.date_ms = Some(1_797_955_200_000);
        s
    }

    #[test]
    fn the_page_has_the_rows_price_note_and_approval() {
        let mut s = state();
        s.open_proof();
        assert!(s.proof.open && s.proof.preview.is_some() && s.proof_current());
        let spec = s.proof_spec().unwrap();
        assert_eq!(spec.page, pdf::LETTER, "inches: Letter");
        assert_eq!(spec.design, "tiger");
        assert_eq!(spec.size.as_deref(), Some("6.00 × 8.60 in"));
        assert_eq!(spec.shirt_line, "Black · full front");
        // 51.6 sq in × $0.06 = $3.10 → $3.25, + $6.00 + $2.75.
        assert_eq!(spec.price.as_deref(), Some("$12.00 per shirt"));
        let page = layout(&spec);
        let texts: Vec<&str> = page
            .ops
            .iter()
            .filter_map(|o| match o {
                Op::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        for t in [
            "Sample Shop",
            "Design",
            "Print size",
            "Shirt",
            "Price",
            "$12.00 per shirt",
            NOTE,
            "Approved by",
            "Date",
        ] {
            assert!(texts.contains(&t), "{t}: {texts:?}");
        }
        assert!(texts.iter().any(|t| t.starts_with("Proof · ")));
        // Options off: no price, no approval line; millimeters: A4.
        s.set_proof(|p| {
            p.price = false;
            p.approval = false;
            p.size = false;
        });
        s.inch = false;
        let spec = s.proof_spec().unwrap();
        assert_eq!(spec.page, pdf::A4);
        assert!(spec.price.is_none() && spec.size.is_none() && !spec.approval);
    }

    #[test]
    fn proofs_save_as_pdf_jpg_and_png() {
        let dir = std::env::temp_dir().join(format!("opendtf-proof-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = state();
        s.open_proof();
        assert_eq!(s.proof_file_name(), "tiger-proof.pdf");
        for f in Format::ALL {
            s.set_proof(|p| p.format = f);
            let path = dir.join(s.proof_file_name());
            s.save_proof_to(&path);
            assert!(
                matches!(&s.proof.done, Some(Ok(p)) if *p == path),
                "{:?}",
                s.proof.done
            );
            let bytes = std::fs::read(&path).unwrap();
            match f {
                Format::Pdf => {
                    assert!(bytes.starts_with(b"%PDF-1.4"));
                    let art = opendtf_rip::vector::VectorArt::from_bytes(
                        opendtf_rip::vector::VectorKind::Pdf,
                        bytes,
                        &path,
                    )
                    .unwrap();
                    assert!((art.size_mm[0] - 215.9).abs() < 0.2, "Letter");
                }
                Format::Png | Format::Jpg => {
                    let img = image::load_from_memory(&bytes).unwrap();
                    assert_eq!(
                        (img.width(), img.height()),
                        (1700, 2200),
                        "Letter at 200 dpi"
                    );
                    assert_eq!(file_dpi(&bytes), Some(200), "{f:?} carries 200 dpi");
                }
            }
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The resolution a PNG (pHYs) or JPEG (JFIF density) says it has.
    fn file_dpi(bytes: &[u8]) -> Option<u32> {
        if bytes.starts_with(b"\x89PNG") {
            let r = png::Decoder::new(std::io::Cursor::new(bytes))
                .read_info()
                .ok()?;
            let d = r.info().pixel_dims?;
            (d.unit == png::Unit::Meter && d.xppu == d.yppu)
                .then(|| (d.xppu as f64 * 0.0254).round() as u32)
        } else {
            // JFIF APP0: "JFIF\0", version (2), units (1 = per inch), X, Y.
            let at = bytes.windows(5).position(|w| w == b"JFIF\0")?;
            let b = &bytes[at + 7..at + 12];
            (b[0] == 1 && b[1..3] == b[3..5]).then(|| u16::from_be_bytes([b[1], b[2]]) as u32)
        }
    }

    /// An A4 proof (millimeters) also says 200 dpi.
    #[test]
    fn saved_images_carry_their_resolution() {
        let mut s = state();
        s.inch = false;
        s.open_proof();
        let made = s.proof_input().unwrap().make(SAVE_DPI);
        for f in [Format::Png, Format::Jpg] {
            let bytes = encode(&made, f).unwrap();
            assert_eq!(file_dpi(&bytes), Some(200), "{f:?}");
            let img = image::load_from_memory(&bytes).unwrap();
            assert_eq!((img.width(), img.height()), (1654, 2339), "A4 at 200 dpi");
        }
    }

    #[test]
    fn proof_settings_are_remembered() {
        let mut s = state();
        s.open_proof();
        s.proof.shop = TextEdit::new("My Print Shop");
        s.set_proof(|p| {
            p.placement = Placement::Back;
            p.format = Format::Png;
        });
        s.close_proof();
        let json = serde_json::to_string(&s.prefs.prefs).unwrap();
        let back: crate::prefs::Prefs = serde_json::from_str(&json).unwrap();
        assert_eq!(back.proof.shop, "My Print Shop");
        assert_eq!(back.proof.placement, Placement::Back);
        assert_eq!(back.proof.format, Format::Png);
        let old: crate::prefs::Prefs = serde_json::from_str("{}").unwrap();
        assert_eq!(old.proof, ProofPrefs::default());
        assert_eq!(old.proof.note, NOTE);
        assert!(!old.proof.dots, "dots up close off by default");
    }

    #[test]
    fn the_proof_scene_sets_up_the_dialog() {
        let mut s = State::default();
        scene_dialog(&mut s);
        assert!(s.proof.open && s.proof.preview.is_some());
        assert_eq!(s.proof.shirt, opendtf_rip::knockout::BLACK);
    }
}
