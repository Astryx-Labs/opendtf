//! Snapping and smart guides while moving or resizing items on the sheet
//! (View › Snap, View › Snap To ▸), and the sheet grid (View › Show Grid).
//!
//! A dragged item (or group) snaps its edges and center to the sheet's
//! edges and center, to other items' edges and centers, to the sheet gap
//! from a neighbor, to equal spacing between neighbors and to the grid,
//! within [`THRESHOLD_PX`] screen pixels. Holding ⌘ (Ctrl on Windows and
//! Linux) while dragging moves freely, like Photoshop and Illustrator.
//! Arrow-key nudges never snap.
//!
//! The math ([`snap_deltas`], [`guides`]) is pure and works in sheet mm on
//! plain rectangles; one pass over the other items per axis, no allocation
//! while searching, so it stays fast with hundreds of items.

use rune::{El, el, text};
use serde::{Deserialize, Serialize};

use crate::State;
use crate::view::c;

/// How close (screen pixels) an edge must come to a target to snap.
pub const THRESHOLD_PX: f32 = 6.0;

/// Two positions closer than this (mm) count as the same line.
const SAME: f32 = 0.05;

/// Snap settings (View menu; saved with the preferences).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SnapPrefs {
    /// View › Snap: the master switch.
    pub enabled: bool,
    /// Snap To › Grid.
    pub grid: bool,
    /// Snap To › Smart guides: draw the guide lines and distances.
    pub guides: bool,
    /// Snap To › Item edges and centers (and the sheet gap from a neighbor).
    pub items: bool,
    /// Snap To › Sheet edges and center.
    pub sheet: bool,
    /// Snap To › Equal spacing.
    pub spacing: bool,
    /// View › Show Grid.
    pub show_grid: bool,
    /// Grid line every this many mm; `None` = 1 in (inches) or 25 mm.
    pub grid_mm: Option<f32>,
    /// Subdivisions between grid lines (1 = none).
    pub grid_div: u32,
}

impl Default for SnapPrefs {
    fn default() -> Self {
        Self {
            enabled: true,
            grid: false,
            guides: true,
            items: true,
            sheet: true,
            spacing: true,
            // On since 1.5 (existing preferences: see
            // `Prefs::apply_one_time_defaults`). Snapping to it stays off.
            show_grid: true,
            grid_mm: None,
            grid_div: 4,
        }
    }
}

impl SnapPrefs {
    /// Grid line spacing, mm.
    pub fn grid_step_mm(&self, inch: bool) -> f32 {
        self.grid_mm
            .filter(|v| v.is_finite() && *v >= 1.0)
            .unwrap_or(if inch { 25.4 } else { 25.0 })
    }

    /// Spacing of the finest grid lines (subdivisions), mm.
    pub fn grid_minor_mm(&self, inch: bool) -> f32 {
        self.grid_step_mm(inch) / self.grid_div.clamp(1, 20) as f32
    }
}

/// ⌘ on macOS, Ctrl elsewhere: snapping is off while it is held.
pub fn bypass(m: rune::Mods) -> bool {
    m.cmd || m.ctrl
}

/// A box on the sheet, mm.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(b: [f32; 4]) -> Self {
        Self {
            x: b[0],
            y: b[1],
            w: b[2],
            h: b[3],
        }
    }
    fn lo(&self, a: usize) -> f32 {
        if a == 0 { self.x } else { self.y }
    }
    fn size(&self, a: usize) -> f32 {
        if a == 0 { self.w } else { self.h }
    }
    fn hi(&self, a: usize) -> f32 {
        self.lo(a) + self.size(a)
    }
    fn mid(&self, a: usize) -> f32 {
        self.lo(a) + self.size(a) / 2.0
    }
    fn at(&self, a: usize, anchor: Anchor) -> f32 {
        match anchor {
            Anchor::Lo => self.lo(a),
            Anchor::Mid => self.mid(a),
            Anchor::Hi => self.hi(a),
        }
    }
    /// The two boxes share some of the other axis (side by side along `a`).
    fn beside(&self, o: &Rect, a: usize) -> bool {
        let b = 1 - a;
        o.lo(b) < self.hi(b) && o.hi(b) > self.lo(b)
    }
    fn shift(mut self, a: usize, d: f32) -> Self {
        if a == 0 {
            self.x += d
        } else {
            self.y += d
        }
        self
    }
}

