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
    assert!(weights.len() >= 2, "need at least 2 levels");
    assert!(weights.len() <= 256, "at most 256 levels");
    assert!(weights[0] == 0.0, "level 0 must be no ink");
    assert!(
        weights.windows(2).all(|w| w[0] < w[1]),
        "weights must ascend"
    );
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
            // Nearest level by ink weight; ties go to the larger level, like
            // `round()` did (keeps the even-level output bit-identical).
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

    #[test]
    fn multilevel_stays_in_range() {
        let ht = floyd_steinberg(&flat(200), 4);
        assert!(ht.data.iter().all(|&v| v < 4));
    }
}
