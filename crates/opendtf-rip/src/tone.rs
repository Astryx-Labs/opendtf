//! Tone curves and levels: the per-channel parts of the edit stack that
//! fold into the 256-entry tables of the point pass (see [`crate::edit`]).
//!
//! Both are small `Copy` values so an [`crate::edit::Edits`] stack stays
//! cheap to copy and compare (the app keeps several per item).

/// Most points a curve can hold, endpoints included.
pub const CURVE_MAX: usize = 16;

/// A tone curve through up to [`CURVE_MAX`] control points, interpolated
/// with a monotone cubic (Fritsch–Carlson): it never overshoots between
/// points, so a curve that only rises never inverts tones. Points are
/// normalized (0…1 in and out) and kept sorted by input with distinct inputs.
/// Left of the first point and right of the last the curve is flat.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Curve {
    n: u8,
    /// `pts[..n]` are used; the rest stay zero so equal curves compare equal.
    pts: [[f32; 2]; CURVE_MAX],
}

impl Default for Curve {
    fn default() -> Self {
        Self::from_points(&[[0.0, 0.0], [1.0, 1.0]])
    }
}

/// Inputs of neighboring points stay at least this far apart.
pub const CURVE_GAP: f32 = 0.01;

impl Curve {
    /// A curve through `pts` (sorted, clamped to 0…1, points closer than
    /// [`CURVE_GAP`] in input merged, at most [`CURVE_MAX`]). Fewer than two
    /// points give the identity.
    pub fn from_points(pts: &[[f32; 2]]) -> Self {
        let mut v: Vec<[f32; 2]> = pts
            .iter()
            .filter(|p| p[0].is_finite() && p[1].is_finite())
            .map(|p| [p[0].clamp(0.0, 1.0), p[1].clamp(0.0, 1.0)])
            .collect();
        v.sort_by(|a, b| a[0].total_cmp(&b[0]));
        v.dedup_by(|b, a| b[0] - a[0] < CURVE_GAP);
        v.truncate(CURVE_MAX);
        if v.len() < 2 {
            v = vec![[0.0, 0.0], [1.0, 1.0]];
        }
        let mut c = Curve {
            n: v.len() as u8,
            pts: [[0.0; 2]; CURVE_MAX],
        };
        c.pts[..v.len()].copy_from_slice(&v);
        c
    }

    pub fn points(&self) -> &[[f32; 2]] {
        &self.pts[..self.n as usize]
    }

    pub fn len(&self) -> usize {
        self.n as usize
    }

    pub fn is_empty(&self) -> bool {
        self.n == 0
    }

    /// The curve maps every input to itself.
    pub fn is_identity(&self) -> bool {
        let p = self.points();
        p[0][0] == 0.0 && p[p.len() - 1][0] == 1.0 && p.iter().all(|q| (q[0] - q[1]).abs() < 1e-6)
    }

    /// Add a point; returns its index, or `None` when the curve is full or
    /// a point already sits within [`CURVE_GAP`] of `x` (then that point's
    /// index is in the `Err`).
    pub fn insert(&mut self, x: f32, y: f32) -> Result<usize, Option<usize>> {
        let x = x.clamp(0.0, 1.0);
        let y = y.clamp(0.0, 1.0);
        if let Some(i) = self
            .points()
            .iter()
            .position(|p| (p[0] - x).abs() < CURVE_GAP)
        {
            return Err(Some(i));
        }
        if self.len() >= CURVE_MAX {
            return Err(None);
        }
        let i = self.points().iter().take_while(|p| p[0] < x).count();
        let n = self.len();
        self.pts.copy_within(i..n, i + 1);
        self.pts[i] = [x, y];
        self.n += 1;
        Ok(i)
    }

    /// Remove an inner point (the two endpoints stay). Returns whether a
    /// point was removed.
    pub fn remove(&mut self, i: usize) -> bool {
        let n = self.len();
        if i == 0 || i + 1 >= n {
            return false;
        }
        self.pts.copy_within(i + 1..n, i);
        self.pts[n - 1] = [0.0, 0.0];
        self.n -= 1;
        true
    }