/// Which part of the moving box snaps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    Lo,
    Mid,
    Hi,
}

/// Moving: every edge and the center. Resizing: the far edge only.
pub const MOVE: &[Anchor] = &[Anchor::Lo, Anchor::Mid, Anchor::Hi];
pub const RESIZE: &[Anchor] = &[Anchor::Hi];

/// What the moving box is snapped against.
#[derive(Debug, Clone)]
pub struct World<'a> {
    /// The other items' boxes (not the ones being moved).
    pub others: &'a [Rect],
    pub sheet_w: f32,
    /// A fixed sheet / roll length (its bottom edge and middle snap too).
    pub sheet_h: Option<f32>,
    /// How far the sheet reaches down now (guide lines along it).
    pub sheet_len: f32,
    /// The sheet's gap between items (0 = none).
    pub gap: f32,
    /// The finest grid spacing, mm.
    pub grid: f32,
    pub prefs: SnapPrefs,
    /// Snap distance, mm.
    pub threshold: f32,
}

/// One side of a measured gap.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Ref {
    Me,
    It(usize),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Sheet,
    Align(usize),
    /// The sheet gap between the two.
    Gap(Ref, Ref),
    /// Equal spacing: two gaps of the same size.
    Equal([(Ref, Ref); 2]),
    Grid,
}

/// Every target on axis `a` for `r`'s `anchors`: `f(anchor position, target)`.
fn scan(r: &Rect, a: usize, anchors: &[Anchor], w: &World, mut f: impl FnMut(f32, f32, Kind)) {
    let p = w.prefs;
    let has = |x: Anchor| anchors.contains(&x);
    if p.sheet {
        let (mid, end) = if a == 0 {
            (Some(w.sheet_w / 2.0), Some(w.sheet_w))
        } else {
            (w.sheet_h.map(|h| h / 2.0), w.sheet_h)
        };
        for v in [Some(0.0), mid, end].into_iter().flatten() {
            for &an in anchors {
                f(r.at(a, an), v, Kind::Sheet);
            }
        }
    }
    if p.items {
        for (i, o) in w.others.iter().enumerate() {
            for v in [o.lo(a), o.mid(a), o.hi(a)] {
                for &an in anchors {
                    f(r.at(a, an), v, Kind::Align(i));
                }
            }
            // The sheet gap from a neighbor beside it.
            if w.gap > 0.0 && r.beside(o, a) {
                if has(Anchor::Hi) {
                    f(r.hi(a), o.lo(a) - w.gap, Kind::Gap(Ref::Me, Ref::It(i)));
                }
                if has(Anchor::Lo) {
                    f(r.lo(a), o.hi(a) + w.gap, Kind::Gap(Ref::It(i), Ref::Me));
                }
            }
        }
    }
    if p.spacing {
        equal_targets(r, a, anchors, w, &mut f);
    }
    if p.grid && w.grid > 0.0 {
        for an in [Anchor::Lo, Anchor::Hi] {
            if has(an) {
                let v = r.at(a, an);
                f(v, (v / w.grid).round() * w.grid, Kind::Grid);
            }
        }
    }
}

/// The neighbor beside `of` on the low (`before`) or high side along `a`:
/// the one with the nearest facing edge.
fn neighbor(of: &Rect, a: usize, before: bool, w: &World, skip: Option<usize>) -> Option<usize> {
    let mut best: Option<(usize, f32)> = None;
    for (i, o) in w.others.iter().enumerate() {
        if Some(i) == skip || !of.beside(o, a) {
            continue;
        }
        let (side, key) = if before {
            (o.mid(a) < of.mid(a) && o.hi(a) <= of.lo(a) + SAME, -o.hi(a))
        } else {
            (o.mid(a) > of.mid(a) && o.lo(a) >= of.hi(a) - SAME, o.lo(a))
        };
        if side && best.is_none_or(|(_, k)| key < k) {
            best = Some((i, key));
        }
    }
    best.map(|(i, _)| i)
}

