//! The ink-overlap preflight, fast enough to run while the user works:
//! candidate pairs come from a sweep over the items sorted by their left
//! edge (only boxes that overlap are checked), and each sample first asks a
//! small per-image block mask (cached by image) whether there is any ink
//! nearby, so the full-resolution alpha is only read where both items may
//! have ink. The answers are exactly those of sampling the working images
//! every [`OVERLAP_STEP_MM`] (see `reference` in the tests).

use std::sync::{Arc, Weak};

use image::RgbaImage;

use crate::{Item, OVERLAP_ALPHA, OVERLAP_STEP_MM};

/// Side of a mask block, pixels.
const BLOCK: u32 = 8;

/// Which [`BLOCK`]² blocks of an image hold any ink (alpha above
/// [`OVERLAP_ALPHA`]), and which block rows do.
pub struct InkMask {
    bw: u32,
    bits: Vec<u64>,
    rows: Vec<bool>,
}

impl InkMask {
    pub fn of(img: &RgbaImage) -> Self {
        let (w, h) = img.dimensions();
        let bw = w.div_ceil(BLOCK).max(1);
        let bh = h.div_ceil(BLOCK).max(1);
        let mut bits = vec![0u64; (bw as usize * bh as usize).div_ceil(64)];
        let mut rows = vec![false; bh as usize];
        let raw = img.as_raw();
        let stride = w as usize * 4;
        for y in 0..h as usize {
            let by = y / BLOCK as usize;
            let row = &raw[y * stride..(y + 1) * stride];
            let mut x = 0usize;
            while x < w as usize {
                let bx = x / BLOCK as usize;
                let end = ((bx + 1) * BLOCK as usize).min(w as usize);
                let k = by * bw as usize + bx;
                if bits[k / 64] & (1 << (k % 64)) == 0
                    && (x..end).any(|i| row[i * 4 + 3] > OVERLAP_ALPHA)
                {
                    bits[k / 64] |= 1 << (k % 64);
                    rows[by] = true;
                }
                x = end;
            }
        }
        Self { bw, bits, rows }
    }

    /// The block holding pixel (px, py) may have ink.
    fn maybe(&self, px: u32, py: u32) -> bool {
        let k = (py / BLOCK) as usize * self.bw as usize + (px / BLOCK) as usize;
        self.bits[k / 64] & (1 << (k % 64)) != 0
    }

    /// Pixel row `py` may have ink somewhere.
    fn row_maybe(&self, py: u32) -> bool {
        self.rows[(py / BLOCK) as usize]
    }
}

/// Masks of the working images seen lately (an image that is gone drops out).
#[derive(Default)]
pub struct MaskCache {
    entries: Vec<(Weak<RgbaImage>, Arc<InkMask>)>,
}

impl MaskCache {
    pub fn get(&mut self, img: &Arc<RgbaImage>) -> Arc<InkMask> {
        self.entries.retain(|(w, _)| w.strong_count() > 0);
        if let Some((_, m)) = self
            .entries
            .iter()
            .find(|(w, _)| std::ptr::eq(w.as_ptr(), Arc::as_ptr(img)))
        {
            return m.clone();
        }
        let m = Arc::new(InkMask::of(img));
        self.entries.push((Arc::downgrade(img), m.clone()));
        m
    }
}

/// An item as the check sees it.
struct Placed<'a> {
    it: &'a Item,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    h_mm: f32,
    mask: Option<Arc<InkMask>>,
}

