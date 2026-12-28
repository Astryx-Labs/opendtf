//! Background removal masks: which pixels each cleared area
//! ([`crate::edit::BgArea`]) clears, and their union.
//!
//! Every area's mask is found on the same input image, so the cutout doesn't
//! depend on the order of the areas. Masks are cached per (input image,
//! area): when one area's tolerance or point changes, the others are reused,
//! so several areas stay interactive. Uncached masks are computed in
//! parallel.

use std::sync::{Arc, Mutex};

use image::RgbaImage;

use crate::edit::{BgArea, BgMode};

/// One bit per pixel, row-major: set = cleared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mask {
    pub w: u32,
    pub h: u32,
    bits: Vec<u64>,
}

impl Mask {
    fn new(w: u32, h: u32) -> Self {
        Self {
            w,
            h,
            bits: vec![0; (w as usize * h as usize).div_ceil(64)],
        }
    }

    #[inline]
    pub fn get(&self, i: usize) -> bool {
        self.bits[i >> 6] >> (i & 63) & 1 == 1
    }

    #[inline]
    fn set(&mut self, i: usize) {
        self.bits[i >> 6] |= 1 << (i & 63);
    }

    /// Pixel (x, y) is cleared.
    pub fn at(&self, x: u32, y: u32) -> bool {
        self.get((y * self.w + x) as usize)
    }

    /// How many pixels are cleared.
    pub fn count(&self) -> usize {
        self.bits.iter().map(|b| b.count_ones() as usize).sum()
    }

    fn union_with(&mut self, o: &Mask) {
        for (a, b) in self.bits.iter_mut().zip(&o.bits) {
            *a |= b;
        }
    }

    fn bytes(&self) -> usize {
        self.bits.len() * 8
    }
}

/// The settings that decide an area's mask (a Global area ignores its point).
fn key_of(a: &BgArea) -> BgArea {
    BgArea {
        tolerance: a.tolerance.max(0.0),
        seed: if a.mode == BgMode::Global {
            None
        } else {
            a.seed
        },
        ..*a
    }
}

/// The pixels area `a` clears in `img` (without the cache).
pub fn area_mask(img: &RgbaImage, a: &BgArea) -> Mask {
    let (w, h) = img.dimensions();
    let mut m = Mask::new(w, h);
    if w == 0 || h == 0 {
        return m;
    }
    let tol = a.tolerance.max(0.0);
    let near = |p: &[u8]| crate::edit::dist_pct(p, a.color) <= tol;
    match a.mode {
        BgMode::Global => {
            for (i, p) in img.as_raw().as_chunks::<4>().0.iter().enumerate() {
                if near(p) {
                    m.set(i);
                }
            }
        }
        BgMode::Flood => {
            // A flood passes through pixels that are already clear.
            let hit: Vec<bool> = img
                .as_raw()
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| p[3] == 0 || near(p))
                .collect();
            let (w, h) = (w as usize, h as usize);
            let mut stack: Vec<usize> = Vec::new();
            match a.seed {
                Some([u, v]) => {
                    let x = ((u * w as f32) as usize).min(w - 1);
                    let y = ((v * h as f32) as usize).min(h - 1);
                    stack.push(y * w + x);
                }
                None => {
                    for x in 0..w {
                        stack.push(x);
                        stack.push((h - 1) * w + x);
                    }
                    for y in 0..h {
                        stack.push(y * w);
                        stack.push(y * w + w - 1);
                    }
                }
            }
            while let Some(i) = stack.pop() {
                if m.get(i) || !hit[i] {
                    continue;
                }
                m.set(i);
                let x = i % w;
                if x > 0 {
                    stack.push(i - 1);
                }
                if x + 1 < w {
                    stack.push(i + 1);
                }
                if i >= w {
                    stack.push(i - w);
                }
                if i + w < w * h {
                    stack.push(i + w);
                }
            }
        }
    }
    m
}