/// Equal-spacing targets: centered between the two neighbors, or one more
/// step of the spacing a neighbor already has to its own neighbor.
fn equal_targets(
    r: &Rect,
    a: usize,
    anchors: &[Anchor],
    w: &World,
    f: &mut impl FnMut(f32, f32, Kind),
) {
    let size = r.size(a);
    // Neighbors by the box's center, so a box overlapping one still finds it.
    let before = {
        let mut best: Option<(usize, f32)> = None;
        for (i, o) in w.others.iter().enumerate() {
            if r.beside(o, a) && o.mid(a) < r.mid(a) && best.is_none_or(|(_, h)| o.hi(a) > h) {
                best = Some((i, o.hi(a)));
            }
        }
        best.map(|b| b.0)
    };
    let after = {
        let mut best: Option<(usize, f32)> = None;
        for (i, o) in w.others.iter().enumerate() {
            if r.beside(o, a) && o.mid(a) >= r.mid(a) && best.is_none_or(|(_, l)| o.lo(a) < l) {
                best = Some((i, o.lo(a)));
            }
        }
        best.map(|b| b.0)
    };
    let has = |x: Anchor| anchors.contains(&x);
    if let (Some(l), Some(n)) = (before, after)
        && has(Anchor::Lo)
    {
        let (lh, nl) = (w.others[l].hi(a), w.others[n].lo(a));
        if nl - lh >= size {
            let k = Kind::Equal([(Ref::It(l), Ref::Me), (Ref::Me, Ref::It(n))]);
            f(r.lo(a), (lh + nl - size) / 2.0, k);
        }
    }
    if let Some(l) = before
        && has(Anchor::Lo)
    {
        let lr = w.others[l];
        if let Some(ll) = neighbor(&lr, a, true, w, Some(l)) {
            let g = lr.lo(a) - w.others[ll].hi(a);
            if g >= 0.0 {
                let k = Kind::Equal([(Ref::It(ll), Ref::It(l)), (Ref::It(l), Ref::Me)]);
                f(r.lo(a), lr.hi(a) + g, k);
            }
        }
    }
    if let Some(n) = after
        && has(Anchor::Hi)
    {
        let nr = w.others[n];
        if let Some(nn) = neighbor(&nr, a, false, w, Some(n)) {
            let g = w.others[nn].lo(a) - nr.hi(a);
            if g >= 0.0 {
                let k = Kind::Equal([(Ref::Me, Ref::It(n)), (Ref::It(n), Ref::It(nn))]);
                f(r.hi(a), nr.lo(a) - g, k);
            }
        }
    }
}

/// The smallest move along each axis (x, y) that snaps `r`, if one is
/// within the threshold.
pub fn snap_deltas(r: &Rect, anchors: &[Anchor], w: &World) -> [Option<f32>; 2] {
    [0, 1].map(|a| {
        let mut best: Option<f32> = None;
        scan(r, a, anchors, w, |at, v, _| {
            let d = v - at;
            if d.abs() <= w.threshold && best.is_none_or(|b| d.abs() < b.abs()) {
                best = Some(d);
            }
        });
        best
    })
}

/// A guide drawn over the sheet, mm.
#[derive(Debug, Clone, PartialEq)]
pub enum Guide {
    /// An alignment line: `vertical` = at x = `at`, from y `from` to `to`
    /// (else at y = `at`, along x).
    Line {
        vertical: bool,
        at: f32,
        from: f32,
        to: f32,
    },
    /// A measured distance from `a` to `b`: along x (`horizontal`) at
    /// y = `at`, else along y at x = `at`. Labeled with its length.
    Gap {
        horizontal: bool,
        a: f32,
        b: f32,
        at: f32,
    },
}

