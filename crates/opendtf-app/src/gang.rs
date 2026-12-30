//! Gang sheets: how DTF shops fill film. Quantity copies, step and repeat,
//! and auto-nest (a MaxRects box packer and a shape-aware packer that
//! interlocks irregular art on a coarse grid of each item's alpha mask).
//!
//! Everything here is plain geometry in millimeters on the film: x across the
//! roll (0 = the left edge), y down the film. The packers never overlap two
//! items (they keep `gap` between them), never go past `width` (the smaller
//! of the roll and the printable width) and try to use as little film length
//! as they can. The app side (`impl State` at the bottom) applies the results
//! as one undo step; rotations go through the edit stack (`Edits::rotate_cw`),
//! the same as Transform → Rotate 90°.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Instant;

use image::{GrayImage, RgbaImage, imageops};
use rune::Latest;
use rune_kit::NumberFieldState;

use crate::edit::{self, Edits};
use crate::{Item, State};

const EPS: f32 = 1e-3;

/// A box on the film, mm: x, y, w, h.
pub type Rect = [f32; 4];

/// `a` and `b` come closer than `gap` (or overlap).
pub fn too_close(a: Rect, b: Rect, gap: f32) -> bool {
    a[0] < b[0] + b[2] + gap - EPS
        && b[0] < a[0] + a[2] + gap - EPS
        && a[1] < b[1] + b[3] + gap - EPS
        && b[1] < a[1] + a[3] + gap - EPS
}

// ── quantity copies ───────────────────────────────────────────────────

/// Where `n` copies of `group` go (their top-left corners): on from the
/// group to the right while they fit `width`, then row after row below,
/// starting at the left edge, `gap` apart. A spot that would come closer
/// than `gap` to anything in `taken` is skipped.
pub fn copies_layout(group: Rect, n: usize, width: f32, gap: f32, taken: &[Rect]) -> Vec<[f32; 2]> {
    let [gx, gy, w, h] = group;
    let mut out: Vec<[f32; 2]> = Vec::with_capacity(n);
    let mut placed: Vec<Rect> = Vec::with_capacity(n);
    let (mut x, mut y) = (gx + w + gap, gy);
    while out.len() < n {
        if x + w > width + EPS && x > EPS {
            x = 0.0;
            y += h + gap;
            continue;
        }
        let r = [x, y, w, h];
        match taken.iter().chain(&placed).find(|t| too_close(r, **t, gap)) {
            // Jump past whatever is in the way.
            Some(t) => x = (t[0] + t[2] + gap).max(x + EPS * 10.0),
            None => {
                out.push([x, y]);
                placed.push(r);
                x += w + gap;
            }
        }
    }
    out
}

// ── step and repeat ───────────────────────────────────────────────────

/// Step and repeat settings: a grid of copies of the selection.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StepRepeat {
    pub rows: u32,
    pub cols: u32,
    /// As many columns as fit the printable width (`cols` is ignored).
    pub fill: bool,
    /// Gaps between columns and rows, mm.
    pub hgap: f32,
    pub vgap: f32,
    /// Every other row shifts right by this much, mm (a brick pattern).
    pub stagger: f32,
}

impl Default for StepRepeat {
    fn default() -> Self {
        Self {
            rows: 3,
            cols: 3,
            fill: true,
            hgap: 5.0,
            vgap: 5.0,
            stagger: 0.0,
        }
    }
}

/// A step-and-repeat grid, worked out before it is applied.
#[derive(Debug, Clone, PartialEq)]
pub struct Grid {
    pub rows: u32,
    pub cols: u32,
    /// Top-left of every cell, row by row; the first is the selection itself.
    pub cells: Vec<[f32; 2]>,
    /// Film the grid takes down the roll, mm.
    pub length_mm: f32,
    /// Every cell fits the width.
    pub fits: bool,
}

impl Grid {
    /// Copies to add (the first cell is the original).
    pub fn copies(&self) -> usize {
        self.cells.len().saturating_sub(1)
    }
}

/// The grid for `group` (the selection's bounds) on a film `width` wide.
pub fn step_repeat(group: Rect, p: &StepRepeat, width: f32) -> Grid {
    let [gx, gy, w, h] = group;
    let rows = p.rows.clamp(1, 500);
    let stagger = if rows > 1 { p.stagger.max(0.0) } else { 0.0 };
    let (hgap, vgap) = (p.hgap.max(0.0), p.vgap.max(0.0));
    let cols = if p.fill {
        let room = width - gx - stagger;
        (((room + hgap) / (w + hgap).max(EPS)) + EPS)
            .floor()
            .max(1.0) as u32
    } else {
        p.cols.max(1)
    }
    .min(500);
    let mut cells = Vec::with_capacity((rows * cols) as usize);
    let mut fits = true;
    for r in 0..rows {
        let shift = if r % 2 == 1 { stagger } else { 0.0 };
        for c in 0..cols {
            let x = gx + shift + c as f32 * (w + hgap);
            let y = gy + r as f32 * (h + vgap);
            fits &= x + w <= width + EPS;
            cells.push([x, y]);
        }
    }
    Grid {
        rows,
        cols,
        cells,
        length_mm: rows as f32 * h + (rows - 1) as f32 * vgap,
        fits,
    }
}

// ── nesting: shared types ─────────────────────────────────────────────

/// Where one item goes and how many extra clockwise quarter turns it takes.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Place {
    pub x: f32,
    pub y: f32,
    pub turn: u8,
}

/// A packing: one [`Place`] per item (input order) and the film it takes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Layout {
    pub at: Vec<Place>,
    /// Film length from y = 0 to the lowest item's bottom, mm.
    pub length: f32,
    /// Some item is wider than the film in every allowed orientation.
    pub overflow: bool,
}

/// The rotations nesting may use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Turns {
    /// Keep every item as it is.
    #[default]
    None,
    /// As is or a quarter turn.
    Quarter,
    /// Any multiple of 90° (180° matters to shapes: L's interlock that way).
    Any,
}

impl Turns {
    pub const ALL: [Turns; 3] = [Turns::None, Turns::Quarter, Turns::Any];
    pub fn name(self) -> &'static str {
        match self {
            Turns::None => "None",
            Turns::Quarter => "90°",
            Turns::Any => "Any",
        }
    }
    fn list(self) -> &'static [u8] {
        match self {
            Turns::None => &[0],
            Turns::Quarter => &[0, 1],
            Turns::Any => &[0, 1, 2, 3],
        }
    }
}

/// The order items are placed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Order {
    /// Try every order and keep the shortest result.
    #[default]
    Best,
    Area,
    Height,
    Width,
}

impl Order {
    pub const ALL: [Order; 4] = [Order::Best, Order::Area, Order::Height, Order::Width];
    pub fn name(self) -> &'static str {
        match self {
            Order::Best => "Best",
            Order::Area => "Largest",
            Order::Height => "Tallest",
            Order::Width => "Widest",
        }
    }
    fn sorted(self, sizes: &[[f32; 2]]) -> Vec<usize> {
        let key = |s: [f32; 2]| match self {
            Order::Best | Order::Area => (s[0] * s[1], s[0].max(s[1])),
            Order::Height => (s[1], s[0]),
            Order::Width => (s[0], s[1]),
        };
        let mut v: Vec<usize> = (0..sizes.len()).collect();
        // Stable: equal items keep their order (copies stay together).
        v.sort_by(|&a, &b| {
            key(sizes[b])
                .partial_cmp(&key(sizes[a]))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        v
    }
    fn tries(self) -> &'static [Order] {
        match self {
            Order::Best => &[Order::Area, Order::Height, Order::Width],
            Order::Area => &[Order::Area],
            Order::Height => &[Order::Height],
            Order::Width => &[Order::Width],
        }
    }
}

/// The packer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// Bounding boxes (MaxRects): instant.
    #[default]
    Boxes,
    /// Alpha masks on a coarse grid: irregular art interlocks.
    Shapes,
}

fn length_of(sizes: &[[f32; 2]], at: &[Place]) -> f32 {
    at.iter()
        .zip(sizes)
        .map(|(p, s)| p.y + if p.turn % 2 == 1 { s[0] } else { s[1] })
        .fold(0.0, f32::max)
}

// ── shelf packing (the old auto-nest; the baseline) ──────────────────

/// Rows left to right, tallest first, `gap` apart.
pub fn shelf(sizes: &[[f32; 2]], width: f32, gap: f32) -> Layout {
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_by(|&a, &b| sizes[b][1].total_cmp(&sizes[a][1]));
    let mut at = vec![Place::default(); sizes.len()];
    let (mut x, mut y, mut row_h) = (0.0f32, 0.0f32, 0.0f32);
    for i in order {
        let [w, h] = sizes[i];
        if x + w > width + EPS && x > 0.0 {
            x = 0.0;
            y += row_h + gap;
            row_h = 0.0;
        }
        at[i] = Place { x, y, turn: 0 };
        x += w + gap;
        row_h = row_h.max(h);
    }
    Layout {
        length: length_of(sizes, &at),
        overflow: sizes.iter().any(|s| s[0] > width + EPS),
        at,
    }
}