/// A fingerprint of the image's pixels (xxHash64-style lanes).
pub(crate) fn fingerprint(img: &RgbaImage) -> u64 {
    const P1: u64 = 0x9E37_79B1_85EB_CA87;
    const P2: u64 = 0xC2B2_AE3D_27D4_EB4F;
    let round = |acc: u64, x: u64| {
        acc.wrapping_add(x.wrapping_mul(P2))
            .rotate_left(31)
            .wrapping_mul(P1)
    };
    let raw = img.as_raw();
    let mut lanes = [P1.wrapping_add(P2), P2, 0, P1.wrapping_neg()];
    let (chunks, rest) = raw.as_chunks::<32>();
    for c in chunks {
        for (k, l) in lanes.iter_mut().enumerate() {
            let x = u64::from_le_bytes(c[k * 8..k * 8 + 8].try_into().unwrap());
            *l = round(*l, x);
        }
    }
    let mut h = lanes[0]
        .rotate_left(1)
        .wrapping_add(lanes[1].rotate_left(7))
        .wrapping_add(lanes[2].rotate_left(12))
        .wrapping_add(lanes[3].rotate_left(18));
    for &b in rest {
        h = round(h, b as u64);
    }
    h ^= (img.width() as u64) << 32 | img.height() as u64;
    h ^= h >> 33;
    h = h.wrapping_mul(P2);
    h ^= h >> 29;
    h
}

struct Entry {
    image: u64,
    w: u32,
    h: u32,
    area: BgArea,
    mask: Arc<Mask>,
    used: u64,
}

#[derive(Default)]
struct Cache {
    entries: Vec<Entry>,
    clock: u64,
}

/// Masks kept between runs, in bytes (a mask is one bit per pixel).
const CACHE_BYTES: usize = 96 << 20;

static CACHE: Mutex<Cache> = Mutex::new(Cache {
    entries: Vec::new(),
    clock: 0,
});

impl Cache {
    fn get(&mut self, image: u64, w: u32, h: u32, area: &BgArea) -> Option<Arc<Mask>> {
        self.clock += 1;
        let now = self.clock;
        let e = self
            .entries
            .iter_mut()
            .find(|e| e.image == image && e.w == w && e.h == h && e.area == *area)?;
        e.used = now;
        Some(e.mask.clone())
    }

    fn put(&mut self, image: u64, area: BgArea, mask: Arc<Mask>) {
        if mask.bytes() > CACHE_BYTES / 2 {
            return;
        }
        self.clock += 1;
        let (w, h) = (mask.w, mask.h);
        self.entries.push(Entry {
            image,
            w,
            h,
            area,
            mask,
            used: self.clock,
        });
        while self.entries.iter().map(|e| e.mask.bytes()).sum::<usize>() > CACHE_BYTES {
            let Some(old) = self
                .entries
                .iter()
                .enumerate()
                .min_by_key(|(_, e)| e.used)
                .map(|(i, _)| i)
            else {
                break;
            };
            self.entries.swap_remove(old);
        }
    }
}

/// Every area's mask for `img`, from the cache where it can be; the rest
/// are computed in parallel and cached.
pub fn masks(img: &RgbaImage, areas: &[BgArea]) -> Vec<Arc<Mask>> {
    let (w, h) = img.dimensions();
    let keys: Vec<BgArea> = areas.iter().map(key_of).collect();
    let image = fingerprint(img);
    let mut got: Vec<Option<Arc<Mask>>> = {
        let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        keys.iter().map(|k| c.get(image, w, h, k)).collect()
    };
    let missing: Vec<usize> = (0..keys.len()).filter(|&i| got[i].is_none()).collect();
    let made: Vec<(usize, Arc<Mask>)> = if missing.len() > 1 {
        std::thread::scope(|sc| {
            let jobs: Vec<_> = missing
                .iter()
                .map(|&i| {
                    let k = &keys[i];
                    (i, sc.spawn(move || area_mask(img, k)))
                })
                .collect();
            jobs.into_iter()
                .map(|(i, j)| (i, Arc::new(j.join().expect("mask thread"))))
                .collect()
        })
    } else {
        missing
            .iter()
            .map(|&i| (i, Arc::new(area_mask(img, &keys[i]))))
            .collect()
    };
    if !made.is_empty() {
        let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        for (i, m) in &made {
            c.put(image, keys[*i], m.clone());
        }
    }
    for (i, m) in made {
        got[i] = Some(m);
    }
    got.into_iter().map(|m| m.expect("every mask")).collect()
}