    /// Move point `i`, keeping it between its neighbors (inputs stay sorted
    /// and distinct).
    pub fn move_point(&mut self, i: usize, x: f32, y: f32) {
        let n = self.len();
        if i >= n {
            return;
        }
        let lo = if i == 0 {
            0.0
        } else {
            self.pts[i - 1][0] + CURVE_GAP
        };
        let hi = if i + 1 == n {
            1.0
        } else {
            self.pts[i + 1][0] - CURVE_GAP
        };
        self.pts[i] = [x.clamp(lo, hi.max(lo)), y.clamp(0.0, 1.0)];
    }

    /// The nearest point to `(x, y)` within `radius` (normalized units).
    pub fn hit(&self, x: f32, y: f32, radius: f32) -> Option<usize> {
        self.points()
            .iter()
            .enumerate()
            .map(|(i, p)| (i, (p[0] - x).hypot(p[1] - y)))
            .filter(|&(_, d)| d <= radius)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    }

    /// Fritsch–Carlson tangents at each point.
    fn tangents(&self) -> [f32; CURVE_MAX] {
        let p = self.points();
        let n = p.len();
        let mut m = [0.0f32; CURVE_MAX];
        let d: Vec<f32> = p
            .windows(2)
            .map(|w| (w[1][1] - w[0][1]) / (w[1][0] - w[0][0]).max(1e-6))
            .collect();
        m[0] = d[0];
        m[n - 1] = d[n - 2];
        for k in 1..n - 1 {
            m[k] = if d[k - 1] * d[k] <= 0.0 {
                0.0
            } else {
                (d[k - 1] + d[k]) / 2.0
            };
        }
        for k in 0..n - 1 {
            if d[k] == 0.0 {
                m[k] = 0.0;
                m[k + 1] = 0.0;
                continue;
            }
            let a = m[k] / d[k];
            let b = m[k + 1] / d[k];
            let s = a * a + b * b;
            if s > 9.0 {
                let t = 3.0 / s.sqrt();
                m[k] = t * a * d[k];
                m[k + 1] = t * b * d[k];
            }
        }
        m
    }

    /// The curve at `x` (0…1).
    pub fn eval(&self, x: f32) -> f32 {
        self.eval_with(&self.tangents(), x)
    }

    fn eval_with(&self, m: &[f32; CURVE_MAX], x: f32) -> f32 {
        let p = self.points();
        let n = p.len();
        if x <= p[0][0] {
            return p[0][1];
        }
        if x >= p[n - 1][0] {
            return p[n - 1][1];
        }
        let k = p.iter().take_while(|q| q[0] <= x).count().clamp(1, n - 1) - 1;
        let (x0, y0) = (p[k][0], p[k][1]);
        let (x1, y1) = (p[k + 1][0], p[k + 1][1]);
        let h = (x1 - x0).max(1e-6);
        let t = (x - x0) / h;
        let (t2, t3) = (t * t, t * t * t);
        let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
        let h10 = t3 - 2.0 * t2 + t;
        let h01 = -2.0 * t3 + 3.0 * t2;
        let h11 = t3 - t2;
        (h00 * y0 + h10 * h * m[k] + h01 * y1 + h11 * h * m[k + 1]).clamp(0.0, 1.0)
    }

    /// The curve sampled at `n` evenly spaced inputs from 0 to 1 (drawing).
    pub fn samples(&self, n: usize) -> Vec<f32> {
        let m = self.tangents();
        (0..n)
            .map(|i| self.eval_with(&m, i as f32 / (n.max(2) - 1) as f32))
            .collect()
    }

    /// The curve as a 256-entry table over 8-bit inputs (normalized output).
    pub fn lut(&self) -> [f32; 256] {
        let m = self.tangents();
        std::array::from_fn(|i| self.eval_with(&m, i as f32 / 255.0))
    }
}

/// Levels for one channel: input black / white and midtone gamma, then the
/// output range. Values in 8-bit units (0…255), gamma 0.1…10 (above 1
/// brightens the midtones, as in Photoshop).
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Levels {
    pub in_black: f32,
    pub in_white: f32,
    pub gamma: f32,
    pub out_black: f32,
    pub out_white: f32,
}

impl Default for Levels {
    fn default() -> Self {
        Self {
            in_black: 0.0,
            in_white: 255.0,
            gamma: 1.0,
            out_black: 0.0,
            out_white: 255.0,
        }
    }
}