// ── MaxRects (bounding boxes) ─────────────────────────────────────────

/// MaxRects, bottom-left rule: each item (grown by `gap` right and down)
/// goes where its bottom edge ends up highest on the film, then leftmost.
fn maxrects_once(
    sizes: &[[f32; 2]],
    order: &[usize],
    width: f32,
    gap: f32,
    turns: &[u8],
) -> Layout {
    let bw = width + gap;
    let bh: f32 = sizes.iter().map(|s| s[0].max(s[1]) + gap).sum::<f32>() + 1.0;
    let mut free: Vec<Rect> = vec![[0.0, 0.0, bw, bh]];
    let mut at = vec![Place::default(); sizes.len()];
    let mut bottom = 0.0f32;
    let mut overflow = false;
    for &i in order {
        let [w, h] = sizes[i];
        // (bottom, x, y, turn, pw, ph)
        let mut best: Option<(f32, f32, f32, u8, f32, f32)> = None;
        for &t in turns {
            let (pw, ph) = if t % 2 == 1 {
                (h + gap, w + gap)
            } else {
                (w + gap, h + gap)
            };
            for f in &free {
                if pw <= f[2] + EPS && ph <= f[3] + EPS {
                    let cand = (f[1] + ph, f[0], f[1], t, pw, ph);
                    let better = best.is_none_or(|b| {
                        cand.0 < b.0 - EPS || ((cand.0 - b.0).abs() <= EPS && cand.1 < b.1 - EPS)
                    });
                    if better {
                        best = Some(cand);
                    }
                }
            }
        }
        let (x, y, t, pw, ph) = match best {
            Some((_, x, y, t, pw, ph)) => (x, y, t, pw, ph),
            None => {
                // Wider than the film every way: below everything, at the left.
                overflow = true;
                (0.0, bottom, 0, w + gap, h + gap)
            }
        };
        at[i] = Place { x, y, turn: t };
        bottom = bottom.max(y + ph);
        split_free(&mut free, [x, y, pw, ph]);
    }
    Layout {
        length: length_of(sizes, &at),
        at,
        overflow,
    }
}

/// Take `used` out of the free rectangles (MaxRects split and prune).
fn split_free(free: &mut Vec<Rect>, used: Rect) {
    let [ux, uy, uw, uh] = used;
    let mut out: Vec<Rect> = Vec::with_capacity(free.len() + 4);
    for &f in free.iter() {
        let [fx, fy, fw, fh] = f;
        let hit =
            ux < fx + fw - EPS && ux + uw > fx + EPS && uy < fy + fh - EPS && uy + uh > fy + EPS;
        if !hit {
            out.push(f);
            continue;
        }
        if ux > fx + EPS {
            out.push([fx, fy, ux - fx, fh]);
        }
        if ux + uw < fx + fw - EPS {
            out.push([ux + uw, fy, fx + fw - ux - uw, fh]);
        }
        if uy > fy + EPS {
            out.push([fx, fy, fw, uy - fy]);
        }
        if uy + uh < fy + fh - EPS {
            out.push([fx, uy + uh, fw, fy + fh - uy - uh]);
        }
    }
    // Drop rectangles inside others.
    let contains = |a: Rect, b: Rect| {
        b[0] >= a[0] - EPS
            && b[1] >= a[1] - EPS
            && b[0] + b[2] <= a[0] + a[2] + EPS
            && b[1] + b[3] <= a[1] + a[3] + EPS
    };
    let mut keep = vec![true; out.len()];
    for i in 0..out.len() {
        if !keep[i] {
            continue;
        }
        for j in 0..out.len() {
            if i != j && keep[j] && contains(out[j], out[i]) {
                keep[i] = false;
                break;
            }
        }
    }
    *free = out
        .into_iter()
        .zip(keep)
        .filter_map(|(r, k)| k.then_some(r))
        .collect();
}

/// The bounding-box packer: MaxRects in every order asked for (with and
/// without the allowed rotations), and the shelf layout; the shortest wins.
pub fn nest_boxes(sizes: &[[f32; 2]], width: f32, gap: f32, turns: Turns, order: Order) -> Layout {
    // A box turned 180° is the same box.
    let quarter: &[u8] = if turns == Turns::None { &[0] } else { &[0, 1] };
    let mut best = shelf(sizes, width, gap);
    for &o in order.tries() {
        let seq = o.sorted(sizes);
        for t in [&[0u8][..], quarter] {
            let l = maxrects_once(sizes, &seq, width, gap, t);
            if l.length < best.length - EPS && (!l.overflow || best.overflow) {
                best = l;
            }
        }
    }
    best
}

// ── shape-aware nesting ───────────────────────────────────────────────

/// One distinct artwork to nest by its shape.
#[derive(Clone)]
pub struct Shape {
    /// Coverage at the item's current orientation (any resolution).
    pub alpha: Arc<GrayImage>,
    pub w_mm: f32,
    pub h_mm: f32,
}

/// Alpha above this counts as ink.
const SOLID: u8 = 4;

/// A shape on the grid at one orientation: one bit per cell, row by row.
struct Mask {
    /// Size in cells.
    cw: usize,
    ch: usize,
    /// Words per row (of the film grid, so shifted rows line up).
    words: usize,
    bits: Vec<u64>,
    /// The mask grown by the gap: `(cw + 2r) × (ch + 2r)` cells, drawn at
    /// (x − r, y − r) into the film once placed.
    grown: Vec<u64>,
    gwords: usize,
    /// First and one-past-last rows with any ink.
    top: usize,
}

fn set_bit(v: &mut [u64], words: usize, r: usize, c: usize) {
    v[r * words + c / 64] |= 1u64 << (c % 64);
}

fn get_bit(v: &[u64], words: usize, r: usize, c: usize) -> bool {
    v[r * words + c / 64] >> (c % 64) & 1 == 1
}

/// The cells of a `w_mm × h_mm` image that any inked pixel touches.
fn rasterize(
    alpha: &GrayImage,
    w_mm: f32,
    h_mm: f32,
    cell: f32,
    words: usize,
) -> (usize, usize, Vec<u64>) {
    let cw = ((w_mm / cell) - EPS).ceil().max(1.0) as usize;
    let ch = ((h_mm / cell) - EPS).ceil().max(1.0) as usize;
    let mut bits = vec![0u64; ch * words];
    let (iw, ih) = alpha.dimensions();
    if iw == 0 || ih == 0 {
        return (cw, ch, bits);
    }
    // Cell span of every pixel column and row.
    let span = |n: u32, mm: f32, cells: usize| -> Vec<(usize, usize)> {
        (0..n)
            .map(|p| {
                let a = p as f32 * mm / n as f32 / cell;
                let b = (p + 1) as f32 * mm / n as f32 / cell;
                let lo = (a.floor() as usize).min(cells - 1);
                let hi = ((b - 1e-4).floor().max(a.floor()) as usize).min(cells - 1);
                (lo, hi)
            })
            .collect()
    };
    let xs = span(iw, w_mm, cw);
    let ys = span(ih, h_mm, ch);
    let raw = alpha.as_raw();
    for (py, &(r0, r1)) in ys.iter().enumerate() {
        let row = &raw[py * iw as usize..(py + 1) * iw as usize];
        for (px, &a) in row.iter().enumerate() {
            if a > SOLID {
                let (c0, c1) = xs[px];
                for r in r0..=r1 {
                    for c in c0..=c1 {
                        set_bit(&mut bits, words, r, c);
                    }
                }
            }
        }
    }
    (cw, ch, bits)
}

impl Mask {
    fn new(
        alpha: &GrayImage,
        w_mm: f32,
        h_mm: f32,
        cell: f32,
        gap: f32,
        grid_words: usize,
    ) -> Mask {
        let (cw, ch, bits) = rasterize(alpha, w_mm, h_mm, cell, grid_words);
        let top = (0..ch)
            .find(|&r| {
                bits[r * grid_words..(r + 1) * grid_words]
                    .iter()
                    .any(|&w| w != 0)
            })
            .unwrap_or(ch);
        // Grow by r cells. Two cells k apart (in x or y) are at least
        // (k − 1) cells apart on the film, so block every offset closer than
        // the gap: ((|dx| − 1)₊² + (|dy| − 1)₊²) < r².
        let r = (gap / cell - EPS).ceil().max(0.0) as i64;
        let (gw, gh) = (cw + 2 * r as usize, ch + 2 * r as usize);
        let gwords = gw.div_ceil(64);
        let mut grown = vec![0u64; gh * gwords];
        let mut offs: Vec<(i64, i64)> = Vec::new();
        for dy in -r..=r {
            for dx in -r..=r {
                let (ax, ay) = ((dx.abs() - 1).max(0), (dy.abs() - 1).max(0));
                if (dx, dy) == (0, 0) || ax * ax + ay * ay < r * r {
                    offs.push((dx, dy));
                }
            }
        }
        for y in 0..ch {
            for x in 0..cw {
                if !get_bit(&bits, grid_words, y, x) {
                    continue;
                }
                for &(dx, dy) in &offs {
                    let (gx, gy) = ((x as i64 + r + dx) as usize, (y as i64 + r + dy) as usize);
                    set_bit(&mut grown, gwords, gy, gx);
                }
            }
        }
        Mask {
            cw,
            ch,
            words: grid_words,
            bits,
            grown,
            gwords,
            top,
        }
    }