/// The union of the areas' masks on `img`.
pub fn union(img: &RgbaImage, areas: &[BgArea]) -> Mask {
    let (w, h) = img.dimensions();
    let mut all = Mask::new(w, h);
    for m in masks(img, areas) {
        all.union_with(&m);
    }
    all
}

/// Clear (alpha 0) every pixel in any area's region.
pub fn clear(img: &mut RgbaImage, areas: &[BgArea]) {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 || areas.is_empty() {
        return;
    }
    let src = img.clone();
    let all = clear_hard(img, areas);
    refine_edges(&src, img, &all, areas);
}

/// Every pixel in any area's region cleared (alpha 0), nothing else
/// changed: the region rule, as it has been since areas (1.3). Returns the
/// region.
fn clear_hard(img: &mut RgbaImage, areas: &[BgArea]) -> Mask {
    let all = union(img, areas);
    for (i, p) in img.as_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
        if all.get(i) {
            p[3] = 0;
        }
    }
    all
}

/// Kept pixels this close to a cleared one are edge pixels: anti-aliasing
/// blended them with the background.
const EDGE_BAND: i64 = 2;
/// Cosine between two colors' directions from the background for them to
/// be on the same blend line.
const SAME_LINE: f32 = 0.95;

/// The edge of a cutout: each kept pixel within [`EDGE_BAND`] of the
/// cleared region is a blend of the art and the background. Its share of
/// art (projected between the background color and the most distinct art
/// color nearby) decides it: under half is background (cleared), otherwise
/// it keeps the art's color with the background's tint taken out. Pixels
/// stay fully opaque or fully clear, and the outline follows the blend
/// rather than the tolerance's pixel steps.
fn refine_edges(src: &RgbaImage, img: &mut RgbaImage, all: &Mask, areas: &[BgArea]) {
    let (w, h) = (src.width() as i64, src.height() as i64);
    let px = src.as_raw().as_chunks::<4>().0;
    let cleared = |x: i64, y: i64| all.get((y * w + x) as usize);
    let kept = |x: i64, y: i64| !cleared(x, y) && px[(y * w + x) as usize][3] > 0;
    let out = img.as_mut().as_chunks_mut::<4>().0;
    let f = |p: &[u8; 4], i: usize| p[i] as f32;
    for y in 0..h {
        for x in 0..w {
            if !kept(x, y) {
                continue;
            }
            let window = |r: i64| {
                (-r..=r)
                    .flat_map(move |dy| (-r..=r).map(move |dx| (x + dx, y + dy)))
                    .filter(|&(nx, ny)| nx >= 0 && ny >= 0 && nx < w && ny < h)
            };
            if !window(EDGE_BAND).any(|(nx, ny)| cleared(nx, ny)) {
                continue;
            }
            let p = &px[(y * w + x) as usize];
            // The background this edge was blended with: the nearest area's.
            let Some(area) = areas.iter().min_by(|a, b| {
                crate::edit::dist_pct(p, a.color).total_cmp(&crate::edit::dist_pct(p, b.color))
            }) else {
                continue;
            };
            let bg = area.color.map(|c| c as f32);
            // The art's own color: of the kept pixels nearby on the same
            // blend line (seen from the background, the same direction as
            // this pixel), the one furthest from the background. Another
            // color nearby (a dark outline) is a different art color, not
            // what this pixel was blended from.
            let v: [f32; 3] = std::array::from_fn(|i| f(p, i) - bg[i]);
            let vv: f32 = v.iter().map(|x| x * x).sum();
            let along = |q: &[u8; 4]| {
                let u: [f32; 3] = std::array::from_fn(|i| f(q, i) - bg[i]);
                let uu: f32 = u.iter().map(|x| x * x).sum();
                let dot: f32 = (0..3).map(|i| u[i] * v[i]).sum();
                (dot > 0.0 && dot * dot >= SAME_LINE * SAME_LINE * uu * vv).then_some(uu)
            };
            let Some(art) = window(EDGE_BAND + 1)
                .filter(|&(nx, ny)| kept(nx, ny))
                .map(|(nx, ny)| &px[(ny * w + nx) as usize])
                .filter_map(|q| along(q).map(|uu| (q, uu)))
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(q, _)| q)
            else {
                continue;
            };
            let d: [f32; 3] = std::array::from_fn(|i| f(art, i) - bg[i]);
            let dd: f32 = d.iter().map(|v| v * v).sum();
            // Too little contrast to tell art from background: leave it.
            if crate::edit::dist_pct(art, area.color) < area.tolerance.max(4.0) * 1.5 || dd <= 0.0 {
                continue;
            }
            let a = ((0..3).map(|i| (f(p, i) - bg[i]) * d[i]).sum::<f32>() / dd).clamp(0.0, 1.0);
            let o = &mut out[(y * w + x) as usize];
            if a < 0.5 {
                o[3] = 0;
            } else {
                // Never past the art's own color: a pixel just over half
                // art would otherwise be pushed beyond it (bright specks).
                for i in 0..3 {
                    let (lo, hi) = (f(p, i).min(f(art, i)), f(p, i).max(f(art, i)));
                    o[i] = (bg[i] + (f(p, i) - bg[i]) / a).clamp(lo, hi).round() as u8;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::{RemoveBg, remove_bg};
    use image::Rgba;

    /// The one-area removal as it was before areas (1.3), kept to prove a
    /// migrated project renders byte for byte the same.
    fn legacy_remove_bg(
        img: &mut RgbaImage,
        color: [u8; 3],
        tol: f32,
        mode: BgMode,
        seed: Option<[f32; 2]>,
    ) {
        let (w, h) = img.dimensions();
        if w == 0 || h == 0 {
            return;
        }
        let tol = tol.max(0.0);
        let dist = |p: &Rgba<u8>| crate::edit::dist_pct(&p.0, color);
        let hit = |p: &Rgba<u8>| p.0[3] == 0 || dist(p) <= tol;
        match mode {
            BgMode::Global => {
                for p in img.pixels_mut() {
                    if dist(p) <= tol {
                        p.0[3] = 0;
                    }
                }
            }
            BgMode::Flood => {
                let mut seen = vec![false; (w * h) as usize];
                let mut stack: Vec<(u32, u32)> = Vec::new();
                match seed {
                    Some([u, v]) => {
                        let x = ((u * w as f32) as u32).min(w - 1);
                        let y = ((v * h as f32) as u32).min(h - 1);
                        stack.push((x, y));
                    }
                    None => {
                        for x in 0..w {
                            stack.push((x, 0));
                            stack.push((x, h - 1));
                        }
                        for y in 0..h {
                            stack.push((0, y));
                            stack.push((w - 1, y));
                        }
                    }
                }
                while let Some((x, y)) = stack.pop() {
                    let i = (y * w + x) as usize;
                    if seen[i] || !hit(img.get_pixel(x, y)) {
                        continue;
                    }
                    seen[i] = true;
                    img.get_pixel_mut(x, y).0[3] = 0;
                    if x > 0 {
                        stack.push((x - 1, y));
                    }
                    if x + 1 < w {
                        stack.push((x + 1, y));
                    }
                    if y > 0 {
                        stack.push((x, y - 1));
                    }
                    if y + 1 < h {
                        stack.push((x, y + 1));
                    }
                }
            }
        }
    }

    /// Noisy art: a light backdrop, blobs, a few already-clear pixels.
    fn art(w: u32, h: u32, salt: u32) -> RgbaImage {
        RgbaImage::from_fn(w, h, |x, y| {
            let n = (x.wrapping_mul(73_856_093) ^ y.wrapping_mul(19_349_663) ^ salt)
                .wrapping_mul(2_654_435_761)
                >> 24;
            let (dx, dy) = (x as f32 - w as f32 / 2.0, y as f32 - h as f32 / 2.0);
            let d = (dx * dx + dy * dy).sqrt();
            let base: [u8; 3] = if d < w as f32 / 6.0 {
                [240, 240, 236]
            } else if d < w as f32 / 3.0 {
                [200, 60, 40]
            } else {
                [235, 236, 240]
            };
            let j = (n % 23) as u8;
            let a = if n.is_multiple_of(97) { 0 } else { 255 };
            Rgba([
                base[0].saturating_sub(j),
                base[1].saturating_sub(j / 2),
                base[2].saturating_sub(j),
                a,
            ])
        })
    }

    fn area(color: [u8; 3], tolerance: f32, mode: BgMode, seed: Option<[f32; 2]>) -> BgArea {
        BgArea {
            color,
            tolerance,
            mode,
            seed,
        }
    }

    fn alpha(img: &RgbaImage) -> Vec<u8> {
        img.pixels().map(|p| p.0[3]).collect()
    }

    #[test]
    /// The region an area clears is the old single-color removal's, byte
    /// for byte (1.12.5 then refines the edge: [`refine_edges`]).
    fn one_area_renders_byte_identically_to_the_old_single_color_removal() {
        for (salt, (w, h)) in [(1, (64, 48)), (2, (97, 131)), (3, (1, 40)), (4, (300, 200))] {
            let img = art(w, h, salt);
            for mode in [BgMode::Flood, BgMode::Global] {
                for seed in [None, Some([0.0, 0.0]), Some([0.5, 0.5]), Some([0.99, 0.2])] {
                    for tol in [0.0, 5.0, 12.0, 30.0, -3.0] {
                        for color in [[235, 236, 240], [240, 240, 236], [255, 255, 255]] {
                            let mut old = img.clone();
                            legacy_remove_bg(&mut old, color, tol, mode, seed);
                            let mut new = img.clone();
                            clear_hard(&mut new, &[area(color, tol, mode, seed)]);
                            assert!(
                                old.as_raw() == new.as_raw(),
                                "{w}×{h} {mode:?} {seed:?} tol {tol} {color:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_cutout_is_the_union_of_every_areas_region_in_any_order() {
        let img = art(120, 90, 7);
        let a = area([235, 236, 240], 8.0, BgMode::Flood, None);
        let b = area([240, 240, 236], 6.0, BgMode::Flood, Some([0.5, 0.5]));
        let c = area([200, 60, 40], 4.0, BgMode::Global, None);
        let ma = area_mask(&img, &a);
        let mb = area_mask(&img, &b);
        let mc = area_mask(&img, &c);
        assert!(ma.count() > 0 && mb.count() > 0 && mc.count() > 0);
        let mut both = RemoveBg::one(a);
        both.push(b);
        both.push(c);
        let mut out = img.clone();
        clear_hard(&mut out, both.areas());
        for (i, p) in out.pixels().enumerate() {
            let want = ma.get(i) || mb.get(i) || mc.get(i);
            let src = img.as_raw()[i * 4 + 3];
            assert_eq!(p.0[3], if want { 0 } else { src }, "pixel {i}");
        }
        // The region clears only alpha.
        for (p, q) in out.pixels().zip(img.pixels()) {
            assert_eq!(p.0[..3], q.0[..3]);
        }
        // With the edge refined, order still doesn't matter.
        let (mut fwd, mut rev) = (img.clone(), img.clone());
        remove_bg(&mut fwd, &both);
        remove_bg(&mut rev, &RemoveBg::from_areas(&[c, b, a]).unwrap());
        assert_eq!(rev.as_raw(), fwd.as_raw());
    }

    #[test]
    fn each_areas_tolerance_and_mode_are_its_own() {
        // Two separate white squares on gray: a flood from each clears only
        // its own square; widening one area's tolerance or making it Global
        // never changes what the other clears.
        let img = RgbaImage::from_fn(60, 30, |x, y| {
            let inner = (5..25).contains(&y);
            if inner && (5..25).contains(&x) {
                Rgba([250, 250, 250, 255])
            } else if inner && (35..55).contains(&x) {
                Rgba([230, 230, 230, 255])
            } else {
                Rgba([120, 120, 120, 255])
            }
        });
        let left = area([250, 250, 250], 1.0, BgMode::Flood, Some([0.25, 0.5]));
        let right = area([230, 230, 230], 1.0, BgMode::Flood, Some([0.75, 0.5]));
        let both = RemoveBg::from_areas(&[left, right]).unwrap();
        let mut out = img.clone();
        remove_bg(&mut out, &both);
        assert_eq!(out.get_pixel(10, 10).0[3], 0);
        assert_eq!(out.get_pixel(40, 10).0[3], 0);
        assert_eq!(out.get_pixel(2, 2).0[3], 255, "gray kept");
        let left_only = alpha_of(&img, &[left]);
        // The right area Global at a tolerance that reaches the left square:
        // the left area's region is unchanged, the right one now spans both.
        let wide = area([230, 230, 230], 10.0, BgMode::Global, Some([0.75, 0.5]));
        let mut e = both;
        *e.get_mut(1).unwrap() = wide;
        assert_eq!(e.get(0), Some(&left));
        let m_left = area_mask(&img, e.get(0).unwrap());
        assert_eq!(
            (0..img.len() / 4).filter(|&i| m_left.get(i)).count(),
            left_only.iter().filter(|&&a| a == 0).count()
        );
        let m_wide = area_mask(&img, &wide);
        assert!(m_wide.at(10, 10) && m_wide.at(40, 10) && !m_wide.at(2, 2));
        // Changing the left tolerance to 0 keeps the (exact) left square.
        let mut tight = e;
        tight.get_mut(0).unwrap().tolerance = 0.0;
        let m = area_mask(&img, tight.get(0).unwrap());
        assert!(m.at(10, 10) && !m.at(40, 10));
    }

    fn alpha_of(img: &RgbaImage, areas: &[BgArea]) -> Vec<u8> {
        let mut out = img.clone();
        remove_bg(&mut out, &RemoveBg::from_areas(areas).unwrap());
        alpha(&out)
    }

    #[test]
    fn removing_an_area_takes_only_its_region_back() {
        let img = art(80, 60, 11);
        let a = area([235, 236, 240], 8.0, BgMode::Flood, None);
        let b = area([200, 60, 40], 6.0, BgMode::Global, None);
        let two = RemoveBg::from_areas(&[a, b]).unwrap();
        assert_eq!(two.without(1), Some(RemoveBg::one(a)));
        assert_eq!(two.without(0), Some(RemoveBg::one(b)));
        assert_eq!(
            RemoveBg::one(a).without(0),
            None,
            "the last area: no removal"
        );
        assert_eq!(
            alpha_of(&img, two.without(1).unwrap().areas()),
            alpha_of(&img, &[a])
        );
    }

    #[test]
    fn areas_are_capped() {
        let mut r = RemoveBg::default();
        for _ in 1..crate::edit::MAX_BG_AREAS {
            assert!(r.push(BgArea::default()).is_some());
        }
        assert!(r.is_full());
        assert_eq!(r.push(BgArea::default()), None);
        assert_eq!(r.len(), crate::edit::MAX_BG_AREAS);
    }

    #[test]
    fn each_areas_mask_is_cached_until_its_settings_change() {
        let img = art(90, 70, 23);
        let a = area([235, 236, 240], 9.0, BgMode::Flood, None);
        let b = area([240, 240, 236], 5.0, BgMode::Flood, Some([0.5, 0.5]));
        let first = masks(&img, &[a, b]);
        let again = masks(&img, &[a, b]);
        assert!(Arc::ptr_eq(&first[0], &again[0]) && Arc::ptr_eq(&first[1], &again[1]));
        // b's tolerance changes: a's mask is reused, b's is new.
        let b2 = BgArea {
            tolerance: 7.0,
            ..b
        };
        let next = masks(&img, &[a, b2]);
        assert!(Arc::ptr_eq(&first[0], &next[0]));
        assert!(!Arc::ptr_eq(&first[1], &next[1]));
        assert_eq!(*next[1], area_mask(&img, &b2));
        // A Global area's point doesn't matter.
        let g = area([200, 60, 40], 5.0, BgMode::Global, Some([0.1, 0.1]));
        let g2 = BgArea {
            seed: Some([0.9, 0.9]),
            ..g
        };
        assert!(Arc::ptr_eq(&masks(&img, &[g])[0], &masks(&img, &[g2])[0]));
        // Other pixels: not the cached mask.
        let mut other = img.clone();
        other.get_pixel_mut(0, 0).0[0] ^= 1;
        assert!(!Arc::ptr_eq(&masks(&other, &[a])[0], &first[0]));
    }

    /// Smooth studio-like art: a gentle vertical gradient (the sweep), a
    /// soft gray shadow and a warm disc (the subject). Every mask edge is a
    /// shape's edge or a steep part of the shadow: where a threshold lies
    /// on a slow gradient, resampling by one gray level moves it far, which
    /// is the tolerance's nature, not a mask error.
    fn studio(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_fn(w, h, |x, y| {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            let (dx, dy) = (u - 0.5, (v - 0.45) * h as f32 / w as f32);
            if dx * dx + dy * dy < 0.06 {
                return Rgba([200, 150, 80, 255]);
            }
            let (sx, sy) = ((u - 0.5) / 0.35, (v - 0.8) / 0.06);
            let shadow = (1.0 - (sx * sx + sy * sy)).clamp(0.0, 1.0) * 60.0;
            let g = (245.0 - v * 8.0 - shadow) as u8;
            Rgba([g, g, g.saturating_sub(3), 255])
        })
    }

    /// Full-resolution mask pixels at least `r` px from its edge.
    fn interior(m: &Mask, x: u32, y: u32, r: i64) -> bool {
        let v = m.at(x, y);
        (-r..=r).all(|dy| {
            (-r..=r).all(|dx| {
                let (xx, yy) = (x as i64 + dx, y as i64 + dy);
                xx < 0
                    || yy < 0
                    || xx >= m.w as i64
                    || yy >= m.h as i64
                    || m.at(xx as u32, yy as u32) == v
            })
        })
    }

    #[test]
    fn a_proxy_mask_and_the_full_resolution_mask_agree() {
        // The canvas shows the edit stack on a display proxy and the print
        // runs it at full resolution: their masks must be the same shape
        // (only edge pixels may differ, no blocks or steps).
        let full = studio(800, 1000);
        let proxy = image::imageops::resize(&full, 400, 500, image::imageops::FilterType::Triangle);
        let areas = [
            area([243, 243, 240], 5.0, BgMode::Flood, Some([0.05, 0.05])),
            area([178, 178, 175], 3.0, BgMode::Flood, Some([0.5, 0.8])),
            area([205, 205, 202], 3.0, BgMode::Global, None),
        ];
        let mf = union(&full, &areas);
        let mp = union(&proxy, &areas);
        assert_eq!(
            (mp.w, mp.h),
            (400, 500),
            "the proxy's mask is the proxy's size"
        );
        let mut off = 0usize;
        for y in 0..full.height() {
            for x in 0..full.width() {
                let p = mp.at(x * 400 / 800, y * 500 / 1000);
                if p != mf.at(x, y) {
                    off += 1;
                    assert!(
                        !interior(&mf, x, y, 3),
                        "({x}, {y}): proxy {p}, full {}, away from any edge",
                        mf.at(x, y)
                    );
                }
            }
        }
        let n = (full.width() * full.height()) as usize;
        assert!(mf.count() > n / 2 && mf.count() < n);
        assert!(off * 100 < n, "{off} of {n} differ");
    }

    #[test]
    fn a_cached_mask_is_never_used_at_another_size() {
        // The same areas on the full image and on a proxy of it (also a
        // proxy whose pixels hash the same but whose size differs): every
        // mask is the size of the image it was asked for, and equal to a
        // fresh one.
        let full = studio(300, 360);
        let half = image::imageops::resize(&full, 150, 180, image::imageops::FilterType::Triangle);
        let a = [area(
            [243, 243, 240],
            3.0,
            BgMode::Flood,
            Some([0.05, 0.05]),
        )];
        let mf = masks(&full, &a);
        let mh = masks(&half, &a);
        assert!(!Arc::ptr_eq(&mf[0], &mh[0]));
        assert_eq!((mf[0].w, mf[0].h), (300, 360));
        assert_eq!((mh[0].w, mh[0].h), (150, 180));
        assert_eq!(*mh[0], area_mask(&half, &a[0]));
        assert_eq!(*masks(&full, &a)[0], area_mask(&full, &a[0]));
        // Same bytes, other shape (a transposed buffer): not the same entry.
        let flat = RgbaImage::from_raw(360, 300, full.as_raw().clone()).unwrap();
        let mt = masks(&flat, &a);
        assert_eq!((mt[0].w, mt[0].h), (360, 300));
        assert_eq!(*mt[0], area_mask(&flat, &a[0]));
    }

    /// An anti-aliased logo on a flat background: the edge pixels blended
    /// with the background are decided by their share of art (under half:
    /// cleared), the kept ones lose the background's tint, and every pixel
    /// stays fully opaque or fully clear (no ghost pixels).
    #[test]
    fn a_cutout_edge_follows_the_blend_without_a_tinted_rim() {
        let (bg, fg) = ([225.0f32, 228.0, 232.0], [200.0f32, 30.0, 40.0]);
        // A disc of radius 30, 4×4 supersampled.
        let cover = |x: u32, y: u32| {
            let mut c = 0.0;
            for sy in 0..4 {
                for sx in 0..4 {
                    let (px, py) = (
                        x as f32 + (sx as f32 + 0.5) / 4.0,
                        y as f32 + (sy as f32 + 0.5) / 4.0,
                    );
                    if ((px - 40.0).powi(2) + (py - 40.0).powi(2)).sqrt() < 30.0 {
                        c += 1.0 / 16.0;
                    }
                }
            }
            c
        };
        let img = RgbaImage::from_fn(80, 80, |x, y| {
            let c = cover(x, y);
            let m = |i: usize| (fg[i] * c + bg[i] * (1.0 - c)).round() as u8;
            image::Rgba([m(0), m(1), m(2), 255])
        });
        let mut out = img.clone();
        remove_bg(
            &mut out,
            &RemoveBg::one(area([225, 228, 232], 12.0, BgMode::Flood, None)),
        );
        assert_eq!(crate::edit::semi_transparent(&out), 0, "no ghost pixels");
        let (mut kept_area, mut want_area) = (0.0f32, 0.0f32);
        for y in 0..80 {
            for x in 0..80 {
                let p = out.get_pixel(x, y).0;
                want_area += cover(x, y);
                if p[3] == 255 {
                    kept_area += 1.0;
                    // No pink rim: every kept pixel has the art's color.
                    let d = (0..3)
                        .map(|i| (p[i] as f32 - fg[i]).abs())
                        .fold(0.0, f32::max);
                    assert!(d <= 12.0, "({x}, {y}) {p:?}");
                } else {
                    assert!(cover(x, y) <= 0.55, "({x}, {y}) cleared at {}", cover(x, y));
                }
            }
        }
        // The cutout's area is the disc's (within half a pixel all round).
        assert!(
            (kept_area - want_area).abs() < 2.0 * std::f32::consts::PI * 30.0 * 0.5,
            "{kept_area} vs {want_area}"
        );
    }

    /// A pixel just over half art on a red/pink edge over gray, with and
    /// without a dark outline nearby: the de-tinting used to overshoot the
    /// art's color or blend toward the outline (redder specks). The kept
    /// color stays between the pixel and the pink, channel by channel.
    #[test]
    fn de_tinting_never_goes_past_the_art_color() {
        let bg = [225u8, 228, 232];
        let art = [230u8, 20, 120];
        // Art on the left, background on the right, one edge column whose
        // pixels are a 55 % blend with noise toward the art.
        let img = RgbaImage::from_fn(24, 12, |x, y| {
            let c = match x {
                // A dark outline inside the art, within reach of the edge.
                9 | 10 if y < 6 => [14, 0, 4],
                0..=11 => art,
                12 => {
                    let m = |i: usize, n: f32| {
                        (art[i] as f32 * 0.55 + bg[i] as f32 * 0.45 + n).round() as u8
                    };
                    let n = if y % 2 == 0 { -6.0 } else { 6.0 };
                    [m(0, n), m(1, -n), m(2, n)]
                }
                _ => bg,
            };
            image::Rgba([c[0], c[1], c[2], 255])
        });
        let mut out = img.clone();
        remove_bg(
            &mut out,
            &RemoveBg::one(area(bg, 12.0, BgMode::Flood, None)),
        );
        for y in 0..12 {
            let (p, q) = (img.get_pixel(12, y).0, out.get_pixel(12, y).0);
            assert_eq!(q[3], 255, "row {y}: more art than background, kept");
            for i in 0..3 {
                let (lo, hi) = (p[i].min(art[i]), p[i].max(art[i]));
                assert!(
                    (lo..=hi).contains(&q[i]),
                    "row {y} channel {i}: {} not in {lo}..={hi}",
                    q[i]
                );
            }
        }
    }
}
