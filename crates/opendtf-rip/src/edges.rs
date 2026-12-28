//! Smooth outlines at print resolution.
//!
//! Knockout and background removal leave each pixel fully kept or fully
//! cleared at the design's own resolution. Scaled up to the device grid and
//! cut at the low print threshold, every source pixel's square survives:
//! stair-steps of 2–14 device pixels. Here the alpha of the pixels on an
//! outline (the border between a large kept area and a large cleared one) is
//! smoothed a little before scaling, and the device grid cuts those pixels
//! at [`EDGE_CUT`]: the result is still fully inked or fully clear (no soft
//! fringe for DTF), the contour is smooth, and a straight edge lands where
//! the old raster put it, so a choke keeps its effect.
//!
//! Fine patterns are left alone: an outline is the border between a kept
//! area and a cleared one that are both at least [`LARGE`] pixels
//! (connected), so halftone dots and the gaps between them print exactly as
//! before. Art with no clear pixel next to an opaque one (a photo, a design
//! on its own background) is untouched, and so is any scaling down (a pixel
//! is then smaller than the output's, with no stairs to see).

use std::sync::{Arc, Mutex};

use image::RgbaImage;

/// Opaque enough to count as kept.
const SOLID: u8 = 250;
/// Clear enough to count as cleared.
const CLEAR: u8 = 5;
/// Pixels in a connected kept (8-connected) or cleared (4-connected) area
/// for its border to be an outline. Halftone dots and the gaps between them
/// are smaller (a 50 % dot at 25 lpi from 600 px/in is about 230 px); with
/// the two connectivities, dots and gaps can't both join up.
pub const LARGE: u32 = 256;
/// Half the window an outline is judged in, and how many border pixels of
/// small areas (dots, gaps) it may hold: a halftone packs many (a 50 % dot
/// at 24 px cells has a perimeter of about 50), lettering a counter or two.
const WINDOW: usize = 12;
const MAX_SMALL_IN_WINDOW: u32 = 32;
/// Outline pixels: within this many pixels of the border.
const BAND: usize = 2;
/// Device alpha at or below this is dropped on outline pixels. With the
/// smoothing below, a straight edge lands where bilinear scaling cut at the
/// print threshold (8) puts it: about half a source pixel outside the
/// pixel border.
pub const EDGE_CUT: u8 = 68;
/// Art finer than this (pixels per inch) isn't smoothed: on the 720 dpi
/// grid its pixels are under two device pixels wide, with no stairs to see.
/// Above it, knockout screens can have cells over 17 px, too close in size
/// to lettering to tell apart.
pub const MAX_PPI: f32 = 360.0;

/// Whether art printed at `ppi` gets smooth outlines.
pub fn smooths_at(ppi: f32) -> bool {
    ppi <= MAX_PPI
}

/// Whether scaling `sw × sh` to `nw × nh` smooths outlines, for scaling
/// without a print size (exports): only when enlarging.
pub fn applies(sw: u32, sh: u32, nw: u32, nh: u32) -> bool {
    nw > sw || nh > sh
}

/// Gaussian σ 0.8 px, five taps.
const KERNEL: [f32; 5] = [0.022, 0.229, 0.498, 0.229, 0.022];

/// The design prepared for scaling: smoothed outline alpha (and edge colors
/// carried into the newly reached cleared pixels), plus a mask of the
/// pixels changed (255 = on an outline).
#[derive(Clone)]
pub struct Prepared {
    pub rgba: Arc<Vec<u8>>,
    pub zone: Arc<Vec<u8>>,
}

/// The last few results, by image fingerprint: the preview and the print
/// RIP the same design again and again.
static CACHE: Mutex<Vec<(u64, Option<Prepared>)>> = Mutex::new(Vec::new());
const CACHED: usize = 2;

/// [`prepare`], remembered for the last few images.
pub fn prepare_cached(img: &RgbaImage) -> Option<Prepared> {
    let key = crate::bgmask::fingerprint(img) ^ ((img.width() as u64) << 32 | img.height() as u64);
    if let Some((_, p)) = CACHE.lock().ok()?.iter().find(|(k, _)| *k == key) {
        return p.clone();
    }
    let p = prepare(img);
    if let Ok(mut c) = CACHE.lock() {
        c.retain(|(k, _)| *k != key);
        c.insert(0, (key, p.clone()));
        c.truncate(CACHED);
    }
    p
}