    /// The rows shifted right by `x` cells, `words` words each.
    fn shifted(&self, x: usize, out: &mut Vec<u64>) {
        out.clear();
        out.resize(self.ch * self.words, 0);
        let (q, s) = (x / 64, (x % 64) as u32);
        for r in 0..self.ch {
            let src = &self.bits[r * self.words..(r + 1) * self.words];
            let dst = &mut out[r * self.words..(r + 1) * self.words];
            for j in q..self.words {
                let lo = src[j - q];
                let carry = if s > 0 && j > q {
                    src[j - q - 1] >> (64 - s)
                } else {
                    0
                };
                dst[j] = (lo << s) | carry;
            }
        }
    }
}

/// The film as a bit grid, `gw` cells across; rows are added as needed.
struct Film {
    gw: usize,
    words: usize,
    rows: Vec<u64>,
    /// Rows `0..full` are completely taken.
    full: usize,
    last_word: u64,
}

impl Film {
    fn new(gw: usize) -> Film {
        let words = gw.div_ceil(64).max(1);
        let rem = gw % 64;
        Film {
            gw,
            words,
            rows: Vec::new(),
            full: 0,
            last_word: if rem == 0 {
                u64::MAX
            } else {
                (1u64 << rem) - 1
            },
        }
    }
    fn height(&self) -> usize {
        self.rows.len() / self.words
    }
    fn fits(&self, sh: &[u64], ch: usize, y: usize) -> bool {
        let h = self.height();
        for r in 0..ch {
            let gy = y + r;
            if gy >= h {
                return true;
            }
            let g = &self.rows[gy * self.words..(gy + 1) * self.words];
            let m = &sh[r * self.words..(r + 1) * self.words];
            if g.iter().zip(m).any(|(a, b)| a & b != 0) {
                return false;
            }
        }
        true
    }
    /// Draw the grown mask with its corner at (x − r, y − r) cells.
    fn stamp(&mut self, m: &Mask, x: usize, y: usize) {
        let r = (m.grown.len() / m.gwords - m.ch) / 2;
        let gh = m.ch + 2 * r;
        let need = (y + m.ch + r) * self.words;
        if self.rows.len() < need {
            self.rows.resize(need, 0);
        }
        for gy in 0..gh {
            let fy = y as i64 + gy as i64 - r as i64;
            if fy < 0 {
                continue;
            }
            for gx in 0..(m.cw + 2 * r) {
                if !get_bit(&m.grown, m.gwords, gy, gx) {
                    continue;
                }
                let fx = x as i64 + gx as i64 - r as i64;
                if fx < 0 || fx as usize >= self.gw {
                    continue;
                }
                set_bit(&mut self.rows, self.words, fy as usize, fx as usize);
            }
        }
        while self.full < self.height() && self.row_full(self.full) {
            self.full += 1;
        }
    }
    /// Take rows `y0..y1` whole.
    fn block(&mut self, y0: usize, y1: usize) {
        if self.rows.len() < y1 * self.words {
            self.rows.resize(y1 * self.words, 0);
        }
        for w in &mut self.rows[y0 * self.words..y1 * self.words] {
            *w = u64::MAX;
        }
        while self.full < self.height() && self.row_full(self.full) {
            self.full += 1;
        }
    }
    fn row_full(&self, y: usize) -> bool {
        let g = &self.rows[y * self.words..(y + 1) * self.words];
        g[..self.words - 1].iter().all(|&w| w == u64::MAX)
            && g[self.words - 1] & self.last_word == self.last_word
    }
}

/// Shape-aware nesting settings.
#[derive(Debug, Clone, Copy)]
pub struct ShapeOpts {
    pub width: f32,
    pub gap: f32,
    pub turns: Turns,
    pub order: Order,
    /// Grid cell, mm (see [`cell_for`]).
    pub cell: f32,
}

/// A grid cell size that keeps big jobs quick: 1 mm, coarser (up to 4 mm)
/// when there's a lot of art.
pub fn cell_for(sizes: &[[f32; 2]]) -> f32 {
    let area: f32 = sizes.iter().map(|s| s[0] * s[1]).sum();
    (area / 250_000.0).sqrt().clamp(1.0, 4.0)
}

/// Shape-aware nesting: every item's mask (grown by the gap) goes greedily
/// where its bottom lands highest on the film, then leftmost, in every
/// allowed orientation. `of_item[i]` is item i's shape. `progress(0..1)`
/// returns false to cancel (then this returns `None`).
pub fn nest_shapes(
    shapes: &[Shape],
    of_item: &[usize],
    o: &ShapeOpts,
    progress: &dyn Fn(f32) -> bool,
) -> Option<Layout> {
    let cell = o.cell.max(0.25);
    let gw = ((o.width / cell) + EPS).floor().max(1.0) as usize;
    let words = gw.div_ceil(64).max(1);
    let turns = o.turns.list();
    // Masks per shape and orientation.
    let mut masks: Vec<Vec<Option<Mask>>> = Vec::with_capacity(shapes.len());
    for sh in shapes {
        let mut v = Vec::with_capacity(4);
        let mut img = (*sh.alpha).clone();
        for t in 0..4u8 {
            if t > 0 {
                img = imageops::rotate90(&img);
            }
            let (w, h) = if t % 2 == 1 {
                (sh.h_mm, sh.w_mm)
            } else {
                (sh.w_mm, sh.h_mm)
            };
            let fits = ((w / cell) - EPS).ceil() as usize <= gw;
            v.push((turns.contains(&t) && fits).then(|| Mask::new(&img, w, h, cell, o.gap, words)));
        }
        masks.push(v);
        if !progress(0.0) {
            return None;
        }
    }
    let sizes: Vec<[f32; 2]> = of_item
        .iter()
        .map(|&s| [shapes[s].w_mm, shapes[s].h_mm])
        .collect();
    let tries = o.order.tries();
    let total = (tries.len() * of_item.len()).max(1) as f32;
    let mut done = 0usize;
    let mut best: Option<Layout> = None;
    for &ord in tries {
        let seq = ord.sorted(&sizes);
        let mut film = Film::new(gw);
        let mut at = vec![Place::default(); of_item.len()];
        let mut overflow = false;
        let mut sh = Vec::new();
        for &i in &seq {
            let ms = &masks[of_item[i]];
            // (bottom, y, x, turn)
            let mut pick: Option<(usize, usize, usize, u8)> = None;
            for &t in turns {
                let Some(m) = &ms[t as usize] else { continue };
                for x in 0..=(gw - m.cw) {
                    m.shifted(x, &mut sh);
                    let mut y = film.full.saturating_sub(m.top);
                    loop {
                        if let Some(p) = pick
                            && (y + m.ch, y, x) >= (p.0, p.1, p.2)
                        {
                            break;
                        }
                        if film.fits(&sh, m.ch, y) {
                            pick = Some((y + m.ch, y, x, t));
                            break;
                        }
                        y += 1;
                    }
                }
            }
            let (y, x, t) = match pick {
                Some((_, y, x, t)) => {
                    if let Some(m) = &ms[t as usize] {
                        film.stamp(m, x, y);
                    }
                    (y, x, t)
                }
                None => {
                    // Too wide every way: below everything, unrotated, and
                    // nothing else beside it.
                    overflow = true;
                    let y = film.height();
                    let rows = ((sizes[i][1] + o.gap) / cell - EPS).ceil() as usize;
                    film.block(y, y + rows);
                    (y, 0, 0)
                }
            };
            at[i] = Place {
                x: x as f32 * cell,
                y: y as f32 * cell,
                turn: t,
            };
            done += 1;
            if !progress(done as f32 / total) {
                return None;
            }
        }
        let l = Layout {
            length: length_of(&sizes, &at),
            at,
            overflow,
        };
        if best.as_ref().is_none_or(|b| l.length < b.length - EPS) {
            best = Some(l);
        }
    }
    best
}

