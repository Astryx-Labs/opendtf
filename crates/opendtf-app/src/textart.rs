//! The text tool: lay out a line (or lines) of text in a system font and
//! rasterize it to an RGBA artwork with transparent background, so it goes
//! through the same preview and print path as any other item.
//!
//! Outlines come from `rune-font` (pure Rust); the antialiased fill is a
//! signed-area accumulation rasterizer (as in font-rs).

use image::{Rgba, RgbaImage};
use rune_font::{FontRef, GlyphScratch, OutlineSink, outline_glyph};

/// Text is rasterized at this resolution (the item starts at 300 dpi).
pub const TEXT_DPI: f32 = 300.0;

/// System fonts offered by the text tool: name and candidate files
/// (macOS, Linux, Windows). The first one that exists is used.
pub const FONTS: [(&str, &[&str]); 8] = [
    (
        "Arial",
        &[
            "/System/Library/Fonts/Supplemental/Arial.ttf",
            "/usr/share/fonts/truetype/msttcorefonts/Arial.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "C:\\Windows\\Fonts\\arial.ttf",
        ],
    ),
    (
        "Arial Bold",
        &[
            "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
            "/usr/share/fonts/truetype/msttcorefonts/Arial_Bold.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
            "C:\\Windows\\Fonts\\arialbd.ttf",
        ],
    ),
    (
        "Arial Black",
        &[
            "/System/Library/Fonts/Supplemental/Arial Black.ttf",
            "C:\\Windows\\Fonts\\ariblk.ttf",
        ],
    ),
    (
        "Impact",
        &[
            "/System/Library/Fonts/Supplemental/Impact.ttf",
            "/usr/share/fonts/truetype/msttcorefonts/Impact.ttf",
            "C:\\Windows\\Fonts\\impact.ttf",
        ],
    ),
    (
        "Georgia",
        &[
            "/System/Library/Fonts/Supplemental/Georgia.ttf",
            "/usr/share/fonts/truetype/msttcorefonts/Georgia.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf",
            "C:\\Windows\\Fonts\\georgia.ttf",
        ],
    ),
    (
        "Times New Roman",
        &[
            "/System/Library/Fonts/Supplemental/Times New Roman.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf",
            "C:\\Windows\\Fonts\\times.ttf",
        ],
    ),
    (
        "Verdana",
        &[
            "/System/Library/Fonts/Supplemental/Verdana.ttf",
            "/usr/share/fonts/truetype/msttcorefonts/Verdana.ttf",
            "C:\\Windows\\Fonts\\verdana.ttf",
        ],
    ),
    (
        "Comic Sans MS",
        &[
            "/System/Library/Fonts/Supplemental/Comic Sans MS.ttf",
            "/usr/share/fonts/truetype/msttcorefonts/Comic_Sans_MS.ttf",
            "C:\\Windows\\Fonts\\comic.ttf",
        ],
    ),
];

/// What the text tool makes.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct TextSpec {
    pub text: String,
    /// Index into [`FONTS`].
    pub font: usize,
    /// Size in points (1/72 in) at 100 %.
    pub size_pt: f32,
    pub color: [u8; 3],
}

impl Default for TextSpec {
    fn default() -> Self {
        Self {
            text: "OpenDTF".into(),
            font: 1,
            size_pt: 72.0,
            color: [255, 255, 255],
        }
    }
}

/// The font file to use for `index`, falling back to any font on the list.
pub fn font_file(index: usize) -> Option<std::path::PathBuf> {
    let own = FONTS.get(index).map(|f| f.1).unwrap_or(&[]);
    own.iter()
        .chain(FONTS.iter().flat_map(|f| f.1.iter()))
        .map(std::path::PathBuf::from)
        .find(|p| p.is_file())
}

/// Accumulation rasterizer: signed area per cell, summed along rows.
struct Raster {
    w: usize,
    h: usize,
    a: Vec<f32>,
}

impl Raster {
    fn new(w: usize, h: usize) -> Self {
        Self {
            w,
            h,
            a: vec![0.0; w * h + 4],
        }
    }

