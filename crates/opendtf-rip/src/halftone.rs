//! Error-diffusion halftoning.
//!
//! Output is one level index per pixel: 0 = no drop, `levels - 1` = the
//! largest drop. `levels = 2` gives classic binary output. `levels = 4` maps
//! onto a 2-bit variable-dot head (none/small/medium/large), if the board
//! supports it (open question, see SCOPE.md §7).

use crate::Plane;

/// Relative ink of none / small (≈ 5 pl) / large (≈ 7.5 pl) XP600 drops.
pub const SMALL_LARGE: [f32; 3] = [0.0, 2.0 / 3.0, 1.0];

/// Serpentine Floyd–Steinberg diffusion to `levels` evenly spaced levels.
pub fn floyd_steinberg(src: &Plane, levels: u8) -> Plane {
    assert!(levels >= 2, "need at least 2 levels");
    let weights: Vec<f32> = (0..levels)
        .map(|i| i as f32 / (levels - 1) as f32)
        .collect();
    diffuse(src, &weights)
}

/// Multi-level serpentine Floyd–Steinberg where level `i` deposits
/// `weights[i]` of a full (largest) drop. The input tone (0..=255) is the
/// wanted ink amount relative to the largest drop; each pixel takes the level
/// whose weight is nearest, and the ink difference diffuses on.
///
/// `weights` must start at 0.0 and ascend to at most 1.0. For the XP600's
/// small (≈ 5 pl) and large (≈ 7.5 pl) drops use [`SMALL_LARGE`].
pub fn diffuse(src: &Plane, weights: &[f32]) -> Plane {
    let mut out = Plane::new(src.width, src.height);
    let w = src.width;
    diffuse_rows(src, weights, &IDENTITY, |y, row| {
        out.data[y * w..(y + 1) * w].copy_from_slice(row)
    });
    out
}

/// The identity tone map for [`diffuse_rows`].
pub const IDENTITY: [u8; 256] = {
    let mut t = [0u8; 256];
    let mut i = 0;
    while i < 256 {
        t[i] = i as u8;
        i += 1;
    }
    t
};

/// [`diffuse`] streamed: the tone of each pixel is `map[src]`, and each
/// output row of level indices is handed to `row(y, levels)` in order, top
/// to bottom. Only two rows of error are kept, so memory doesn't grow with
/// the image; the arithmetic (and so every output level) is exactly
/// [`diffuse`]'s.
pub fn diffuse_rows(src: &Plane, weights: &[f32], map: &[u8; 256], row: impl FnMut(usize, &[u8])) {
    let w = src.width;
    let load = |y: usize, buf: &mut [f32]| {
        for (e, &v) in buf.iter_mut().zip(&src.data[y * w..(y + 1) * w]) {
            *e = map[v as usize] as f32;
        }
    };
    diffuse_with(w, src.height, weights, load, row);
}

/// [`diffuse_rows`] from any source: `load(y, tones)` fills row `y`'s tones
/// (0.0..=255.0, `w` of them). It is called once per row, in order, a row
/// ahead of the output.
pub fn diffuse_with(
    w: usize,
    h: usize,
    weights: &[f32],
    mut load: impl FnMut(usize, &mut [f32]),
    mut row: impl FnMut(usize, &[u8]),
) {
    assert!(weights.len() >= 2, "need at least 2 levels");
    assert!(weights.len() <= 256, "at most 256 levels");
    assert!(weights[0] == 0.0, "level 0 must be no ink");
    assert!(
        weights.windows(2).all(|w| w[0] < w[1]),
        "weights must ascend"
    );
    let wt: Vec<f32> = weights.iter().map(|v| v * 255.0).collect();
    // The level search unrolled for the common level counts.
    let (load, row) = (&mut load, &mut row);
    match *wt.as_slice() {
        [a, b] => rows_with(w, h, load, row, [a, b]),
        [a, b, c] => rows_with(w, h, load, row, [a, b, c]),
        [a, b, c, d] => rows_with(w, h, load, row, [a, b, c, d]),
        _ => rows_with(w, h, load, row, wt.as_slice()),
    }
}