/// The coverage of `img` (alpha), at most `max` px on its longest side.
pub fn alpha_of(img: &RgbaImage, max: u32) -> GrayImage {
    let small = edit::fit(img, max);
    let (w, h) = small.dimensions();
    GrayImage::from_fn(w, h, |x, y| image::Luma([small.get_pixel(x, y)[3]]))
}

// ── app side ──────────────────────────────────────────────────────────

/// What a finished nest hands back.
pub struct Nested {
    pub layout: Layout,
    /// The shelf layout's length, for "Saved … of film".
    pub shelf_len: f32,
    pub how: &'static str,
    pub ms: f32,
}

/// How often a running nest wakes the window to redraw its progress.
const NEST_REDRAW: std::time::Duration = std::time::Duration::from_millis(200);

/// A nest running on the worker.
pub struct Running {
    /// Progress, 0..=1000.
    pub progress: Arc<AtomicU32>,
    pub cancel: Arc<AtomicBool>,
    /// The items it was started for (source and edits): a result for a
    /// different sheet is dropped.
    sig: Vec<(usize, Edits, u32)>,
    /// The progress the view last drew (redraw only when it moved).
    shown: u32,
}

impl Running {
    pub fn fraction(&self) -> f32 {
        self.progress.load(Ordering::Relaxed) as f32 / 1000.0
    }
}

/// The Arrange section's gang-sheet state and the two dialogs.
pub struct Gang {
    /// Quantity for "Add copies", and the Copies dialog (Edit menu).
    pub copies: u32,
    pub copies_open: bool,
    pub copies_field: NumberFieldState,
    /// Step and repeat dialog: open, settings and its fields
    /// (rows, columns, column gap, row gap, stagger; gaps in display units).
    pub step_open: bool,
    pub step: StepRepeat,
    pub step_fields: [NumberFieldState; 5],
    /// Auto-nest dialog and its settings.
    pub nest_open: bool,
    pub mode: Mode,
    pub turns: Turns,
    pub order: Order,
    pub running: Option<Running>,
    pub job: Latest<Option<Nested>>,
    /// The last result, shown in the dialog.
    pub last: Option<String>,
}

impl Default for Gang {
    fn default() -> Self {
        Self {
            copies: 10,
            copies_open: false,
            copies_field: NumberFieldState::new(Some(10.0)),
            step_open: false,
            step: StepRepeat::default(),
            step_fields: std::array::from_fn(|_| NumberFieldState::new(None)),
            nest_open: false,
            mode: Mode::Boxes,
            turns: Turns::Quarter,
            order: Order::Best,
            running: None,
            job: Latest::default(),
            last: None,
        }
    }
}

impl Gang {
    pub fn dialog_open(&self) -> bool {
        self.copies_open || self.step_open || self.nest_open
    }
}

/// Mask resolution for shapes (longest side), px.
const MASK_PX: u32 = 800;

fn sig_of(items: &[Item]) -> Vec<(usize, Edits, u32)> {
    items
        .iter()
        .map(|it| {
            (
                Arc::as_ptr(&it.source) as usize,
                it.edits,
                it.w_mm.to_bits(),
            )
        })
        .collect()
}

/// What the worker needs to make one shape's coverage.
#[derive(Clone)]
struct ShapeSrc {
    image: Arc<RgbaImage>,
    /// Edits still to apply (scaled to `image`), if `image` isn't the working image.
    edits: Option<Edits>,
    w_mm: f32,
    h_mm: f32,
}

impl ShapeSrc {
    fn shape(&self) -> Shape {
        let alpha = match &self.edits {
            Some(e) => alpha_of(
                &edit::apply(&edit::fit(&self.image, MASK_PX * 2), e),
                MASK_PX,
            ),
            None => alpha_of(&self.image, MASK_PX),
        };
        Shape {
            alpha: Arc::new(alpha),
            w_mm: self.w_mm,
            h_mm: self.h_mm,
        }
    }
}

impl State {
    /// How wide nesting and copies may lay art: the roll, but never past
    /// the printable width.
    pub fn gang_width(&self) -> f32 {
        if self.sheet_margins().is_some() {
            // A paper: between its margins.
            let a = self.printable_area();
            return (a[2] - a[0]).max(1.0);
        }
        self.roll_mm.min(self.printable_mm()).max(1.0)
    }

    /// Where nesting and copies start across and down (a paper's top-left
    /// margin; 0, 0 on film).
    pub fn gang_origin(&self) -> [f32; 2] {
        match self.sheet_margins() {
            Some(_) => {
                let a = self.printable_area();
                [a[0], a[1]]
            }
            None => [0.0, 0.0],
        }
    }

    fn rects_of_all(&self) -> Vec<Rect> {
        self.items
            .iter()
            .map(|it| [it.x_mm, it.y_mm, it.w_mm, it.h_mm()])
            .collect()
    }

    /// Duplicate the selection `n` times, flowing across the film from the
    /// selection and then down, `spacing_mm` apart. One undo step; the
    /// copies become the selection.
    pub fn add_copies(&mut self, n: u32) {
        let Some(b) = self.selection_bounds() else {
            return;
        };
        let n = n.clamp(1, 999) as usize;
        // Laid out from the printable area's left edge (0 on film).
        let [ox, _] = self.gang_origin();
        let shift = |r: Rect| [r[0] - ox, r[1], r[2], r[3]];
        let taken: Vec<Rect> = self.rects_of_all().into_iter().map(shift).collect();
        let spots: Vec<[f32; 2]> =
            copies_layout(shift(b), n, self.gang_width(), self.spacing_mm, &taken)
                .into_iter()
                .map(|p| [p[0] + ox, p[1]])
                .collect();
        self.checkpoint();
        let sel = self.selection.clone();
        let mut made = Vec::with_capacity(n * sel.len());
        for p in &spots {
            let (dx, dy) = (p[0] - b[0], p[1] - b[1]);
            for &i in &sel {
                let mut c = self.items[i].clone();
                c.x_mm += dx;
                c.y_mm += dy;
                self.items.push(c);
                made.push(self.items.len() - 1);
            }
        }
        self.set_selection(made);
        let end = self
            .bounds_of(&(0..self.items.len()).collect::<Vec<_>>())
            .map_or(0.0, |b| b[1] + b[3]);
        self.message = Some(format!(
            "Added {n} {}: the sheet is {} long.",
            if n == 1 { "copy" } else { "copies" },
            self.fmt_len(end)
        ));
    }

    /// The step-and-repeat grid for the selection with the dialog's settings.
    pub fn step_grid(&self) -> Option<Grid> {
        let b = self.selection_bounds()?;
        Some(step_repeat(
            b,
            &self.gang.step,
            self.gang_origin()[0] + self.gang_width(),
        ))
    }

    pub fn open_step_repeat(&mut self) {
        if !self.has_selection() {
            return;
        }
        self.gang.step_open = true;
        self.sync_step_fields();
    }

    pub fn sync_step_fields(&mut self) {
        let p = self.gang.step;
        let vals = [
            p.rows as f64,
            p.cols as f64,
            self.to_unit(p.hgap) as f64,
            self.to_unit(p.vgap) as f64,
            self.to_unit(p.stagger) as f64,
        ];
        for (f, v) in self.gang.step_fields.iter_mut().zip(vals) {
            Self::set_field(f, Some(v));
        }
    }

    /// A step-and-repeat field was committed (rows, cols, h gap, v gap, stagger).
    pub fn commit_step_field(&mut self, i: usize, v: Option<f64>) {
        if let Some(v) = v {
            let p = &mut self.gang.step;
            let mm = (v as f32 * if self.inch { 25.4 } else { 1.0 }).max(0.0);
            match i {
                0 => p.rows = (v.round() as u32).clamp(1, 500),
                1 => {
                    p.cols = (v.round() as u32).clamp(1, 500);
                    p.fill = false;
                }
                2 => p.hgap = mm,
                3 => p.vgap = mm,
                _ => p.stagger = mm,
            }
        }
        self.sync_step_fields();
    }

    /// Lay out copies of the selection on the step-and-repeat grid. One undo step.
    pub fn apply_step_repeat(&mut self) -> bool {
        let (Some(b), Some(g)) = (self.selection_bounds(), self.step_grid()) else {
            return false;
        };
        if !g.fits || g.copies() == 0 {
            return false;
        }
        self.checkpoint();
        let sel = self.selection.clone();
        let mut all = sel.clone();
        for p in &g.cells[1..] {
            let (dx, dy) = (p[0] - b[0], p[1] - b[1]);
            for &i in &sel {
                let mut c = self.items[i].clone();
                c.x_mm += dx;
                c.y_mm += dy;
                self.items.push(c);
                all.push(self.items.len() - 1);
            }
        }
        self.set_selection(all);
        self.gang.step_open = false;
        self.message = Some(format!(
            "Step and repeat: {} × {} ({} copies), {} of film.",
            g.rows,
            g.cols,
            g.copies(),
            self.fmt_len(g.length_mm)
        ));
        true
    }