/// Erode (`grow` false) or dilate (`grow` true) a mask by `r` pixels with a
/// square, separably. Outside the image counts as set when eroding (areas
/// running off the edge stay large) and unset when dilating.
fn morph(m: &[bool], w: usize, h: usize, r: usize, grow: bool) -> Vec<bool> {
    let n = 2 * r + 1;
    let pass = |src: &[bool], len: usize, lines: usize, at: &dyn Fn(usize, usize) -> usize| {
        let mut out = vec![false; src.len()];
        for l in 0..lines {
            // Sliding count of set pixels in [i - r, i + r].
            let get = |i: isize| -> usize {
                if i < 0 || i >= len as isize {
                    usize::from(!grow)
                } else {
                    usize::from(src[at(l, i as usize)])
                }
            };
            let mut c: usize = (-(r as isize)..=r as isize).map(get).sum();
            for i in 0..len {
                out[at(l, i)] = if grow { c > 0 } else { c == n };
                c = c + get(i as isize + r as isize + 1) - get(i as isize - r as isize);
            }
        }
        out
    };
    let a = pass(m, w, h, &|y, x| y * w + x);
    pass(&a, h, w, &|x, y| y * w + x)
}

/// Set pixels in the `(2r+1)²` window around each pixel.
fn window_counts(m: &[bool], w: usize, h: usize, r: usize) -> Vec<u32> {
    let mut rows = vec![0u32; w * h];
    for y in 0..h {
        let line = &m[y * w..(y + 1) * w];
        let mut c: u32 = line[..r.min(w)].iter().map(|b| *b as u32).sum();
        for x in 0..w {
            if x + r < w {
                c += line[x + r] as u32;
            }
            rows[y * w + x] = c;
            if x >= r {
                c -= line[x - r] as u32;
            }
        }
    }
    let mut out = vec![0u32; w * h];
    for x in 0..w {
        let mut c: u32 = (0..r.min(h)).map(|y| rows[y * w + x]).sum();
        for y in 0..h {
            if y + r < h {
                c += rows[(y + r) * w + x];
            }
            out[y * w + x] = c;
            if y >= r {
                c -= rows[(y - r) * w + x];
            }
        }
    }
    out
}

/// Size of the connected area each pixel is in: kept pixels (alpha ≥ 128)
/// 8-connected, cleared ones 4-connected.
fn area_sizes(kept: &[bool], w: usize, h: usize) -> Vec<u32> {
    const NONE: u32 = u32::MAX;
    let mut label = vec![NONE; w * h];
    let mut sizes: Vec<u32> = Vec::new();
    let mut stack = Vec::new();
    for start in 0..w * h {
        if label[start] != NONE {
            continue;
        }
        let id = sizes.len() as u32;
        let k = kept[start];
        let mut n = 0u32;
        label[start] = id;
        stack.push(start);
        while let Some(i) = stack.pop() {
            n += 1;
            let (x, y) = ((i % w) as isize, (i / w) as isize);
            for (dx, dy) in [
                (-1, 0),
                (1, 0),
                (0, -1),
                (0, 1),
                (-1, -1),
                (1, -1),
                (-1, 1),
                (1, 1),
            ] {
                if !k && dx != 0 && dy != 0 {
                    continue;
                }
                let (nx, ny) = (x + dx, y + dy);
                if nx < 0 || ny < 0 || nx >= w as isize || ny >= h as isize {
                    continue;
                }
                let j = ny as usize * w + nx as usize;
                if label[j] == NONE && kept[j] == k {
                    label[j] = id;
                    stack.push(j);
                }
            }
        }
        sizes.push(n);
    }
    label.into_iter().map(|l| sizes[l as usize]).collect()
}