impl Placed<'_> {
    /// The image pixel under sheet point (x, y), if inside.
    fn pixel(&self, x: f32, y: f32) -> Option<(u32, u32)> {
        let img = &self.it.image;
        let (w, h) = (img.width(), img.height());
        if w == 0 || h == 0 {
            return None;
        }
        let u = (x - self.it.x_mm) / self.it.w_mm.max(1e-3);
        let v = (y - self.it.y_mm) / self.h_mm.max(1e-3);
        if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
            return None;
        }
        Some((
            ((u * w as f32) as u32).min(w - 1),
            ((v * h as f32) as u32).min(h - 1),
        ))
    }

    /// Ink at sheet point (x, y): the same answer as sampling the image.
    fn ink(&self, x: f32, y: f32) -> bool {
        let Some((px, py)) = self.pixel(x, y) else {
            return false;
        };
        if let Some(m) = &self.mask
            && !m.maybe(px, py)
        {
            return false;
        }
        self.it.image.get_pixel(px, py).0[3] > OVERLAP_ALPHA
    }

    /// No ink anywhere on the image row under sheet height `y`.
    fn row_clear(&self, y: f32) -> bool {
        let Some(m) = &self.mask else { return false };
        let h = self.it.image.height();
        if h == 0 {
            return true;
        }
        let v = (y - self.it.y_mm) / self.h_mm.max(1e-3);
        if !(0.0..1.0).contains(&v) {
            return true;
        }
        !m.row_maybe(((v * h as f32) as u32).min(h - 1))
    }
}

/// Pairs `(a, b)`, `a < b`, of items whose ink overlaps, sorted.
pub fn ink_overlaps(items: &[Item], masks: &mut MaskCache) -> Vec<(usize, usize)> {
    let mut placed: Vec<Placed> = items
        .iter()
        .map(|it| {
            let h_mm = it.h_mm();
            Placed {
                it,
                x0: it.x_mm,
                y0: it.y_mm,
                x1: it.x_mm + it.w_mm,
                y1: it.y_mm + h_mm,
                h_mm,
                mask: None,
            }
        })
        .collect();
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by(|&a, &b| placed[a].x0.total_cmp(&placed[b].x0));
    let mut pairs = Vec::new();
    for (k, &a) in order.iter().enumerate() {
        for &b in &order[k + 1..] {
            // Sorted by left edge: nothing further right can overlap `a`.
            if placed[b].x0 >= placed[a].x1 {
                break;
            }
            let (pa, pb) = (&placed[a], &placed[b]);
            if pa.y1.min(pb.y1) > pa.y0.max(pb.y0) && pa.x1.min(pb.x1) > pa.x0.max(pb.x0) {
                pairs.push((a.min(b), a.max(b)));
            }
        }
    }
    pairs.sort_unstable();
    let mut out = Vec::new();
    for (a, b) in pairs {
        // Not checkable until both working images exist (a moment after an
        // edit or a nest's turns): no finding yet rather than a false one.
        if items[a].stale() || items[b].stale() {
            continue;
        }
        for i in [a, b] {
            if placed[i].mask.is_none() {
                placed[i].mask = Some(masks.get(&items[i].image));
            }
        }
        if overlap(&placed[a], &placed[b]) {
            out.push((a, b));
        }
    }
    out
}

