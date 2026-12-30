//! A 3D color conversion: sRGB → K C M Y ink from a grid of nodes,
//! interpolated trilinearly, with exact neutrals (R = G = B) through a 1D
//! gray → K table. Used by printer profiles that carry one (the Epson
//! ET-2800's `[color] lut`); no other printer's job uses it.

/// A `size`³ grid of K C M Y ink (0..=1), red outermost and blue innermost,
/// at evenly spaced sRGB levels, plus the K tone for each neutral level.
#[derive(Debug, Clone, PartialEq)]
pub struct ColorLut {
    size: usize,
    nodes: Vec<[f32; 4]>,
    gray_k: [u8; 256],
    /// C and M tones added to each neutral level (zeros: K only).
    gray_cm: [[u8; 2]; 256],
}

impl ColorLut {
    /// `None` unless there are `size`³ nodes and 256 gray tones (and, if
    /// given, 256 gray C/M pairs; without them neutrals are K only).
    pub fn new(
        size: usize,
        nodes: Vec<[f32; 4]>,
        gray_k: &[u8],
        gray_cm: Option<&[[u8; 2]]>,
    ) -> Option<Self> {
        if size < 2 || nodes.len() != size * size * size || gray_k.len() != 256 {
            return None;
        }
        let mut g = [0u8; 256];
        g.copy_from_slice(gray_k);
        let mut cm = [[0u8; 2]; 256];
        if let Some(v) = gray_cm {
            if v.len() != 256 {
                return None;
            }
            cm.copy_from_slice(v);
        }
        Some(Self {
            size,
            nodes,
            gray_k: g,
            gray_cm: cm,
        })
    }

    /// K C M Y tones (0..=255) for one sRGB color.
    pub fn kcmy(&self, r: u8, g: u8, b: u8) -> [u8; 4] {
        if r == g && g == b {
            let [c, m] = self.gray_cm[r as usize];
            return [self.gray_k[r as usize], c, m, 0];
        }
        let n = self.size;
        let step = 255.0 / (n - 1) as f32;
        let axis = |v: u8| {
            let x = v as f32 / step;
            let i = (x.floor() as usize).min(n - 2);
            (i, x - i as f32)
        };
        let ((ir, fr), (ig, fg), (ib, fb)) = (axis(r), axis(g), axis(b));
        let mut out = [0f32; 4];
        for (dr, wr) in [(0, 1.0 - fr), (1, fr)] {
            for (dg, wg) in [(0, 1.0 - fg), (1, fg)] {
                for (db, wb) in [(0, 1.0 - fb), (1, fb)] {
                    let w = wr * wg * wb;
                    if w == 0.0 {
                        continue;
                    }
                    let node = &self.nodes[((ir + dr) * n + ig + dg) * n + ib + db];
                    for (o, v) in out.iter_mut().zip(node) {
                        *o += w * v;
                    }
                }
            }
        }
        out.map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8)
    }

    /// RGBA pixels into K C M Y rows (untouched where fully transparent),
    /// like the other separations.
    pub fn separate_rows(&self, src: &[u8], [k, c, m, y]: [&mut [u8]; 4]) {
        for (i, px) in src.as_chunks::<4>().0.iter().enumerate() {
            if px[3] == 0 {
                continue;
            }
            let [kk, cc, mm, yy] = self.kcmy(px[0], px[1], px[2]);
            (k[i], c[i], m[i], y[i]) = (kk, cc, mm, yy);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 2³ grid that maps each corner to its own ink.
    fn lut() -> ColorLut {
        let mut nodes = Vec::new();
        for r in 0..2 {
            for g in 0..2 {
                for b in 0..2 {
                    let f = |v: i32| (1 - v) as f32;
                    nodes.push([0.0, f(r), f(g), f(b)]);
                }
            }
        }
        let gray: Vec<u8> = (0..=255u16).map(|v| (255 - v) as u8).collect();
        ColorLut::new(2, nodes, &gray, None).unwrap()
    }

    #[test]
    fn nodes_interpolate_and_neutrals_take_the_gray_table() {
        let l = lut();
        assert_eq!(l.kcmy(255, 0, 0), [0, 0, 255, 255]);
        assert_eq!(l.kcmy(0, 255, 255), [0, 255, 0, 0]);
        // Halfway between nodes.
        assert_eq!(l.kcmy(255, 128, 0), [0, 0, 127, 255]);
        // Exact neutrals: K only.
        assert_eq!(l.kcmy(100, 100, 100), [155, 0, 0, 0]);
        assert!(ColorLut::new(2, vec![[0.0; 4]; 7], &[0; 256], None).is_none());
        // With gray C/M: neutrals get them too.
        let mut cm = [[0u8; 2]; 256];
        cm[100] = [9, 2];
        let l = ColorLut::new(2, vec![[0.0; 4]; 8], &[7; 256], Some(&cm)).unwrap();
        assert_eq!(l.kcmy(100, 100, 100), [7, 9, 2, 0]);
    }
}