/// The guides for `r` where it now sits (after snapping).
pub fn guides(r: &Rect, anchors: &[Anchor], w: &World) -> Vec<Guide> {
    let mut out: Vec<Guide> = Vec::new();
    for a in [0, 1] {
        let rect_of = |x: Ref| match x {
            Ref::Me => *r,
            Ref::It(i) => w.others[i],
        };
        let mut gaps: Vec<(Ref, Ref)> = Vec::new();
        // The nearest aligned item gets its distance measured.
        let mut nearest: Option<(usize, f32)> = None;
        let mut lines: Vec<(f32, f32, f32)> = Vec::new();
        let b = 1 - a;
        scan(r, a, anchors, w, |at, v, k| {
            if (v - at).abs() > SAME {
                return;
            }
            let span = match k {
                Kind::Sheet => Some((0.0, if a == 0 { w.sheet_len } else { w.sheet_w })),
                Kind::Align(i) => {
                    let o = w.others[i];
                    let d = (o.mid(b) - r.mid(b)).abs();
                    if !r.beside(&o, a) && nearest.is_none_or(|(_, n)| d < n) {
                        nearest = Some((i, d));
                    }
                    Some((r.lo(b).min(o.lo(b)), r.hi(b).max(o.hi(b))))
                }
                Kind::Gap(p, q) => {
                    gaps.push((p, q));
                    None
                }
                Kind::Equal(pairs) => {
                    gaps.extend(pairs);
                    None
                }
                Kind::Grid => None,
            };
            if let Some((from, to)) = span {
                match lines.iter_mut().find(|l| (l.0 - v).abs() <= SAME) {
                    Some(l) => {
                        l.1 = l.1.min(from);
                        l.2 = l.2.max(to);
                    }
                    None => lines.push((v, from, to)),
                }
            }
        });
        for (at, from, to) in lines {
            out.push(Guide::Line {
                vertical: a == 0,
                at,
                from,
                to,
            });
        }
        // The distance to the nearest aligned item, along the guide.
        if let Some((i, _)) = nearest {
            let o = w.others[i];
            let (top, bottom) = if o.mid(b) < r.mid(b) {
                (o, *r)
            } else {
                (*r, o)
            };
            let (g0, g1) = (top.hi(b), bottom.lo(b));
            if g1 - g0 > SAME {
                let lo = r.lo(a).max(o.lo(a));
                let hi = r.hi(a).min(o.hi(a));
                let at = if hi > lo { (lo + hi) / 2.0 } else { r.mid(a) };
                out.push(Guide::Gap {
                    horizontal: a == 1,
                    a: g0,
                    b: g1,
                    at,
                });
            }
        }
        for (p, q) in gaps {
            let (pr, qr) = (rect_of(p), rect_of(q));
            let lo = pr.lo(b).max(qr.lo(b));
            let hi = pr.hi(b).min(qr.hi(b));
            let at = if hi > lo {
                (lo + hi) / 2.0
            } else {
                (pr.mid(b) + qr.mid(b)) / 2.0
            };
            let g = Guide::Gap {
                horizontal: a == 0,
                a: pr.hi(a),
                b: qr.lo(a),
                at,
            };
            if !out.contains(&g) {
                out.push(g);
            }
        }
    }
    out
}

/// Snap a moving box: the snapped box and its guides.
pub fn snap_move(r: Rect, w: &World) -> (Rect, Vec<Guide>) {
    let [dx, dy] = snap_deltas(&r, MOVE, w);
    let r = r.shift(0, dx.unwrap_or(0.0)).shift(1, dy.unwrap_or(0.0));
    (r, guides(&r, MOVE, w))
}

/// Snap a box being resized from its bottom-right corner. `ratio` (h / w)
/// keeps the proportions: then the axis that comes closer wins and the
/// other follows.
pub fn snap_resize(r: Rect, ratio: Option<f32>, w: &World) -> (Rect, Vec<Guide>) {
    let [dx, dy] = snap_deltas(&r, RESIZE, w);
    let mut out = r;
    match ratio {
        None => {
            out.w += dx.unwrap_or(0.0);
            out.h += dy.unwrap_or(0.0);
        }
        Some(k) => {
            let by_x = match (dx, dy) {
                (Some(x), Some(y)) => x.abs() <= y.abs(),
                (Some(_), None) => true,
                (None, Some(_)) => false,
                (None, None) => return (r, Vec::new()),
            };
            if by_x {
                out.w += dx.unwrap_or(0.0);
                out.h = out.w * k;
            } else {
                out.h += dy.unwrap_or(0.0);
                out.w = out.h / k.max(1e-4);
            }
        }
    }
    (out, guides(&out, RESIZE, w))
}