    /// Every item's size, mm.
    fn sizes(&self) -> Vec<[f32; 2]> {
        self.items.iter().map(|it| [it.w_mm, it.h_mm()]).collect()
    }

    /// Distinct shapes and which one each item is.
    fn shape_sources(&self) -> (Vec<ShapeSrc>, Vec<usize>) {
        shape_sources_of(&self.items)
    }

    /// Nest the items from `start` on as a group, with the Auto-nest
    /// settings (shapes or boxes, turns, order, gap), positions relative to
    /// the group's top-left. The items before `start` are not involved (a
    /// batch import packs its new items below them).
    pub fn nest_group(&self, start: usize) -> Option<Layout> {
        let items = &self.items[start..];
        if items.is_empty() {
            return None;
        }
        let (srcs, of) = if self.gang.mode == Mode::Shapes {
            shape_sources_of(items)
        } else {
            (Vec::new(), Vec::new())
        };
        let input = NestInput {
            sizes: items.iter().map(|it| [it.w_mm, it.h_mm()]).collect(),
            width: self.gang_width(),
            gap: self.spacing_mm,
            mode: self.gang.mode,
            turns: self.gang.turns,
            order: self.gang.order,
            srcs,
            of,
        };
        input.run(&|_| true).map(|n| n.layout)
    }
}

/// Distinct shapes among `items` and which one each item is.
fn shape_sources_of(items: &[Item]) -> (Vec<ShapeSrc>, Vec<usize>) {
    let mut srcs: Vec<ShapeSrc> = Vec::new();
    let mut keys: Vec<(&Item, f32)> = Vec::new();
    let mut of = Vec::with_capacity(items.len());
    for it in items {
        let h = it.h_mm();
        let same = keys.iter().position(|(k, kh)| {
            Arc::ptr_eq(&k.source, &it.source)
                && k.edits == it.edits
                && k.halftone == it.halftone
                && (k.w_mm - it.w_mm).abs() < 0.01
                && (kh - h).abs() < 0.01
        });
        if let Some(s) = same {
            of.push(s);
            continue;
        }
        let src = if !it.stale() {
            ShapeSrc {
                image: it.image.clone(),
                edits: None,
                w_mm: it.w_mm,
                h_mm: h,
            }
        } else if it.edits.is_identity() {
            ShapeSrc {
                image: it.proxy.clone(),
                edits: None,
                w_mm: it.w_mm,
                h_mm: h,
            }
        } else {
            let k = (MASK_PX * 2) as f32 / it.source.width().max(it.source.height()).max(1) as f32;
            ShapeSrc {
                image: it.source.clone(),
                edits: Some(it.edits.scaled(k.min(1.0))),
                w_mm: it.w_mm,
                h_mm: h,
            }
        };
        keys.push((it, h));
        srcs.push(src);
        of.push(srcs.len() - 1);
    }
    (srcs, of)
}

impl State {
    /// Auto-nest with the dialog's settings. Boxes run at once; shapes run
    /// on a worker (progress in the dialog, cancellable).
    pub fn auto_nest(&mut self) {
        if self.items.len() < 2 || self.gang.running.is_some() {
            return;
        }
        match self.gang.mode {
            Mode::Boxes => {
                let r = self.nest_job(&|_| true);
                if let Some(r) = r {
                    self.apply_nest(r);
                }
            }
            Mode::Shapes => self.start_shape_nest(),
        }
    }

    /// Run the nest on this thread (headless scenes, tests, box mode).
    pub fn nest_now(&mut self) {
        if let Some(r) = self.nest_job(&|_| true) {
            self.apply_nest(r);
        }
    }

    fn nest_job(&self, progress: &dyn Fn(f32) -> bool) -> Option<Nested> {
        let input = self.nest_input();
        input.run(progress)
    }

    fn nest_input(&self) -> NestInput {
        let (srcs, of) = if self.gang.mode == Mode::Shapes {
            self.shape_sources()
        } else {
            (Vec::new(), Vec::new())
        };
        NestInput {
            sizes: self.sizes(),
            width: self.gang_width(),
            gap: self.spacing_mm,
            mode: self.gang.mode,
            turns: self.gang.turns,
            order: self.gang.order,
            srcs,
            of,
        }
    }

    fn start_shape_nest(&mut self) {
        let input = self.nest_input();
        let progress = Arc::new(AtomicU32::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (p, c, wake) = (progress.clone(), cancel.clone(), self.waker.clone());
        self.gang.running = Some(Running {
            progress,
            cancel,
            sig: sig_of(&self.items),
            shown: 0,
        });
        self.gang.last = None;
        self.gang.job.request(input, move |input| {
            let last = std::sync::Mutex::new(Instant::now());
            input.run(&|f| {
                p.store((f * 1000.0) as u32, Ordering::Relaxed);
                if let Some(w) = &wake
                    && let Ok(mut t) = last.lock()
                    && t.elapsed() >= NEST_REDRAW
                {
                    *t = Instant::now();
                    w();
                }
                !c.load(Ordering::Relaxed)
            })
        });
    }

    pub fn cancel_nest(&mut self) {
        if let Some(r) = self.gang.running.take() {
            r.cancel.store(true, Ordering::Relaxed);
            self.gang.job.cancel();
            self.gang.last = Some("Canceled: the layout is unchanged.".into());
        }
    }

    /// Pick up a finished worker nest. True when something changed.
    pub fn poll_nest(&mut self) -> bool {
        let Some(running) = self.gang.running.as_mut() else {
            return false;
        };
        match self.gang.job.take() {
            Some(r) => {
                let same = running.sig == sig_of(&self.items);
                self.gang.running = None;
                match r {
                    Some(r) if same => self.apply_nest(r),
                    Some(_) => {
                        self.gang.last =
                            Some("The sheet changed while nesting: run it again.".into())
                    }
                    None => self.gang.last = Some("Canceled: the layout is unchanged.".into()),
                }
                true
            }
            // Redraw while it runs, when the progress moved (other wakes
            // poll too).
            None => {
                let now = running.progress.load(Ordering::Relaxed);
                let moved = now != running.shown;
                running.shown = now;
                moved
            }
        }
    }

    /// Auto-nest as part of the undo step in progress (One copy per size…):
    /// box nesting runs here and joins that step; shape-aware nesting runs
    /// on its worker as usual, and is an undo step of its own when it lands.
    pub fn nest_in_step(&mut self) -> NestStep {
        if self.items.len() < 2 || self.gang.running.is_some() {
            return NestStep::Skipped;
        }
        match self.gang.mode {
            Mode::Boxes => match self.nest_job(&|_| true) {
                Some(r) => {
                    self.place_nest(r);
                    NestStep::Done(self.gang.last.clone().unwrap_or_default())
                }
                None => NestStep::Skipped,
            },
            Mode::Shapes => {
                self.start_shape_nest();
                NestStep::Started
            }
        }
    }

    /// Put every item where the nest says (one undo step).
    fn apply_nest(&mut self, r: Nested) {
        if r.layout.at.len() != self.items.len() {
            return;
        }
        self.checkpoint();
        self.place_nest(r);
    }

    /// [`Self::apply_nest`] without the undo step.
    fn place_nest(&mut self, r: Nested) {
        if r.layout.at.len() != self.items.len() {
            return;
        }
        let mut turned = 0;
        let [ox, oy] = self.gang_origin();
        for (it, p) in self.items.iter_mut().zip(&r.layout.at) {
            if p.turn % 4 != 0 {
                it.turn(p.turn);
                turned += 1;
            }
            it.x_mm = p.x + ox;
            it.y_mm = p.y + oy;
        }
        self.pump_proc();
        self.sync_fields();
        let saved = r.shelf_len - r.layout.length;
        let mut msg = format!(
            "Nested {} items ({}): {} of film",
            self.items.len(),
            r.how,
            self.fmt_len(r.layout.length)
        );
        if saved >= 0.5 {
            msg += &format!(", saved {} against shelf packing", self.fmt_len(saved));
        } else {
            msg += ", as short as shelf packing";
        }
        if turned > 0 {
            msg += &format!("; {turned} rotated");
        }
        msg += ".";
        if r.layout.overflow {
            msg += " Some art is wider than the printable width.";
        }
        if let Some(l) = self.media.fixed_length_mm()
            && r.layout.length > l + EPS
        {
            msg += " It runs past the end of the sheet.";
        }
        if r.ms >= 300.0 {
            msg += &format!(" ({:.1} s)", r.ms / 1000.0);
        }
        self.gang.last = Some(msg.clone());
        self.message = Some(msg);
    }
}

/// What [`State::nest_in_step`] did.
#[derive(Debug, Clone, PartialEq)]
pub enum NestStep {
    /// Nested now, in the same undo step: the nest's message.
    Done(String),
    /// A shape-aware nest started on its worker (its own undo step).
    Started,
    /// Nothing to nest (fewer than two items, or a nest is running).
    Skipped,
}

/// Everything a nest needs, owned (it runs on a worker).
#[derive(Clone)]
pub(crate) struct NestInput {
    sizes: Vec<[f32; 2]>,
    width: f32,
    gap: f32,
    mode: Mode,
    turns: Turns,
    order: Order,
    srcs: Vec<ShapeSrc>,
    of: Vec<usize>,
}

impl NestInput {
    /// The export's gang sheet: every item shape-nested on a sheet `width`
    /// wide, `gap` apart (the items themselves are not moved).
    pub(crate) fn for_export(items: &[Item], width: f32, gap: f32, turns: Turns) -> NestInput {
        let (srcs, of) = shape_sources_of(items);
        NestInput {
            sizes: items.iter().map(|it| [it.w_mm, it.h_mm()]).collect(),
            width,
            gap,
            mode: Mode::Shapes,
            turns,
            order: Order::Best,
            srcs,
            of,
        }
    }