impl Levels {
    pub fn is_identity(&self) -> bool {
        *self == Self::default()
    }

    /// Map a normalized value (0…1).
    pub fn map(&self, v: f32) -> f32 {
        let lo = self.in_black.clamp(0.0, 254.0) / 255.0;
        let hi = (self.in_white.clamp(1.0, 255.0) / 255.0).max(lo + 1.0 / 255.0);
        let mut t = ((v - lo) / (hi - lo)).clamp(0.0, 1.0);
        let g = self.gamma.clamp(0.1, 10.0);
        if g != 1.0 {
            t = t.powf(1.0 / g);
        }
        let ob = self.out_black.clamp(0.0, 255.0) / 255.0;
        let ow = self.out_white.clamp(0.0, 255.0) / 255.0;
        ob + t * (ow - ob)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_curve_is_identity() {
        let c = Curve::default();
        assert!(c.is_identity());
        let lut = c.lut();
        for (i, v) in lut.iter().enumerate() {
            assert!((v * 255.0 - i as f32).abs() < 1e-3);
        }
    }

    #[test]
    fn curve_passes_through_its_points_and_is_monotone() {
        let c = Curve::from_points(&[
            [0.0, 0.0],
            [0.25, 0.1],
            [0.5, 0.6],
            [0.75, 0.95],
            [1.0, 1.0],
        ]);
        for p in c.points() {
            assert!((c.eval(p[0]) - p[1]).abs() < 1e-5, "{p:?}");
        }
        let s = c.samples(512);
        assert!(s.windows(2).all(|w| w[1] >= w[0] - 1e-6), "monotone");
        // A steep step between flat parts doesn't overshoot (a natural
        // spline would ring above 1 / below 0 here).
        let step = Curve::from_points(&[[0.0, 0.0], [0.45, 0.0], [0.55, 1.0], [1.0, 1.0]]);
        let s = step.samples(512);
        assert!(s.iter().all(|v| (0.0..=1.0).contains(v)));
        assert!(s.windows(2).all(|w| w[1] >= w[0] - 1e-6));
        assert_eq!(step.eval(0.3), 0.0, "flat stays flat");
    }

    #[test]
    fn curve_points_insert_move_remove() {
        let mut c = Curve::default();
        let i = c.insert(0.5, 0.7).unwrap();
        assert_eq!(i, 1);
        assert_eq!(c.len(), 3);
        assert_eq!(c.insert(0.505, 0.2), Err(Some(1)), "too close: that point");
        // Moving can't cross a neighbor.
        c.move_point(1, 1.5, 0.4);
        assert!(c.points()[1][0] <= 1.0 - CURVE_GAP + 1e-6);
        assert_eq!(c.points()[1][1], 0.4);
        assert!(!c.remove(0), "endpoints stay");
        assert!(c.remove(1));
        assert_eq!(c, Curve::default(), "back to identity compares equal");
        assert_eq!(c.hit(0.02, 0.01, 0.05), Some(0));
        // Fill it up.
        let mut c = Curve::default();
        for k in 1..CURVE_MAX - 1 {
            c.insert(k as f32 / CURVE_MAX as f32, 0.5).unwrap();
        }
        assert_eq!(c.insert(0.999 - 0.02, 0.5), Err(None));
    }

    #[test]
    fn levels_map_like_photoshop() {
        let l = Levels {
            in_black: 50.0,
            in_white: 200.0,
            ..Default::default()
        };
        assert_eq!(l.map(50.0 / 255.0), 0.0);
        assert_eq!(l.map(200.0 / 255.0), 1.0);
        assert!((l.map(125.0 / 255.0) - 0.5).abs() < 1e-3);
        let g = Levels {
            gamma: 2.0,
            ..Default::default()
        };
        assert!(g.map(0.25) > 0.25, "gamma above 1 brightens");
        assert!((g.map(0.25) - 0.5).abs() < 1e-4);
        let o = Levels {
            out_black: 20.0,
            out_white: 235.0,
            ..Default::default()
        };
        assert!((o.map(0.0) * 255.0 - 20.0).abs() < 1e-3);
        assert!((o.map(1.0) * 255.0 - 235.0).abs() < 1e-3);
        assert!(Levels::default().is_identity());
    }
}