/// The diffusion loop of [`diffuse_rows`] for level weights `wt` (already
/// scaled to 0..=255).
#[inline(always)]
fn rows_with<W: AsRef<[f32]>>(
    w: usize,
    h: usize,
    load: &mut impl FnMut(usize, &mut [f32]),
    row: &mut impl FnMut(usize, &[u8]),
    wt: W,
) {
    let wt = wt.as_ref();
    if w == 0 {
        return;
    }
    let top = wt[wt.len() - 1];
    // Error rows with one guard cell each side (index x + 1): pushes past
    // the edges land in the guards, which are never read.
    let mut cur = vec![0f32; w + 2];
    let mut next = vec![0f32; w + 2];
    let mut levels = vec![0u8; w];
    if h > 0 {
        load(0, &mut cur[1..=w]);
    }
    // `f32::clamp(v, 0.0, top)`, branch-free.
    let clamp = |v: f32| {
        let v = std::hint::select_unpredictable(v < 0.0, 0.0, v);
        std::hint::select_unpredictable(v > top, top, v)
    };
    // Nearest level by ink weight; ties go to the larger level, like
    // `round()` did (keeps the even-level output bit-identical). Returns the
    // level and the ink error `old - wt[level]`. `|l - old|` is computed as
    // `|old - l|` (the same value: IEEE subtraction is exactly
    // antisymmetric), so the error comes with the distance, and `best` is
    // the chosen level's distance: the same comparisons as before, without
    // a dependent load.
    let quantize = |old: f32| {
        let mut level = 0;
        let mut e = old - wt[0];
        let mut best = e.abs();
        for (i, &l) in wt.iter().enumerate().skip(1) {
            let ei = old - l;
            let d = ei.abs();
            // Dithered output is noise: a branch would mispredict.
            let take = d <= best;
            level = std::hint::select_unpredictable(take, i, level);
            best = std::hint::select_unpredictable(take, d, best);
            e = std::hint::select_unpredictable(take, ei, e);
        }
        (level, e)
    };

    for y in 0..h {
        if y + 1 < h {
            load(y + 1, &mut next[1..=w]);
        } else {
            // The last row's pushes downwards go nowhere.
            next.fill(0.0);
        }
        // Serpentine: even rows left to right, odd rows right to left. The
        // error goes ahead (7/16) and to the three pixels below (3, 5, 1/16,
        // mirrored on odd rows). The pixel ahead gets its 7/16 last of all
        // its error, so it is carried in `ahead` rather than stored and
        // reloaded: the same sum, in the same order.
        let (cr, nx) = (&cur[..], &mut next[..]);
        if y % 2 == 0 {
            let mut ahead = cr[1];
            // The row below, in registers: `b0` (behind) and `b1` (under)
            // still take this pixel's error; `b0` is then final.
            let (mut b0, mut b1) = (nx[0], nx[1]);
            for (x, lv) in levels.iter_mut().enumerate() {
                let c = x + 1;
                let old = clamp(ahead);
                let (level, e) = quantize(old);
                *lv = level as u8;
                ahead = cr[c + 1] + e * (7.0 / 16.0);
                nx[c - 1] = b0 + e * (3.0 / 16.0);
                b0 = b1 + e * (5.0 / 16.0);
                b1 = nx[c + 1] + e * (1.0 / 16.0);
            }
            nx[w] = b0;
            nx[w + 1] = b1;
        } else {
            let mut ahead = cr[w];
            let (mut b0, mut b1) = (nx[w + 1], nx[w]);
            for (x, lv) in levels.iter_mut().enumerate().rev() {
                let c = x + 1;
                let old = clamp(ahead);
                let (level, e) = quantize(old);
                *lv = level as u8;
                ahead = cr[c - 1] + e * (7.0 / 16.0);
                nx[c + 1] = b0 + e * (3.0 / 16.0);
                b0 = b1 + e * (5.0 / 16.0);
                b1 = nx[c - 1] + e * (1.0 / 16.0);
            }
            nx[1] = b0;
            nx[0] = b1;
        }
        row(y, &levels);
        std::mem::swap(&mut cur, &mut next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(v: u8) -> Plane {
        Plane {
            width: 64,
            height: 64,
            data: vec![v; 64 * 64],
        }
    }

    #[test]
    fn extremes_are_exact() {
        assert!(floyd_steinberg(&flat(0), 2).data.iter().all(|&v| v == 0));
        assert!(floyd_steinberg(&flat(255), 2).data.iter().all(|&v| v == 1));
    }

    #[test]
    fn mid_gray_is_about_half_coverage() {
        let ht = floyd_steinberg(&flat(128), 2);
        let on = ht.data.iter().filter(|&&v| v == 1).count() as f32 / ht.data.len() as f32;
        assert!((on - 0.5).abs() < 0.02, "coverage {on}");
    }

    /// Mean ink (in large-drop units) of a weighted halftone.
    fn mean_ink(ht: &Plane, weights: &[f32]) -> f32 {
        ht.data.iter().map(|&v| weights[v as usize]).sum::<f32>() / ht.data.len() as f32
    }

    #[test]
    fn weighted_levels_preserve_ink() {
        for v in [0u8, 30, 90, 170, 204, 255] {
            let ht = diffuse(&flat(v), &SMALL_LARGE);
            let ink = mean_ink(&ht, &SMALL_LARGE);
            assert!((ink - v as f32 / 255.0).abs() < 0.01, "tone {v}: ink {ink}");
        }
    }

    #[test]
    fn weighted_solid_is_all_large_and_tint_all_small() {
        assert!(
            diffuse(&flat(255), &SMALL_LARGE)
                .data
                .iter()
                .all(|&v| v == 2)
        );
        // A light tint (≈ 20 % ink) uses small drops only.
        let ht = diffuse(&flat(51), &SMALL_LARGE);
        assert!(ht.data.contains(&1));
        assert!(!ht.data.contains(&2), "light tint has no large drops");
    }

    /// The full-plane error buffer implementation this module used before
    /// the two-row streaming one: the reference for byte-identity.
    fn reference(src: &Plane, weights: &[f32]) -> Plane {
        let (w, h) = (src.width, src.height);
        let wt: Vec<f32> = weights.iter().map(|v| v * 255.0).collect();
        let top = *wt.last().unwrap();
        let mut err: Vec<f32> = src.data.iter().map(|&v| v as f32).collect();
        let mut out = Plane::new(w, h);
        for y in 0..h {
            let ltr = y % 2 == 0;
            for i in 0..w {
                let x = if ltr { i } else { w - 1 - i };
                let idx = y * w + x;
                let old = err[idx].clamp(0.0, top);
                let mut level = 0;
                for (i, &l) in wt.iter().enumerate().skip(1) {
                    if (l - old).abs() <= (wt[level] - old).abs() {
                        level = i;
                    }
                }
                out.data[idx] = level as u8;
                let e = old - wt[level];
                let mut push = |dx: isize, dy: usize, f: f32| {
                    let dx = if ltr { dx } else { -dx };
                    let nx = x as isize + dx;
                    let ny = y + dy;
                    if nx >= 0 && (nx as usize) < w && ny < h {
                        err[ny * w + nx as usize] += e * f;
                    }
                };
                push(1, 0, 7.0 / 16.0);
                push(-1, 1, 3.0 / 16.0);
                push(0, 1, 5.0 / 16.0);
                push(1, 1, 1.0 / 16.0);
            }
        }
        out
    }

    #[test]
    fn streaming_matches_the_full_plane_reference() {
        let mut seed = 0x9e37_79b9u32;
        for (w, h) in [(1, 1), (1, 7), (7, 1), (2, 3), (37, 23), (300, 41)] {
            let data = (0..w * h)
                .map(|i| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    // Smooth ramps with noise, plus solid runs.
                    let ramp = (i % w * 255 / w.max(1)) as u32;
                    if i % 97 < 20 {
                        255
                    } else {
                        (ramp + (seed >> 28)).min(255) as u8
                    }
                })
                .collect();
            let p = Plane {
                width: w,
                height: h,
                data,
            };
            for weights in [
                &[0.0, 1.0][..],
                &SMALL_LARGE,
                &[0.0, 0.5, 1.0],
                &[0.0, 0.2, 0.7, 0.9],
                &[0.0, 0.1, 0.3, 0.6, 0.8, 1.0],
            ] {
                assert_eq!(
                    diffuse(&p, weights),
                    reference(&p, weights),
                    "{w}x{h} {weights:?}"
                );
            }
            // A tone map is the same as mapping the plane first.
            let map: [u8; 256] = std::array::from_fn(|v| (v as f32 * 0.8).round() as u8);
            let mapped = Plane {
                data: p.data.iter().map(|&v| map[v as usize]).collect(),
                ..p.clone()
            };
            let mut got = Plane::new(w, h);
            diffuse_rows(&p, &SMALL_LARGE, &map, |y, r| {
                got.data[y * w..(y + 1) * w].copy_from_slice(r)
            });
            assert_eq!(got, reference(&mapped, &SMALL_LARGE));
        }
    }

    #[test]
    fn multilevel_stays_in_range() {
        let ht = floyd_steinberg(&flat(200), 4);
        assert!(ht.data.iter().all(|&v| v < 4));
    }
}