// ── state ─────────────────────────────────────────────────────────────

impl State {
    fn snap_world<'a>(&self, others: &'a [Rect]) -> World<'a> {
        let p = self.prefs.prefs.snap;
        World {
            others,
            sheet_w: self.roll_mm,
            sheet_h: self.media.fixed_length_mm(),
            sheet_len: self.length_mm(),
            gap: self.spacing_mm,
            grid: p.grid_minor_mm(self.inch),
            prefs: p,
            threshold: THRESHOLD_PX / self.zoom.max(1e-3),
        }
    }

    /// The boxes of the items not in `skip`.
    fn snap_others(&self, skip: &[usize]) -> Vec<Rect> {
        self.items
            .iter()
            .enumerate()
            .filter(|(i, _)| !skip.contains(i))
            .map(|(_, it)| Rect::new([it.x_mm, it.y_mm, it.w_mm, it.h_mm()]))
            .collect()
    }

    /// Snapping applies now (View › Snap on, the bypass key not held).
    fn snapping(&self, bypass: bool) -> bool {
        self.prefs.prefs.snap.enabled && !bypass
    }

    /// A selection drag wants its top-left at `to` (mm): where it snaps to.
    /// Updates the smart guides.
    pub fn snap_move_to(&mut self, to: [f32; 2], bypass: bool) -> [f32; 2] {
        self.snap_guides.clear();
        let Some(b) = self.selection_bounds() else {
            return to;
        };
        if !self.snapping(bypass) {
            return to;
        }
        let others = self.snap_others(&self.selection);
        let w = self.snap_world(&others);
        let (r, g) = snap_move(Rect::new([to[0], to[1], b[2], b[3]]), &w);
        if w.prefs.guides {
            self.snap_guides = g;
        }
        [r.x, r.y]
    }

    /// A corner drag on item `i` wants size `w` × `h` (mm); `ratio` (h / w)
    /// when the proportions are kept. The snapped size; updates the guides.
    pub fn snap_size(
        &mut self,
        i: usize,
        size: [f32; 2],
        ratio: Option<f32>,
        bypass: bool,
    ) -> [f32; 2] {
        self.snap_guides.clear();
        let Some(it) = self.items.get(i) else {
            return size;
        };
        if !self.snapping(bypass) {
            return size;
        }
        let r = Rect::new([it.x_mm, it.y_mm, size[0], size[1]]);
        let others = self.snap_others(&[i]);
        let w = self.snap_world(&others);
        let (r, g) = snap_resize(r, ratio, &w);
        if w.prefs.guides {
            self.snap_guides = g;
        }
        [r.w, r.h]
    }

    /// Change a snap setting and save it with the preferences.
    pub fn set_snap(&mut self, f: impl FnOnce(&mut SnapPrefs)) {
        self.set_prefs(|p| f(&mut p.snap));
    }

    /// A guide's distance label, in the display units.
    pub fn snap_label(&self, mm: f32) -> String {
        if self.inch {
            format!("{:.2} in", mm / 25.4)
        } else if mm < 100.0 {
            format!("{mm:.1} mm")
        } else {
            format!("{mm:.0} mm")
        }
    }
}

// ── drawing ───────────────────────────────────────────────────────────

fn guide_col() -> rune::Color {
    c(0xff3da5)
}