/// `img` with smooth outlines, or `None` when it has none (left as is).
pub fn prepare(img: &RgbaImage) -> Option<Prepared> {
    let (w, h) = (img.width() as usize, img.height() as usize);
    if w < 2 || h < 2 {
        return None;
    }
    let px = img.as_raw().as_chunks::<4>().0;
    let solid = |i: usize| px[i][3] >= SOLID;
    let clear = |i: usize| px[i][3] <= CLEAR;
    // Cheap exit: no clear pixel beside a solid one anywhere.
    let touches = (0..h).any(|y| {
        (0..w).any(|x| {
            let i = y * w + x;
            clear(i)
                && ((x + 1 < w && solid(i + 1))
                    || (y + 1 < h && solid(i + w))
                    || (x > 0 && solid(i - 1))
                    || (y > 0 && solid(i - w)))
        })
    });
    if !touches {
        return None;
    }
    let kept: Vec<bool> = px.iter().map(|p| p[3] >= 128).collect();
    let size = area_sizes(&kept, w, h);
    // The border: a kept pixel of a large area beside a cleared pixel of a
    // large area (either one marks it).
    let mut border = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if size[i] < LARGE {
                continue;
            }
            for j in [(x + 1 < w).then(|| i + 1), (y + 1 < h).then(|| i + w)]
                .into_iter()
                .flatten()
            {
                if kept[j] != kept[i] && size[j] >= LARGE {
                    border[i] = true;
                    border[j] = true;
                }
            }
        }
    }
    // Border pixels of small areas per window: none near an outline, many
    // in a halftone (even where its dots and its gaps both join up).
    let small_border: Vec<bool> = (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            size[i] < LARGE
                && ((x + 1 < w && kept[i + 1] != kept[i])
                    || (y + 1 < h && kept[i + w] != kept[i])
                    || (x > 0 && kept[i - 1] != kept[i])
                    || (y > 0 && kept[i - w] != kept[i]))
        })
        .collect();
    let dense = window_counts(&small_border, w, h, WINDOW);
    let full = ((2 * WINDOW + 1) * (2 * WINDOW + 1)) as u32;
    let span = |c: usize, n: usize| ((c + WINDOW).min(n - 1) - c.saturating_sub(WINDOW) + 1) as u32;
    for (i, (b, n)) in border.iter_mut().zip(&dense).enumerate() {
        // Windows cut off by the image's edge count in proportion.
        let area = span(i % w, w) * span(i / w, h);
        if *n * full > MAX_SMALL_IN_WINDOW * area {
            *b = false;
        }
    }
    // Both sides at least 3 px thick where they meet: the threads a
    // halftone's webs make where they join are thinner.
    let thick = |m: &[bool]| {
        let o = morph(&morph(m, w, h, 1, false), w, h, 1, true);
        morph(&o, w, h, 1, true)
    };
    let cleared: Vec<bool> = kept.iter().map(|k| !k).collect();
    let (tk, tc) = (thick(&kept), thick(&cleared));
    for (i, b) in border.iter_mut().enumerate() {
        if !(tk[i] && tc[i]) {
            *b = false;
        }
    }
    let zone = morph(&border, w, h, BAND, true);
    if !zone.iter().any(|z| *z) {
        return None;
    }
    let alpha: Vec<f32> = px.iter().map(|p| p[3] as f32).collect();
    // Separable Gaussian of alpha, rows then columns (edge pixels repeat).
    let mut tmp = alpha.clone();
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if !(y.saturating_sub(BAND)..(y + BAND + 1).min(h)).any(|yy| zone[yy * w + x]) {
                continue;
            }
            tmp[i] = KERNEL
                .iter()
                .enumerate()
                .map(|(k, f)| f * alpha[y * w + (x + k).saturating_sub(2).min(w - 1)])
                .sum();
        }
    }
    let mut rgba = img.as_raw().clone();
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if zone[i] {
                let a: f32 = KERNEL
                    .iter()
                    .enumerate()
                    .map(|(k, f)| f * tmp[(y + k).saturating_sub(2).min(h - 1) * w + x])
                    .sum();
                rgba[i * 4 + 3] = a.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    // Cleared pixels the smoothing reached take the color of the kept
    // pixels beside them (their own may be the removed background), two
    // rounds for the band's width.
    let mut done: Vec<bool> = px.iter().map(|p| p[3] >= 128).collect();
    for _ in 0..BAND {
        let (src, was) = (rgba.clone(), done.clone());
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                if !zone[i] || was[i] {
                    continue;
                }
                let (mut s, mut n) = ([0u32; 3], 0u32);
                for (dx, dy) in [
                    (-1, -1),
                    (0, -1),
                    (1, -1),
                    (-1, 0),
                    (1, 0),
                    (-1, 1),
                    (0, 1),
                    (1, 1),
                ] {
                    let (nx, ny) = (x as isize + dx, y as isize + dy);
                    if nx < 0 || ny < 0 || nx >= w as isize || ny >= h as isize {
                        continue;
                    }
                    let j = ny as usize * w + nx as usize;
                    if was[j] {
                        for c in 0..3 {
                            s[c] += src[j * 4 + c] as u32;
                        }
                        n += 1;
                    }
                }
                if let Some(nz) = std::num::NonZeroU32::new(n) {
                    for c in 0..3 {
                        rgba[i * 4 + c] = ((s[c] + n / 2) / nz) as u8;
                    }
                    done[i] = true;
                }
            }
        }
    }
    // The mask of changed pixels, grown by one so every device pixel that
    // samples one is cut at the edge level.
    let zone = morph(&zone, w, h, 1, true);
    Some(Prepared {
        rgba: Arc::new(rgba),
        zone: Arc::new(zone.iter().map(|z| if *z { 255 } else { 0 }).collect()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job::ArtworkStage;
    use crate::knockout::{self, Knockout, Screen};
    use image::Rgba;

    /// Inked device pixels of `img` scaled to `nw × nh` (print threshold 8).
    fn ink(img: &RgbaImage, nw: u32, nh: u32, smooth: bool) -> Vec<bool> {
        let st = ArtworkStage::with_edges(img, nw, nh, false, 8, smooth);
        let mut out = vec![0u8; nw as usize * nh as usize * 4];
        st.rows(0, &mut out);
        out.as_chunks::<4>().0.iter().map(|p| p[3] != 0).collect()
    }

    /// Kept left of `edge(y)` (source pixels), cleared right of it.
    fn cut(w: u32, h: u32, edge: impl Fn(u32) -> u32) -> RgbaImage {
        RgbaImage::from_fn(w, h, |x, y| {
            Rgba([200, 40, 30, if x < edge(y) { 255 } else { 0 }])
        })
    }

    /// First uninked column of each device row.
    fn right_edges(m: &[bool], nw: usize) -> Vec<usize> {
        m.chunks(nw)
            .map(|r| r.iter().position(|o| !o).unwrap_or(nw))
            .collect()
    }

    /// A straight edge lands on the same device column as before at the
    /// device scales of 300, 150 and 100 px/in (so a choke keeps its
    /// effect: n source pixels move it exactly as before).
    #[test]
    fn a_straight_edge_stays_where_the_old_raster_put_it() {
        for ppi in [300u32, 150, 100] {
            for choke in [0u32, 2] {
                let img = cut(60, 40, |_| 30 - choke);
                let (nw, nh) = (60 * 720 / ppi, 40 * 1440 / ppi);
                let old = right_edges(&ink(&img, nw, nh, false), nw as usize);
                let new = right_edges(&ink(&img, nw, nh, true), nw as usize);
                // Rows away from the top and bottom edges of the image.
                let mid = &(nh as usize / 4)..&(nh as usize * 3 / 4);
                for y in *mid.start..*mid.end {
                    let d = new[y] as i64 - old[y] as i64;
                    assert!(
                        d.abs() <= 1,
                        "{ppi} ppi, choke {choke}, row {y}: {} vs {}",
                        new[y],
                        old[y]
                    );
                }
            }
        }
    }

    /// A slanted edge: the old raster steps a whole source pixel at a
    /// time; smoothed, consecutive rows move at most a couple of device
    /// pixels, and the average position is unchanged.
    #[test]
    fn a_slanted_edge_has_no_stairs() {
        let ppi = 100u32;
        // One pixel across every three rows.
        let img = cut(80, 90, |y| 20 + y / 3);
        let (nw, nh) = (80 * 720 / ppi, 90 * 1440 / ppi);
        let old = right_edges(&ink(&img, nw, nh, false), nw as usize);
        let new = right_edges(&ink(&img, nw, nh, true), nw as usize);
        let rows = nh as usize / 4..nh as usize * 3 / 4;
        let jump = |e: &[usize]| {
            rows.clone()
                .map(|y| (e[y + 1] as i64 - e[y] as i64).abs())
                .max()
                .unwrap()
        };
        assert!(
            jump(&new) * 2 <= jump(&old),
            "steps {} → {}",
            jump(&old),
            jump(&new)
        );
        let mean = |e: &[usize]| rows.clone().map(|y| e[y] as f64).sum::<f64>() / rows.len() as f64;
        assert!(
            (mean(&new) - mean(&old)).abs() < 1.5,
            "{} vs {}",
            mean(&new),
            mean(&old)
        );
    }

    /// A knockout screened with small cells keeps every dot: away from the
    /// design's outline the device raster is byte-identical to before, for
    /// cells of 2.7 to 12 px (and art over [`MAX_PPI`], cells up to 24 px,
    /// isn't smoothed at all).
    #[test]
    fn knockout_halftone_dots_are_not_touched() {
        for (ppi, lpi) in [
            (150.0f32, 55.0f32),
            (300.0, 45.0),
            (300.0, 25.0),
            (600.0, 35.0),
            (600.0, 25.0),
        ] {
            // A gradient to black (the fade) beside a solid block, on black.
            let (w, h) = (240u32, 120u32);
            let src = RgbaImage::from_fn(w, h, |x, y| {
                let v = if x < 60 && (30..90).contains(&y) {
                    255
                } else if x >= 60 {
                    ((x - 60) * 255 / (w - 60)) as u8
                } else {
                    0
                };
                Rgba([v, v / 2, v / 3, 255])
            });
            let mut img = src.clone();
            let mut k = Knockout::for_garment(knockout::BLACK, ppi);
            k.screen = Screen::Halftone {
                pattern: crate::art_halftone::Pattern::Dots,
                lpi,
                angle_deg: 22.5,
            };
            knockout::apply(&mut img, &k);
            let (nw, nh) = (w * 3, h * 6);
            let old = ink(&img, nw, nh, false);
            let new = ink(&img, nw, nh, smooths_at(ppi));
            // Device pixels more than 3 source pixels from the solid block.
            let mut checked = 0;
            for y in 0..nh as usize {
                for x in 0..nw as usize {
                    let (sx, sy) = (x as f32 / 3.0, y as f32 / 6.0);
                    let near = sx < 64.0 && (26.0..94.0).contains(&sy);
                    if !near {
                        checked += 1;
                        assert_eq!(
                            new[y * nw as usize + x],
                            old[y * nw as usize + x],
                            "{ppi} ppi {lpi} lpi at ({x}, {y})"
                        );
                    }
                }
            }
            assert!(checked > 100_000);
        }
    }

    /// Lettering is an outline: rings like an "o" 2 mm high at 300 px/in
    /// (strokes 6 px), 4 px apart, are smoothed along their outer edge.
    /// (Counters under [`LARGE`] pixels keep the old edge, like dots.)
    #[test]
    fn small_lettering_is_smoothed() {
        let img = RgbaImage::from_fn(200, 60, |x, y| {
            let cx = (x / 26) as f32 * 26.0 + 13.0;
            let r = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - 30.0).powi(2)).sqrt();
            Rgba([20, 20, 20, if (5.0..11.0).contains(&r) { 255 } else { 0 }])
        });
        let p = prepare(&img).expect("outlines");
        let edge = (0..200 * 60)
            .filter(|&i| {
                let (x, y) = (i % 200, i / 200);
                let cx = (x / 26) as f32 * 26.0 + 13.0;
                let r = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - 30.0).powi(2)).sqrt();
                r > 8.0
                    && img.get_pixel(x as u32, y as u32).0[3] == 255
                    && [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)]
                        .iter()
                        .any(|(dx, dy)| {
                            let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                            (0..200).contains(&nx)
                                && (0..60).contains(&ny)
                                && img.get_pixel(nx as u32, ny as u32).0[3] == 0
                        })
            })
            .collect::<Vec<_>>();
        let smoothed = edge.iter().filter(|&&i| p.zone[i] > 0).count();
        assert!(
            smoothed * 100 >= edge.len() * 85,
            "{smoothed} of {}",
            edge.len()
        );
    }

    /// Clean art stays clean: the smoothing works on the device grid only,
    /// the design itself keeps fully opaque or fully clear pixels (no ghost
    /// pixels), and opaque art without clear pixels isn't touched.
    #[test]
    fn clean_art_stays_clean_and_photos_are_untouched() {
        let img = cut(60, 40, |y| 20 + y / 3);
        let before = img.clone();
        let _ = ink(&img, 400, 600, true);
        assert_eq!(img, before);
        assert_eq!(crate::edit::semi_transparent(&img), 0);
        let photo = RgbaImage::from_fn(60, 40, |x, y| Rgba([x as u8 * 4, y as u8 * 6, 90, 255]));
        assert!(prepare(&photo).is_none());
        // Scaling down never smooths.
        assert!(!applies(600, 400, 300, 200));
    }
}