/// Whether the ink of `a` and `b` overlaps: the original sampling grid and
/// order, with the masks skipping the samples that can't be ink.
fn overlap(a: &Placed, b: &Placed) -> bool {
    let x0 = a.x0.max(b.x0);
    let y0 = a.y0.max(b.y0);
    let x1 = a.x1.min(b.x1);
    let y1 = a.y1.min(b.y1);
    if x1 <= x0 || y1 <= y0 {
        return false;
    }
    let mut y = y0 + OVERLAP_STEP_MM / 2.0;
    while y < y1 {
        if !(a.row_clear(y) || b.row_clear(y)) {
            let mut x = x0 + OVERLAP_STEP_MM / 2.0;
            while x < x1 {
                if a.ink(x, y) && b.ink(x, y) {
                    return true;
                }
                x += OVERLAP_STEP_MM;
            }
        }
        y += OVERLAP_STEP_MM;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{State, scenes};

    /// Every pair checked the old way: sample both working images.
    fn reference(items: &[Item]) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        for a in 0..items.len() {
            for b in a + 1..items.len() {
                if crate::ink_overlap(&items[a], &items[b]) {
                    out.push((a, b));
                }
            }
        }
        out
    }

    /// Blobs of ink on a transparent canvas, from a seed.
    fn blobs(w: u32, h: u32, seed: u32) -> RgbaImage {
        let mut r = seed.wrapping_mul(2_654_435_761).max(1);
        let mut next = move || {
            r ^= r << 13;
            r ^= r >> 17;
            r ^= r << 5;
            r
        };
        let spots: Vec<(f32, f32, f32)> = (0..4)
            .map(|_| {
                (
                    (next() % w) as f32,
                    (next() % h) as f32,
                    (next() % (w / 3).max(2)) as f32 + 2.0,
                )
            })
            .collect();
        RgbaImage::from_fn(w, h, |x, y| {
            let ink = spots.iter().any(|&(cx, cy, rad)| {
                let (dx, dy) = (x as f32 - cx, y as f32 - cy);
                dx * dx + dy * dy < rad * rad
            });
            // Soft alpha around the threshold too.
            let a = if ink {
                255
            } else {
                ((x * 7 + y * 3) % 12) as u8
            };
            image::Rgba([200, 40, 40, a])
        })
    }

    #[test]
    fn the_fast_check_matches_sampling_every_pair() {
        let mut masks = MaskCache::default();
        for round in 0..12u32 {
            let mut s = State::default();
            for k in 0..9u32 {
                let seed = round * 31 + k;
                let mut it = Item::new(
                    format!("b{k}"),
                    blobs(40 + seed % 90, 30 + (seed * 7) % 110, seed + 1),
                    20.0 + (seed % 5) as f32 * 9.0,
                );
                it.x_mm = ((seed * 13) % 70) as f32 + 0.37 * k as f32;
                it.y_mm = ((seed * 29) % 60) as f32;
                if seed % 4 == 0 {
                    it.turn(1);
                    it.process_now();
                }
                s.items.push(it);
            }
            let want = reference(&s.items);
            assert_eq!(ink_overlaps(&s.items, &mut masks), want, "round {round}");
            assert_eq!(s.ink_overlaps(), want);
        }
    }

    /// The real order sheet (with `OPENDTF_SCENE_ART`): the same pairs as
    /// before, also after moving items onto each other.
    #[test]
    fn the_order_sheet_gives_the_same_overlaps() {
        let mut s = State::default();
        if !scenes::order_sheet(&mut s, true) {
            return;
        }
        let mut masks = MaskCache::default();
        assert_eq!(ink_overlaps(&s.items, &mut masks), reference(&s.items));
        for k in 1..s.items.len() {
            s.items[k].x_mm = s.items[k - 1].x_mm + 7.3;
            s.items[k].y_mm = s.items[k - 1].y_mm + 3.1;
            assert_eq!(ink_overlaps(&s.items, &mut masks), reference(&s.items));
        }
        assert!(
            !reference(&s.items).is_empty(),
            "the stacked sheet overlaps"
        );
    }

    #[test]
    fn a_drag_keeps_the_last_answer_until_the_release() {
        let mut s = State::default();
        let mut a = Item::new("a", blobs(60, 60, 3), 30.0);
        a.x_mm = 0.0;
        let mut b = Item::new(
            "b",
            RgbaImage::from_pixel(10, 10, image::Rgba([0, 0, 0, 255])),
            5.0,
        );
        b.x_mm = 200.0;
        s.items = vec![a, b];
        assert!(s.ink_overlaps().is_empty());
        s.gesture = Some(crate::Gesture::Resize { w: 5.0, h: 5.0 });
        s.items[1].x_mm = 0.0;
        s.items[1].w_mm = 30.0;
        assert!(s.ink_overlaps().is_empty(), "not re-checked mid-drag");
        s.gesture = None;
        assert_eq!(s.ink_overlaps(), reference(&s.items));
        assert_eq!(s.ink_overlaps(), vec![(0, 1)]);
    }
}