/// The smart guides over the sheet (canvas points, sheet-relative).
pub fn overlay(s: &State) -> Vec<El> {
    let z = s.zoom;
    let col = guide_col();
    let mut out = Vec::new();
    for (n, g) in s.snap_guides.iter().enumerate() {
        match *g {
            Guide::Line {
                vertical,
                at,
                from,
                to,
            } => {
                let (x, y, w, h) = if vertical {
                    (at * z - 0.5, from * z, 1.0, (to - from) * z)
                } else {
                    (from * z, at * z - 0.5, (to - from) * z, 1.0)
                };
                out.push(
                    el().key(format!("snap-line-{n}"))
                        .absolute(x, y)
                        .size(w.max(1.0), h.max(1.0))
                        .fill(col)
                        .inert(),
                );
            }
            Guide::Gap {
                horizontal,
                a,
                b,
                at,
            } => {
                let len = (b - a) * z;
                if len < 1.0 {
                    continue;
                }
                let (x, y, w, h) = if horizontal {
                    (a * z, at * z - 0.5, len, 1.0)
                } else {
                    (at * z - 0.5, a * z, 1.0, len)
                };
                out.push(
                    el().key(format!("snap-gap-{n}"))
                        .absolute(x, y)
                        .size(w, h)
                        .fill(col)
                        .inert(),
                );
                // End caps.
                for (e, p) in [a, b].into_iter().enumerate() {
                    let (cx, cy, cw, ch) = if horizontal {
                        (p * z - 0.5, at * z - 4.0, 1.0, 8.0)
                    } else {
                        (at * z - 4.0, p * z - 0.5, 8.0, 1.0)
                    };
                    out.push(
                        el().key(format!("snap-cap-{n}-{e}"))
                            .absolute(cx, cy)
                            .size(cw, ch)
                            .fill(col)
                            .inert(),
                    );
                }
                let label = s.snap_label(b - a);
                let lw = 10.0 + 6.2 * label.chars().count() as f32;
                // On the line when it's long enough, else beside it.
                let fits = len >= if horizontal { lw + 12.0 } else { 30.0 };
                let (mx, my) = match (horizontal, fits) {
                    (true, true) => ((a + b) / 2.0 * z, at * z),
                    (true, false) => ((a + b) / 2.0 * z, at * z - 16.0),
                    (false, true) => (at * z, (a + b) / 2.0 * z),
                    (false, false) => (at * z + lw / 2.0 + 6.0, (a + b) / 2.0 * z),
                };
                out.push(
                    el().key(format!("snap-label-{n}"))
                        .absolute(mx - lw / 2.0, my - 9.0)
                        .size(lw, 18.0)
                        .radius(4.0)
                        .fill(col)
                        .center()
                        .child(
                            text(label)
                                .font(crate::view_kit::TINY)
                                .color(rune::Color::srgb(0xffffff)),
                        )
                        .inert(),
                );
            }
        }
    }
    out
}