    pub(crate) fn run(self, progress: &dyn Fn(f32) -> bool) -> Option<Nested> {
        let t = Instant::now();
        let shelf_len = shelf(&self.sizes, self.width, self.gap).length;
        let boxes = nest_boxes(&self.sizes, self.width, self.gap, self.turns, self.order);
        let (layout, how) = match self.mode {
            Mode::Boxes => (boxes, "boxes"),
            Mode::Shapes => {
                let shapes: Vec<Shape> = self.srcs.iter().map(ShapeSrc::shape).collect();
                let o = ShapeOpts {
                    width: self.width,
                    gap: self.gap,
                    turns: self.turns,
                    order: self.order,
                    cell: cell_for(&self.sizes),
                };
                let l = nest_shapes(&shapes, &self.of, &o, progress)?;
                if l.length < boxes.length - EPS && (!l.overflow || boxes.overflow) {
                    (l, "shapes")
                } else {
                    (boxes, "boxes beat shapes")
                }
            }
        };
        Some(Nested {
            layout,
            shelf_len,
            how,
            ms: t.elapsed().as_secs_f32() * 1000.0,
        })
    }
}

// ── headless scenes ──────────────────────────────────────────────────

/// Die-cut style art for the nesting scenes: a shape on transparency.
pub fn shape_art(kind: usize, px: u32, rgb: [u8; 3]) -> RgbaImage {
    let f = px as f32;
    RgbaImage::from_fn(px, px, |x, y| {
        let (u, v) = ((x as f32 + 0.5) / f, (y as f32 + 0.5) / f);
        let (dx, dy) = (u - 0.5, v - 0.5);
        let r = (dx * dx + dy * dy).sqrt();
        let inside = match kind % 5 {
            // L bracket
            0 => u < 0.38 || v > 0.62,
            // star
            1 => {
                let a = dy.atan2(dx) + std::f32::consts::FRAC_PI_2;
                let k = (a * 5.0 / std::f32::consts::TAU).fract();
                let edge = 0.2 + 0.3 * (1.0 - (k - 0.5).abs() * 2.0).powf(2.0);
                r < edge
            }
            // triangle
            2 => v > 0.04 && (u - 0.5).abs() < v * 0.5,
            // crescent
            3 => r < 0.5 && ((dx - 0.22).powi(2) + dy * dy).sqrt() > 0.36,
            // T
            _ => v < 0.3 || (u - 0.5).abs() < 0.16,
        };
        let shade = (200.0 + 55.0 * (1.0 - v)) / 255.0;
        if inside {
            image::Rgba([
                (rgb[0] as f32 * shade) as u8,
                (rgb[1] as f32 * shade) as u8,
                (rgb[2] as f32 * shade) as u8,
                255,
            ])
        } else {
            image::Rgba([0, 0, 0, 0])
        }
    })
}

/// Sixteen irregular logos, shelf-packed (the old auto-nest).
pub fn scene_nest_before(s: &mut State) {
    const COLORS: [[u8; 3]; 5] = [
        [76, 141, 255],
        [255, 176, 32],
        [224, 90, 90],
        [90, 200, 140],
        [170, 120, 255],
    ];
    const NAMES: [&str; 5] = ["bracket", "star", "pennant", "moon", "tee"];
    // The real order (shelf-packed, before Auto-nest) when the art is there.
    let art = crate::scenes::order_sheet(s, false);
    for i in 0..if art { 0 } else { 16 } {
        let k = i % 5;
        let w = [70.0, 55.0, 80.0, 60.0, 65.0][k] + (i / 5) as f32 * 6.0;
        s.items.push(Item::new(
            format!("{}-{}.png", NAMES[k], i / 5 + 1),
            shape_art(k, 240, COLORS[k]),
            w,
        ));
    }
    s.auto_arrange();
    crate::scenes::render_all_now(s);
    s.select(None);
    s.view_size = [820.0, 700.0];
    s.zoom_fit();
    let len = s
        .items
        .iter()
        .map(|it| it.y_mm + it.h_mm())
        .fold(0.0, f32::max);
    s.message = Some(format!("Shelf packing: {} of film.", s.fmt_len(len)));
}

/// The same logos after shape-aware nesting (the dialog shows the saving).
pub fn scene_nest_shapes(s: &mut State) {
    scene_nest_before(s);
    s.gang.mode = Mode::Shapes;
    // The real order stays upright (fronts and text); the test art turns.
    s.gang.turns = if crate::scenes::scene_art("gang-sheet").is_empty() {
        Turns::Any
    } else {
        Turns::None
    };
    s.nest_now();
    crate::scenes::render_all_now(s);
    s.zoom_fit();
}

/// The Auto-nest dialog after a shape-aware run.
pub fn scene_nest_dialog(s: &mut State) {
    scene_nest_shapes(s);
    s.gang.nest_open = true;
}

/// Box nesting (MaxRects) for comparison.
pub fn scene_nest_boxes(s: &mut State) {
    scene_nest_before(s);
    s.gang.mode = Mode::Boxes;
    s.gang.turns = Turns::Quarter;
    s.nest_now();
    crate::scenes::render_all_now(s);
    s.zoom_fit();
}

fn scene_logo(s: &mut State) {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-images");
    s.add(&[root.join("gradient-circle.png")]);
    s.items[0].w_mm = 60.0;
    crate::scenes::render_all_now(s);
    s.select(Some(0));
}

/// Arrange → Add copies: seven copies flowing across, then down.
pub fn scene_copies(s: &mut State) {
    scene_logo(s);
    s.gang.copies = 7;
    s.gang.copies_field.set_value(Some(7.0));
    s.add_copies(7);
    crate::scenes::render_all_now(s);
    s.view_size = [820.0, 700.0];
    s.zoom_fit();
}

/// The step-and-repeat dialog: 4 rows filling the width, staggered.
pub fn scene_step_repeat(s: &mut State) {
    scene_logo(s);
    s.gang.step = StepRepeat {
        rows: 4,
        cols: 3,
        fill: true,
        hgap: 5.0,
        vgap: 5.0,
        stagger: 30.0,
    };
    s.open_step_repeat();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small deterministic random generator (no dependency).
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> f32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 40) as f32 / (1u64 << 24) as f32
        }
        fn range(&mut self, lo: f32, hi: f32) -> f32 {
            lo + (hi - lo) * self.next()
        }
    }

    fn rects(sizes: &[[f32; 2]], l: &Layout) -> Vec<Rect> {
        sizes
            .iter()
            .zip(&l.at)
            .map(|(s, p)| {
                let (w, h) = if p.turn % 2 == 1 {
                    (s[1], s[0])
                } else {
                    (s[0], s[1])
                };
                [p.x, p.y, w, h]
            })
            .collect()
    }

    fn assert_clean(r: &[Rect], width: f32, gap: f32) {
        for (i, a) in r.iter().enumerate() {
            assert!(a[0] >= -EPS && a[1] >= -EPS, "{a:?} off the film");
            assert!(a[0] + a[2] <= width + 0.01, "{a:?} past the width {width}");
            for b in &r[i + 1..] {
                assert!(!too_close(*a, *b, gap), "{a:?} and {b:?} closer than {gap}");
            }
        }
    }

    #[test]
    fn copies_flow_across_then_down_without_overlaps() {
        let width = 300.0;
        let gap = 5.0;
        let group = [0.0, 0.0, 60.0, 40.0];
        // Something else on the sheet, in the way of row 2.
        let other = [100.0, 50.0, 50.0, 30.0];
        let spots = copies_layout(group, 12, width, gap, &[group, other]);
        assert_eq!(spots.len(), 12);
        let mut all: Vec<Rect> = vec![group, other];
        all.extend(spots.iter().map(|p| [p[0], p[1], 60.0, 40.0]));
        assert_clean(&all, width, gap);
        // Row 1: original + 3 copies across (4 × 60 + 3 × 5 = 255 ≤ 300).
        assert!(spots[..3].iter().all(|p| p[1] == 0.0));
        assert_eq!(spots[3][1], 45.0, "then the next row");
        assert_eq!(spots[3][0], 0.0, "from the left edge");
    }

    #[test]
    fn copies_of_art_wider_than_the_film_stack_down() {
        let spots = copies_layout(
            [0.0, 0.0, 400.0, 20.0],
            3,
            300.0,
            5.0,
            &[[0.0, 0.0, 400.0, 20.0]],
        );
        assert_eq!(spots, vec![[0.0, 25.0], [0.0, 50.0], [0.0, 75.0]]);
    }

    #[test]
    fn step_and_repeat_grid_math() {
        let p = StepRepeat {
            rows: 4,
            cols: 3,
            fill: false,
            hgap: 2.0,
            vgap: 3.0,
            stagger: 0.0,
        };
        let g = step_repeat([10.0, 20.0, 50.0, 30.0], &p, 300.0);
        assert_eq!((g.rows, g.cols, g.cells.len(), g.copies()), (4, 3, 12, 11));
        assert_eq!(g.cells[0], [10.0, 20.0], "the first cell is the original");
        assert_eq!(g.cells[1], [62.0, 20.0]);
        assert_eq!(g.cells[3], [10.0, 53.0]);
        assert_eq!(g.length_mm, 4.0 * 30.0 + 3.0 * 3.0);
        assert!(g.fits);
        // Fill the width: (300 − 10 + 2) / 52 = 5.6 → 5 columns.
        let fill = step_repeat(
            [10.0, 20.0, 50.0, 30.0],
            &StepRepeat { fill: true, ..p },
            300.0,
        );
        assert_eq!(fill.cols, 5);
        assert!(fill.fits);
        // Stagger shifts odd rows and costs room when filling.
        let st = step_repeat(
            [0.0, 0.0, 50.0, 30.0],
            &StepRepeat {
                fill: true,
                stagger: 25.0,
                ..p
            },
            300.0,
        );
        assert_eq!(st.cols, 5, "(300 − 25 + 2) / 52 = 5.3");
        assert_eq!(st.cells[5], [25.0, 33.0]);
        assert!(st.fits);
        // Too many columns for the film.
        let wide = step_repeat([0.0, 0.0, 50.0, 30.0], &StepRepeat { cols: 8, ..p }, 300.0);
        assert!(!wide.fits);
    }

    fn random_sizes(seed: u64, n: usize) -> Vec<[f32; 2]> {
        let mut r = Rng(seed);
        (0..n)
            .map(|_| [r.range(15.0, 140.0).round(), r.range(10.0, 120.0).round()])
            .collect()
    }

    #[test]
    fn maxrects_never_overlaps_and_beats_or_ties_shelf() {
        let (width, gap) = (300.0, 5.0);
        let mut saved = 0.0;
        let mut shelf_total = 0.0;
        for seed in 1..=40u64 {
            let sizes = random_sizes(seed * 7919, 6 + (seed as usize % 30));
            let sh = shelf(&sizes, width, gap);
            for turns in [Turns::None, Turns::Quarter] {
                let l = nest_boxes(&sizes, width, gap, turns, Order::Best);
                assert_clean(&rects(&sizes, &l), width, gap);
                assert!(
                    l.length <= sh.length + EPS,
                    "seed {seed}: {} > shelf {}",
                    l.length,
                    sh.length
                );
                if turns == Turns::None {
                    assert!(l.at.iter().all(|p| p.turn == 0));
                }
            }
            let l = nest_boxes(&sizes, width, gap, Turns::Quarter, Order::Best);
            saved += sh.length - l.length;
            shelf_total += sh.length;
            // Every single order is clean too.
            for o in [Order::Area, Order::Height, Order::Width] {
                let l = maxrects_once(&sizes, &o.sorted(&sizes), width, gap, &[0, 1]);
                assert_clean(&rects(&sizes, &l), width, gap);
            }
        }
        eprintln!(
            "maxrects vs shelf on 40 random sets: {:.0} of {:.0} mm saved ({:.1}%)",
            saved,
            shelf_total,
            100.0 * saved / shelf_total
        );
        assert!(
            saved > 0.05 * shelf_total,
            "MaxRects should clearly beat shelf packing"
        );
    }

    /// An L: a bar down the left and a bar along the bottom, `t` thick.
    fn l_shape(px: u32, t: u32) -> GrayImage {
        GrayImage::from_fn(px, px, |x, y| {
            image::Luma([if x < t || y >= px - t { 255 } else { 0 }])
        })
    }

    fn mask_cells(sh: &Shape, p: &Place, cell: f32) -> Vec<(i64, i64)> {
        let mut img = (*sh.alpha).clone();
        for _ in 0..p.turn {
            img = imageops::rotate90(&img);
        }
        let (w, h) = if p.turn % 2 == 1 {
            (sh.h_mm, sh.w_mm)
        } else {
            (sh.w_mm, sh.h_mm)
        };
        // Fine check at 0.5 mm: inked pixel centers.
        let (iw, ih) = img.dimensions();
        let mut out = Vec::new();
        for y in 0..ih {
            for x in 0..iw {
                if img.get_pixel(x, y)[0] > SOLID {
                    let mx = p.x + (x as f32 + 0.5) * w / iw as f32;
                    let my = p.y + (y as f32 + 0.5) * h / ih as f32;
                    out.push(((mx / cell).floor() as i64, (my / cell).floor() as i64));
                }
            }
        }
        out
    }

    #[test]
    fn l_shapes_interlock_shorter_than_boxes_without_touching() {
        // 100 mm L's, 40 mm thick, on a 150 mm film, 5 mm gap: boxes can't
        // sit two across (205 mm), shapes can (one turned 180° into the other).
        let shape = Shape {
            alpha: Arc::new(l_shape(200, 80)),
            w_mm: 100.0,
            h_mm: 100.0,
        };
        let (width, gap) = (150.0, 5.0);
        let n = 4;
        let sizes = vec![[100.0, 100.0]; n];
        let boxes = nest_boxes(&sizes, width, gap, Turns::Any, Order::Best);
        let o = ShapeOpts {
            width,
            gap,
            turns: Turns::Any,
            order: Order::Best,
            cell: 1.0,
        };
        let l = nest_shapes(std::slice::from_ref(&shape), &vec![0; n], &o, &|_| true).unwrap();
        eprintln!(
            "L-shapes: boxes {} mm, shapes {} mm",
            boxes.length, l.length
        );
        assert!(
            l.length < boxes.length - 50.0,
            "{} vs {}",
            l.length,
            boxes.length
        );
        assert!(!l.overflow);
        // Within the film, and no two masks within the gap of each other.
        let r = rects(&sizes, &l);
        for a in &r {
            assert!(a[0] >= 0.0 && a[0] + a[2] <= width + EPS, "{a:?}");
        }
        let cells: Vec<Vec<(i64, i64)>> = l.at.iter().map(|p| mask_cells(&shape, p, 0.5)).collect();
        for i in 0..n {
            let set: std::collections::HashSet<_> = cells[i].iter().copied().collect();
            for (j, other) in cells.iter().enumerate().skip(i + 1) {
                for &(x, y) in other {
                    // Anything within the gap (in 0.5 mm cells, less one for rounding).
                    let near = (-9..=9).any(|dy| {
                        (-9..=9).any(|dx| dx * dx + dy * dy < 81 && set.contains(&(x + dx, y + dy)))
                    });
                    assert!(!near, "items {i} and {j} come within the gap at {x},{y}");
                }
            }
        }
    }

    #[test]
    fn shape_nest_respects_width_and_cancels() {
        let shape = Shape {
            alpha: Arc::new(GrayImage::from_pixel(10, 10, image::Luma([255]))),
            w_mm: 40.0,
            h_mm: 25.0,
        };
        let o = ShapeOpts {
            width: 130.0,
            gap: 3.0,
            turns: Turns::Quarter,
            order: Order::Area,
            cell: 1.0,
        };
        let sizes = vec![[40.0, 25.0]; 9];
        let l = nest_shapes(std::slice::from_ref(&shape), &[0; 9], &o, &|_| true).unwrap();
        assert_clean(&rects(&sizes, &l), 130.0, 3.0);
        // Cancel straight away.
        assert!(nest_shapes(std::slice::from_ref(&shape), &[0; 9], &o, &|f| f < 0.3).is_none());
    }

    #[test]
    fn the_gap_is_kept_between_masks() {
        // Solid squares: shape packing must keep exactly the box gap.
        let shape = Shape {
            alpha: Arc::new(GrayImage::from_pixel(8, 8, image::Luma([255]))),
            w_mm: 20.0,
            h_mm: 20.0,
        };
        for gap in [0.0, 2.0, 5.0] {
            let o = ShapeOpts {
                width: 100.0,
                gap,
                turns: Turns::None,
                order: Order::Area,
                cell: 1.0,
            };
            let l = nest_shapes(std::slice::from_ref(&shape), &[0; 6], &o, &|_| true).unwrap();
            assert_clean(&rects(&[[20.0, 20.0]; 6], &l), 100.0, gap);
        }
    }

    // ── on the app state ──────────────────────────────────────────────

    fn solid(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_pixel(w, h, image::Rgba([200, 40, 40, 255]))
    }

    fn l_art(px: u32, t: u32) -> RgbaImage {
        RgbaImage::from_fn(px, px, |x, y| {
            image::Rgba([20, 120, 220, if x < t || y >= px - t { 255 } else { 0 }])
        })
    }

    /// A roll whose printable width is `mm` (the film is wider by the film
    /// guard).
    fn set_roll(s: &mut State, mm: f32) {
        let guard = s.film_guard_mm() + s.far_guard_mm();
        s.set_media(|m| {
            m.kind = crate::media::MediaKind::Roll;
            m.roll_preset = crate::media::CUSTOM_ROLL;
            m.roll_custom_mm = mm + guard;
        });
        assert!((s.gang_width() - mm).abs() < 1e-3, "{}", s.gang_width());
    }

    fn state_with(items: Vec<Item>) -> State {
        let mut s = State::default();
        set_roll(&mut s, 300.0);
        // Setup, not an undo step.
        s.settle_sheet();
        for it in items {
            s.items.push(it);
        }
        s
    }

    fn item_rects(s: &State) -> Vec<Rect> {
        s.items
            .iter()
            .map(|it| [it.x_mm, it.y_mm, it.w_mm, it.h_mm()])
            .collect()
    }

    #[test]
    fn add_copies_lays_out_the_count_within_the_width_in_one_undo_step() {
        let mut s = state_with(vec![Item::new("logo", solid(300, 200), 60.0)]);
        s.select(Some(0));
        s.add_copies(11);
        assert_eq!(s.items.len(), 12);
        assert_eq!(s.selection.len(), 11, "the copies are selected");
        let w = s.gang_width();
        assert_clean(&item_rects(&s), w, s.spacing_mm);
        // One undo step takes them all away.
        assert!(s.undo());
        assert_eq!(s.items.len(), 1);
        // ⌘D is still a single duplicate.
        s.select(Some(0));
        s.duplicate_selection();
        assert_eq!(s.items.len(), 2);
    }

    #[test]
    fn step_and_repeat_applies_the_grid() {
        let mut s = state_with(vec![Item::new("logo", solid(300, 200), 60.0)]);
        s.select(Some(0));
        s.gang.step = StepRepeat {
            rows: 2,
            cols: 3,
            fill: false,
            hgap: 4.0,
            vgap: 6.0,
            stagger: 0.0,
        };
        let g = s.step_grid().unwrap();
        assert_eq!(g.copies(), 5);
        assert!(s.apply_step_repeat());
        assert_eq!(s.items.len(), 6);
        assert!((s.items[3].x_mm - 0.0).abs() < 1e-3 && (s.items[3].y_mm - 46.0).abs() < 1e-3);
        assert_clean(&item_rects(&s), 300.0, 4.0);
        assert!(s.undo());
        assert_eq!(s.items.len(), 1);
    }

    #[test]
    fn nesting_rotates_through_the_edit_stack_and_undo_restores() {
        // Tall strips on a narrow roll: turning them saves film.
        let mut s = state_with(vec![]);
        set_roll(&mut s, 120.0);
        for i in 0..4 {
            s.items
                .push(Item::new(format!("strip {i}"), solid(100, 500), 20.0));
        }
        s.items.push(Item::new("wide", solid(1000, 200), 110.0));
        s.gang.turns = Turns::Quarter;
        s.gang.mode = Mode::Boxes;
        let before: Vec<(f32, f32, Edits)> = s
            .items
            .iter()
            .map(|it| (it.x_mm, it.w_mm, it.edits))
            .collect();
        s.nest_now();
        let turned: Vec<usize> = (0..s.items.len())
            .filter(|&i| s.items[i].edits.quarter_turns == 1)
            .collect();
        assert!(!turned.is_empty(), "something turned: {:?}", s.message);
        for &i in &turned {
            // Scale kept: the 20 × 100 mm strip is now 100 × 20.
            if i < 4 {
                assert!((s.items[i].w_mm - 100.0).abs() < 0.01);
                assert!(
                    (s.items[i].h_mm() - 20.0).abs() < 0.01,
                    "size known before processing"
                );
            }
        }
        assert_clean(&item_rects(&s), s.gang_width(), s.spacing_mm);
        assert!(
            s.message.as_deref().unwrap_or("").contains("saved"),
            "{:?}",
            s.message
        );
        // The working images follow the edits.
        crate::scenes::render_all_now(&mut s);
        for i in &turned {
            let it = &s.items[*i];
            assert!(it.image.width() > it.image.height());
        }
        // One undo puts everything back as it was.
        assert!(s.undo());
        let after: Vec<(f32, f32, Edits)> = s
            .items
            .iter()
            .map(|it| (it.x_mm, it.w_mm, it.edits))
            .collect();
        assert_eq!(before, after);
    }

    #[test]
    fn shape_nest_on_the_sheet_interlocks_and_runs_on_the_worker() {
        let mut s = state_with(vec![]);
        set_roll(&mut s, 150.0);
        for i in 0..4 {
            s.items
                .push(Item::new(format!("L {i}"), l_art(200, 80), 100.0));
        }
        s.gang.mode = Mode::Shapes;
        s.gang.turns = Turns::Any;
        let shelf_len = shelf(&s.sizes(), s.gang_width(), s.spacing_mm).length;
        s.auto_nest();
        assert!(s.gang.running.is_some(), "shapes run on a worker");
        let t = Instant::now();
        while s.gang.running.is_some() && t.elapsed().as_secs() < 30 {
            s.poll_nest();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(s.gang.running.is_none());
        let len = s
            .items
            .iter()
            .map(|it| it.y_mm + it.h_mm())
            .fold(0.0, f32::max);
        assert!(
            len < shelf_len - 150.0,
            "{len} vs shelf {shelf_len}: {:?}",
            s.gang.last
        );
        assert!(
            s.gang.last.as_deref().unwrap_or("").contains("shapes"),
            "{:?}",
            s.gang.last
        );
        assert!(
            s.items
                .iter()
                .all(|it| it.x_mm >= 0.0 && it.x_mm + it.w_mm <= s.gang_width() + 0.01)
        );
        // Undo is one step.
        assert!(s.undo());
        assert!(
            s.items
                .iter()
                .all(|it| it.edits.quarter_turns == 0 && it.x_mm == 0.0)
        );
    }

    #[test]
    fn cancel_leaves_the_layout_alone() {
        let mut s = state_with(vec![]);
        for i in 0..30 {
            s.items
                .push(Item::new(format!("L {i}"), l_art(200, 60), 50.0));
        }
        s.gang.mode = Mode::Shapes;
        s.gang.turns = Turns::Any;
        s.auto_nest();
        s.cancel_nest();
        assert!(s.gang.running.is_none());
        assert!(s.items.iter().all(|it| it.x_mm == 0.0 && it.y_mm == 0.0));
        assert!(!s.can_undo());
    }

    #[test]
    fn rotated_items_survive_a_project_round_trip() {
        let mut s = state_with(vec![]);
        set_roll(&mut s, 120.0);
        for i in 0..3 {
            s.items
                .push(Item::new(format!("strip {i}"), solid(100, 500), 20.0));
        }
        s.gang.turns = Turns::Quarter;
        s.nest_now();
        assert!(s.items.iter().any(|it| it.edits.quarter_turns == 1));
        let dir = crate::project::tests::temp_dir("gang-rotated");
        let path = s.save_project_to(&dir.join("gang.odtf")).unwrap();
        let mut t = State::default();
        t.open_project(&path);
        assert_eq!(t.items.len(), s.items.len());
        for (a, b) in s.items.iter().zip(&t.items) {
            assert_eq!(a.edits, b.edits);
            assert_eq!((a.x_mm, a.y_mm, a.w_mm), (b.x_mm, b.y_mm, b.w_mm));
            // Right size at once, before the working image is made.
            assert!(
                (a.h_mm() - b.h_mm()).abs() < 0.01,
                "{} vs {}",
                a.h_mm(),
                b.h_mm()
            );
        }
    }
}