    fn line(&mut self, p0: (f32, f32), p1: (f32, f32)) {
        if (p0.1 - p1.1).abs() <= f32::EPSILON {
            return;
        }
        let maxx = (self.w - 2) as f32;
        let p0 = (p0.0.clamp(0.0, maxx), p0.1);
        let p1 = (p1.0.clamp(0.0, maxx), p1.1);
        let (dir, p0, p1) = if p0.1 < p1.1 {
            (1.0, p0, p1)
        } else {
            (-1.0, p1, p0)
        };
        let dxdy = (p1.0 - p0.0) / (p1.1 - p0.1);
        let mut x = p0.0;
        if p0.1 < 0.0 {
            x -= p0.1 * dxdy;
        }
        let y0 = p0.1.max(0.0) as usize;
        let y1 = self.h.min(p1.1.ceil().max(0.0) as usize);
        for y in y0..y1 {
            let ls = y * self.w;
            let dy = ((y + 1) as f32).min(p1.1) - (y as f32).max(p0.1);
            let xnext = x + dxdy * dy;
            let d = dy * dir;
            let (x0, x1) = if x < xnext { (x, xnext) } else { (xnext, x) };
            let x0f = x0.floor();
            let x0i = x0f as usize;
            let x1c = x1.ceil();
            let x1i = x1c as usize;
            if x1i <= x0i + 1 {
                let xmf = 0.5 * (x + xnext) - x0f;
                self.a[ls + x0i] += d - d * xmf;
                self.a[ls + x0i + 1] += d * xmf;
            } else {
                let s = (x1 - x0).recip();
                let fx0 = x0 - x0f;
                let a0 = 0.5 * s * (1.0 - fx0) * (1.0 - fx0);
                let fx1 = x1 - x1c + 1.0;
                let am = 0.5 * s * fx1 * fx1;
                self.a[ls + x0i] += d * a0;
                if x1i == x0i + 2 {
                    self.a[ls + x0i + 1] += d * (1.0 - a0 - am);
                } else {
                    let a1 = s * (1.5 - fx0);
                    self.a[ls + x0i + 1] += d * (a1 - a0);
                    for xi in x0i + 2..x1i - 1 {
                        self.a[ls + xi] += d * s;
                    }
                    let a2 = a1 + (x1i - x0i - 3) as f32 * s;
                    self.a[ls + x1i - 1] += d * (1.0 - a2 - am);
                }
                self.a[ls + x1i] += d * am;
            }
            x = xnext;
        }
    }

    /// Coverage 0…1 per pixel.
    fn coverage(&self) -> impl Iterator<Item = f32> + '_ {
        let mut acc = 0.0;
        self.a[..self.w * self.h].iter().map(move |v| {
            acc += v;
            acc.abs().min(1.0)
        })
    }
}

/// Outline sink placing one glyph: font units → pixels, curves flattened.
struct Pen<'a> {
    r: &'a mut Raster,
    scale: f32,
    ox: f32,
    oy: f32,
    start: (f32, f32),
    cur: (f32, f32),
}

impl Pen<'_> {
    fn pt(&self, x: f32, y: f32) -> (f32, f32) {
        (self.ox + x * self.scale, self.oy - y * self.scale)
    }
    fn to(&mut self, p: (f32, f32)) {
        self.r.line(self.cur, p);
        self.cur = p;
    }
}

const CURVE_STEPS: usize = 10;

impl OutlineSink for Pen<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        let p = self.pt(x, y);
        self.start = p;
        self.cur = p;
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.pt(x, y);
        self.to(p);
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (p0, c, p1) = (self.cur, self.pt(cx, cy), self.pt(x, y));
        for i in 1..=CURVE_STEPS {
            let t = i as f32 / CURVE_STEPS as f32;
            let u = 1.0 - t;
            self.to((
                u * u * p0.0 + 2.0 * u * t * c.0 + t * t * p1.0,
                u * u * p0.1 + 2.0 * u * t * c.1 + t * t * p1.1,
            ));
        }
    }
    fn curve_to(&mut self, c1x: f32, c1y: f32, c2x: f32, c2y: f32, x: f32, y: f32) {
        let (p0, c1, c2, p1) = (
            self.cur,
            self.pt(c1x, c1y),
            self.pt(c2x, c2y),
            self.pt(x, y),
        );
        for i in 1..=CURVE_STEPS {
            let t = i as f32 / CURVE_STEPS as f32;
            let u = 1.0 - t;
            let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            self.to((
                a * p0.0 + b * c1.0 + c * c2.0 + d * p1.0,
                a * p0.1 + b * c1.1 + c * c2.1 + d * p1.1,
            ));
        }
    }
    fn close(&mut self) {
        let s = self.start;
        if s != self.cur {
            self.to(s);
        }
    }
}

/// Rasterize `spec` at [`TEXT_DPI`] with a transparent background.
pub fn render(spec: &TextSpec) -> Result<RgbaImage, String> {
    let path = font_file(spec.font).ok_or("No system font found for the text tool.")?;
    let data = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    render_with(&data, spec)
}