/// The visible part of the sheet grid (View › Show Grid): main lines and
/// their subdivisions, thinned out when zoomed far out.
pub fn grid(s: &State) -> Vec<El> {
    let p = s.prefs.prefs.snap;
    if !p.show_grid {
        return Vec::new();
    }
    let z = s.zoom.max(1e-3);
    let major = p.grid_step_mm(s.inch);
    let div = p.grid_div.clamp(1, 20);
    let mut minor = major / div as f32;
    // Subdivisions only while at least 8 px apart; main lines at least 12.
    let show_minor = minor * z >= 8.0 && div > 1;
    let mut every = 1u32;
    while !show_minor && major * every as f32 * z < 12.0 {
        every *= 2;
    }
    if !show_minor {
        minor = major * every as f32;
    }
    let (sw, sh) = (s.roll_mm, s.length_mm());
    // Only the lines in view (the stage clips the rest).
    let o = s.sheet_origin();
    let [vw, vh] = s.view_size;
    let (vw, vh) = if vw > 0.0 && vh > 0.0 {
        (vw, vh)
    } else {
        (sw * z + o[0], sh * z + o[1])
    };
    let x0 = (-o[0] / z).max(0.0);
    let x1 = ((vw - o[0]) / z).min(sw);
    let y0 = (-o[1] / z).max(0.0);
    let y1 = ((vh - o[1]) / z).min(sh);
    let line = |n: u32| {
        let k = !show_minor || n.is_multiple_of(div);
        if k {
            c(0x9aa3b5).alpha(0.30)
        } else {
            c(0x9aa3b5).alpha(0.12)
        }
    };
    let mut out = Vec::new();
    if x1 <= x0 || y1 <= y0 {
        return out;
    }
    let first = (x0 / minor).ceil() as u32;
    let mut n = first;
    while (n as f32) * minor <= x1 && out.len() < 600 {
        let x = n as f32 * minor;
        out.push(
            el().key(format!("grid-x-{n}"))
                .absolute(x * z - 0.5, y0 * z)
                .size(1.0, (y1 - y0) * z)
                .fill(line(n))
                .inert(),
        );
        n += 1;
    }
    let mut n = (y0 / minor).ceil() as u32;
    while (n as f32) * minor <= y1 && out.len() < 1200 {
        let y = n as f32 * minor;
        out.push(
            el().key(format!("grid-y-{n}"))
                .absolute(x0 * z, y * z - 0.5)
                .size((x1 - x0) * z, 1.0)
                .fill(line(n))
                .inert(),
        );
        n += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world(others: &[Rect]) -> World<'_> {
        World {
            others,
            sheet_w: 600.0,
            sheet_h: None,
            sheet_len: 1000.0,
            gap: 5.0,
            grid: 6.35,
            prefs: SnapPrefs::default(),
            threshold: 2.0,
        }
    }

    fn r(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn snaps_to_sheet_edges_and_center() {
        let w = world(&[]);
        // Left edge 1.5 mm from the sheet's edge: snaps to 0.
        let (s, g) = snap_move(r(1.5, 300.0, 100.0, 50.0), &w);
        assert!(close(s.x, 0.0));
        assert!(
            g.iter()
                .any(|g| matches!(g, Guide::Line { vertical: true, at, .. } if close(*at, 0.0)))
        );
        // Center 1 mm off the sheet's center (300): snaps.
        let (s, _) = snap_move(r(251.0, 300.0, 100.0, 50.0), &w);
        assert!(close(s.x + 50.0, 300.0));
        // Too far: stays.
        let (s, g) = snap_move(r(260.0, 300.0, 100.0, 50.0), &w);
        assert!(close(s.x, 260.0));
        assert!(g.is_empty());
    }

    #[test]
    fn snaps_to_other_items_edges_and_centers() {
        let others = [r(100.0, 10.0, 80.0, 40.0)];
        let w = world(&others);
        // Moving box below it, left edge 1 mm off its left edge.
        let (s, g) = snap_move(r(101.0, 200.0, 50.0, 50.0), &w);
        assert!(close(s.x, 100.0));
        // The line spans both boxes, with the distance between them labeled.
        assert!(g.iter().any(|g| matches!(g,
            Guide::Line { vertical: true, at, from, to }
                if close(*at, 100.0) && close(*from, 10.0) && close(*to, 250.0))));
        assert!(g.iter().any(|g| matches!(g,
            Guide::Gap { horizontal: false, a, b, .. } if close(*a, 50.0) && close(*b, 200.0))));
        // Centers: 140 vs moving center 141.5.
        let (s, _) = snap_move(r(116.5, 300.0, 50.0, 50.0), &w);
        assert!(close(s.x + 25.0, 140.0));
    }

    #[test]
    fn snaps_to_the_sheet_gap_from_a_neighbor() {
        let others = [r(100.0, 100.0, 50.0, 50.0)];
        let mut w = world(&others);
        w.prefs.sheet = false;
        // Right of it, 6 mm away: snaps to the 5 mm sheet gap.
        let (s, g) = snap_move(r(156.0, 120.0, 30.0, 20.0), &w);
        assert!(close(s.x, 155.0));
        assert!(g.iter().any(|g| matches!(g,
            Guide::Gap { horizontal: true, a, b, .. } if close(*a, 150.0) && close(*b, 155.0))));
    }

    #[test]
    fn equal_spacing_between_and_beside_neighbors() {
        let mut w;
        // Two boxes 100 apart (gap 100 from 50 to 150): a 20 wide box
        // centered between them sits at 90.
        let others = [r(0.0, 0.0, 50.0, 30.0), r(150.0, 0.0, 50.0, 30.0)];
        w = world(&others);
        w.prefs.items = false;
        w.prefs.sheet = false;
        let (s, g) = snap_move(r(91.5, 5.0, 20.0, 20.0), &w);
        assert!(close(s.x, 90.0), "{}", s.x);
        let gaps: Vec<_> = g
            .iter()
            .filter_map(|g| match g {
                Guide::Gap {
                    horizontal: true,
                    a,
                    b,
                    ..
                } => Some(b - a),
                _ => None,
            })
            .collect();
        assert_eq!(gaps.len(), 2);
        assert!(close(gaps[0], gaps[1]) && close(gaps[0], 40.0));

        // A row with a 30 mm gap: the next box snaps 30 mm after the last.
        let row = [r(0.0, 0.0, 40.0, 40.0), r(70.0, 0.0, 40.0, 40.0)];
        w = world(&row);
        w.prefs.items = false;
        w.prefs.sheet = false;
        let (s, _) = snap_move(r(141.2, 0.0, 40.0, 40.0), &w);
        assert!(close(s.x, 140.0), "{}", s.x);
        // And before the first one, from the right.
        let row = [r(100.0, 0.0, 40.0, 40.0), r(170.0, 0.0, 40.0, 40.0)];
        w = world(&row);
        w.prefs.items = false;
        w.prefs.sheet = false;
        let (s, _) = snap_resize(r(10.0, 0.0, 59.0, 40.0), None, &w);
        assert!(close(s.x + s.w, 70.0), "{}", s.w);
        // Off: no equal spacing.
        w.prefs.spacing = false;
        let (s, _) = snap_move(r(141.2, 0.0, 40.0, 40.0), &w);
        assert!(close(s.x, 141.2));
    }

    #[test]
    fn grid_snaps_edges_when_on() {
        let mut w = world(&[]);
        w.prefs.sheet = false;
        let (s, _) = snap_move(r(13.5, 20.0, 30.0, 30.0), &w);
        assert!(close(s.x, 13.5), "grid snapping is off by default");
        w.prefs.grid = true;
        let (s, g) = snap_move(r(13.5, 20.0, 30.0, 30.0), &w);
        assert!(close(s.x, 12.7), "{}", s.x);
        // Bottom edge 50 → 50.8 is nearer than top 20 → 19.05.
        assert!(close(s.y + s.h, 50.8), "{}", s.y);
        assert!(g.is_empty(), "the grid itself is the guide");
    }

    #[test]
    fn resize_snaps_the_far_edge_and_keeps_proportions() {
        let others = [r(200.0, 0.0, 50.0, 300.0)];
        let w = world(&others);
        // Free: right edge to the neighbor's left edge (199 → 200).
        let (s, _) = snap_resize(r(0.0, 0.0, 199.0, 77.0), None, &w);
        assert!(close(s.w, 200.0));
        assert!(close(s.h, 77.0));
        // Locked 1:2: the width snaps and the height follows.
        let (s, _) = snap_resize(r(0.0, 0.0, 199.0, 398.0), Some(2.0), &w);
        assert!(close(s.w, 200.0) && close(s.h, 400.0));
    }

    #[test]
    fn many_items_stay_fast() {
        let others: Vec<Rect> = (0..400)
            .map(|i| r((i % 20) as f32 * 30.0, (i / 20) as f32 * 30.0, 25.0, 25.0))
            .collect();
        let w = world(&others);
        let t = std::time::Instant::now();
        for k in 0..200 {
            let _ = snap_move(r(k as f32 * 0.7, 100.0, 25.0, 25.0), &w);
        }
        assert!(t.elapsed().as_millis() < 2000);
    }

    #[test]
    fn bypass_key_and_master_switch_turn_snapping_off() {
        let mut s = State::default();
        let mut a = crate::Item::new("a", image::RgbaImage::new(10, 10), 50.0);
        a.x_mm = 1.5;
        a.y_mm = 40.0;
        s.items.push(a);
        s.select(Some(0));
        s.zoom = 1.0; // 6 px = 6 mm
        assert_eq!(s.snap_move_to([1.5, 40.0], false), [0.0, 40.0]);
        assert!(!s.snap_guides.is_empty());
        let m = rune::Mods {
            cmd: true,
            ..Default::default()
        };
        assert!(bypass(m));
        assert_eq!(s.snap_move_to([1.5, 40.0], bypass(m)), [1.5, 40.0]);
        assert!(s.snap_guides.is_empty());
        s.set_snap(|p| p.enabled = false);
        assert_eq!(s.snap_move_to([1.5, 40.0], false), [1.5, 40.0]);
        // Smart guides off: still snaps, draws nothing.
        s.set_snap(|p| {
            p.enabled = true;
            p.guides = false;
        });
        assert_eq!(s.snap_move_to([1.5, 40.0], false), [0.0, 40.0]);
        assert!(s.snap_guides.is_empty());
    }
}