/// As [`render`], with the font file's bytes.
pub fn render_with(data: &[u8], spec: &TextSpec) -> Result<RgbaImage, String> {
    let font = FontRef::from_data(data).map_err(|e| format!("font: {e:?}"))?;
    let upem = font
        .head()
        .map_err(|e| format!("font: {e:?}"))?
        .units_per_em as f32;
    let hhea = font.hhea().map_err(|e| format!("font: {e:?}"))?;
    let cmap = font.cmap().map_err(|e| format!("font: {e:?}"))?;
    let hmtx = font.hmtx().map_err(|e| format!("font: {e:?}"))?;
    let px = spec.size_pt.clamp(4.0, 2000.0) / 72.0 * TEXT_DPI;
    let scale = px / upem;
    let asc = hhea.ascender as f32 * scale;
    let desc = -(hhea.descender as f32) * scale;
    let line_h = asc + desc + hhea.line_gap as f32 * scale;
    let lines: Vec<&str> = spec.text.lines().collect();
    if lines.iter().all(|l| l.trim().is_empty()) {
        return Err("Type some text first.".into());
    }
    let glyphs = |l: &str| -> Vec<(rune_font::GlyphId, f32)> {
        l.chars()
            .filter_map(|ch| cmap.map(ch).or_else(|| cmap.map('?')))
            .map(|g| (g, hmtx.advance(g).unwrap_or(0) as f32 * scale))
            .collect()
    };
    let widths: Vec<f32> = lines
        .iter()
        .map(|l| glyphs(l).iter().map(|g| g.1).sum())
        .collect();
    let pad = (px * 0.08).ceil() + 2.0;
    let w = (widths.iter().cloned().fold(0.0, f32::max) + 2.0 * pad).ceil() as usize;
    let h = (lines.len() as f32 * line_h + 2.0 * pad).ceil() as usize;
    if w * h > 400_000_000 {
        return Err("That text is too large; lower the size.".into());
    }
    let mut r = Raster::new(w.max(4), h.max(4));
    let mut scratch = GlyphScratch::default();
    for (i, l) in lines.iter().enumerate() {
        // Center each line.
        let mut x = pad + (w as f32 - 2.0 * pad - widths[i]) / 2.0;
        let base = pad + asc + i as f32 * line_h;
        for (g, adv) in glyphs(l) {
            let mut pen = Pen {
                r: &mut r,
                scale,
                ox: x,
                oy: base,
                start: (0.0, 0.0),
                cur: (0.0, 0.0),
            };
            // Glyphs without an outline (space) just advance.
            let _ = outline_glyph(&font, g, &[], &mut scratch, &mut pen);
            x += adv;
        }
    }
    let [cr, cg, cb] = spec.color;
    let mut img = RgbaImage::new(r.w as u32, r.h as u32);
    for (p, a) in img.pixels_mut().zip(r.coverage()) {
        *p = Rgba([cr, cg, cb, (a * 255.0).round() as u8]);
    }
    Ok(trim(&img))
}

/// Crop to the inked area plus a small margin.
fn trim(img: &RgbaImage) -> RgbaImage {
    let (w, h) = img.dimensions();
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for (x, y, p) in img.enumerate_pixels() {
        if p.0[3] > 0 {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
    }
    if x1 < x0 {
        return img.clone();
    }
    let m = 4;
    let (x0, y0) = (x0.saturating_sub(m), y0.saturating_sub(m));
    let (x1, y1) = ((x1 + m).min(w - 1), (y1 + m).min(h - 1));
    image::imageops::crop_imm(img, x0, y0, x1 - x0 + 1, y1 - y0 + 1).to_image()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rasterizer_fills_a_square() {
        let mut r = Raster::new(12, 12);
        let sq = [
            (2.0, 2.0),
            (10.0, 2.0),
            (10.0, 10.0),
            (2.0, 10.0),
            (2.0, 2.0),
        ];
        for w in sq.windows(2) {
            r.line(w[0], w[1]);
        }
        let cov: Vec<f32> = r.coverage().collect();
        assert!((cov[5 * 12 + 5] - 1.0).abs() < 1e-3);
        assert!(cov[12].abs() < 1e-3);
        let total: f32 = cov.iter().sum();
        assert!((total - 64.0).abs() < 0.5, "{total}");
    }

    #[test]
    fn renders_text_in_a_system_font_when_there_is_one() {
        let Some(path) = font_file(1) else {
            eprintln!("no system font; skipped");
            return;
        };
        let data = std::fs::read(path).unwrap();
        let spec = TextSpec {
            text: "HI".into(),
            size_pt: 36.0,
            color: [255, 0, 0],
            ..Default::default()
        };
        let img = render_with(&data, &spec).unwrap();
        // 36 pt at 300 dpi is 150 px: two capitals are wider than tall-ish.
        assert!(
            img.height() > 80 && img.height() < 200,
            "{:?}",
            img.dimensions()
        );
        assert!(img.width() > img.height() / 2);
        let solid = img.pixels().filter(|p| p.0[3] == 255).count();
        let clear = img.pixels().filter(|p| p.0[3] == 0).count();
        assert!(solid > 1000 && clear > 1000, "{solid} solid, {clear} clear");
        assert!(img.pixels().all(|p| p.0[..3] == [255, 0, 0]));
        assert!(
            render_with(
                &data,
                &TextSpec {
                    text: " ".into(),
                    ..spec
                }
            )
            .is_err()
        );
    }
}
