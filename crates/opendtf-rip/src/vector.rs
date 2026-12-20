//! Vector artwork (SVG, PDF pages): kept as the original file and
//! rasterized at the print size, so it stays sharp when the item is resized
//! (the app re-rasterizes on resize).
//!
//! SVG goes through `resvg` (pure Rust). PDF goes through `hayro` (pure
//! Rust) when the `pdf` feature is on.

use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use image::RgbaImage;

/// Rasterizing resolution for vector art (pixels per inch at the print size).
pub const VECTOR_DPI: f32 = 600.0;
/// Longest side a vector raster may have (memory: ~144 MB of RGBA at this).
pub const VECTOR_MAX_PX: u32 = 6000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VectorKind {
    Svg,
    Pdf,
}

/// An SVG or PDF page, kept as its original bytes.
#[derive(Debug, Clone)]
pub struct VectorArt {
    pub kind: VectorKind,
    /// Where it was loaded from.
    pub path: PathBuf,
    pub data: Arc<Vec<u8>>,
    /// Natural size in millimeters (SVG: 96 px per inch; PDF: points).
    pub size_mm: [f32; 2],
    /// The PDF page (0-based; always 0 for SVG).
    pub page: usize,
}

/// The vector kind a file name says, if any.
pub fn kind_of(path: &Path) -> Option<VectorKind> {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("svg" | "svgz") => Some(VectorKind::Svg),
        Some("pdf") => Some(VectorKind::Pdf),
        _ => None,
    }
}

/// System fonts for text in SVGs, loaded once on first use.
static FONTS: LazyLock<resvg::usvg::FontdbResolver> =
    LazyLock::new(resvg::usvg::FontdbResolver::system);

fn svg_tree(data: &[u8], dir: Option<&Path>) -> Result<resvg::usvg::Tree, String> {
    let opt = resvg::usvg::Options {
        resources_dir: dir.map(Path::to_path_buf),
        ..Default::default()
    };
    let resolvers = resvg::usvg::Resolvers {
        font: &*FONTS,
        ..Default::default()
    };
    resvg::usvg::Tree::from_data(data, &opt, &resolvers).map_err(|e| e.to_string())
}

impl VectorArt {
    /// Open `path` if it's a vector file (`Ok(None)` when it isn't).
    pub fn open(path: &Path) -> Result<Option<Self>, String> {
        let Some(kind) = kind_of(path) else {
            return Ok(None);
        };
        let data = std::fs::read(path).map_err(|e| e.to_string())?;
        Self::from_bytes(kind, data, path).map(Some)
    }

    /// Open page `page` (0-based) of a PDF, or the drawing of an SVG.
    pub fn open_page(path: &Path, page: usize) -> Result<Option<Self>, String> {
        let Some(kind) = kind_of(path) else {
            return Ok(None);
        };
        let data = std::fs::read(path).map_err(|e| e.to_string())?;
        Self::from_bytes_page(kind, data, path, page).map(Some)
    }

    /// Pages in the file: a PDF's page count, 1 for an SVG.
    pub fn page_count(path: &Path) -> Result<usize, String> {
        match kind_of(path) {
            Some(VectorKind::Pdf) => {
                let data = std::fs::read(path).map_err(|e| e.to_string())?;
                pdf_pages(&data)
            }
            Some(VectorKind::Svg) => Ok(1),
            None => Err("not a vector file".into()),
        }
    }

    pub fn from_bytes(kind: VectorKind, data: Vec<u8>, path: &Path) -> Result<Self, String> {
        Self::from_bytes_page(kind, data, path, 0)
    }

    pub fn from_bytes_page(
        kind: VectorKind,
        data: Vec<u8>,
        path: &Path,
        page: usize,
    ) -> Result<Self, String> {
        let page = if kind == VectorKind::Pdf { page } else { 0 };
        let size_mm = match kind {
            VectorKind::Svg => {
                let t = svg_tree(&data, path.parent())?;
                let s = t.size();
                [s.width() / 96.0 * 25.4, s.height() / 96.0 * 25.4]
            }
            VectorKind::Pdf => pdf_size_pt(&data, page)?.map(|v| v / 72.0 * 25.4),
        };
        if !(size_mm[0] > 0.0 && size_mm[1] > 0.0) {
            return Err("the drawing has no size".into());
        }
        Ok(Self {
            kind,
            path: path.to_path_buf(),
            data: Arc::new(data),
            size_mm,
            page,
        })
    }

    /// Height over width.
    pub fn aspect(&self) -> f32 {
        self.size_mm[1] / self.size_mm[0]
    }

    /// The raster width for a print width of `w_mm` at [`VECTOR_DPI`],
    /// within [`VECTOR_MAX_PX`] on the longest side.
    pub fn raster_width(&self, w_mm: f32) -> u32 {
        let mut w = w_mm / 25.4 * VECTOR_DPI;
        let long = w * self.aspect().max(1.0);
        if long > VECTOR_MAX_PX as f32 {
            w *= VECTOR_MAX_PX as f32 / long;
        }
        (w.round() as u32).max(1)
    }

    /// Rasterize `width_px` wide (height follows the aspect), transparent
    /// where the drawing is empty.
    pub fn rasterize(&self, width_px: u32) -> Result<RgbaImage, String> {
        let w = width_px.clamp(1, 32_000);
        let h = ((w as f32 * self.aspect()).round() as u32).clamp(1, 32_000);
        match self.kind {
            VectorKind::Svg => {
                let t = svg_tree(&self.data, self.path.parent())?;
                let mut pm = resvg::tiny_skia::Pixmap::new(w, h).ok_or("raster too large")?;
                let s = t.size();
                let tr = resvg::tiny_skia::Transform::from_scale(
                    w as f32 / s.width(),
                    h as f32 / s.height(),
                );
                resvg::render(&t, tr, &mut pm.as_mut());
                let mut out = RgbaImage::new(w, h);
                for (o, p) in out.pixels_mut().zip(pm.pixels()) {
                    let c = p.demultiply();
                    o.0 = [c.red(), c.green(), c.blue(), c.alpha()];
                }
                Ok(out)
            }
            VectorKind::Pdf => pdf_render(&self.data, self.page, w, h),
        }
    }
}

#[cfg(feature = "pdf")]
fn pdf_pages(data: &[u8]) -> Result<usize, String> {
    let pdf = hayro::hayro_syntax::Pdf::new(data.to_vec()).map_err(|e| format!("{e:?}"))?;
    Ok(pdf.pages().len())
}

#[cfg(feature = "pdf")]
fn pdf_size_pt(data: &[u8], page: usize) -> Result<[f32; 2], String> {
    let pdf = hayro::hayro_syntax::Pdf::new(data.to_vec()).map_err(|e| format!("{e:?}"))?;
    let page = pdf.pages().get(page).ok_or("the PDF has no such page")?;
    let (w, h) = page.render_dimensions();
    Ok([w, h])
}

#[cfg(feature = "pdf")]
fn pdf_render(data: &[u8], page: usize, w: u32, h: u32) -> Result<RgbaImage, String> {
    use hayro::vello_cpu::peniko::ImageAlphaType;
    let pdf = hayro::hayro_syntax::Pdf::new(data.to_vec()).map_err(|e| format!("{e:?}"))?;
    let page = pdf.pages().get(page).ok_or("the PDF has no such page")?;
    let (pw, ph) = page.render_dimensions();
    let (w, h) = (w.min(u16::MAX as u32), h.min(u16::MAX as u32));
    let ps = hayro::PixmapSettings {
        x_scale: w as f32 / pw,
        y_scale: h as f32 / ph,
        ..Default::default()
    };
    let pm = hayro::render(
        page,
        &hayro::RenderCache::new(),
        &hayro::hayro_interpret::InterpreterSettings::default(),
        &hayro::RenderSettings::default(),
        &ps,
    );
    let (rw, rh) = (pm.width() as u32, pm.height() as u32);
    let raw = pm.take_rgba8(ImageAlphaType::Alpha);
    let img = RgbaImage::from_raw(rw, rh, raw).ok_or("PDF raster size mismatch")?;
    Ok(if (rw, rh) == (w, h) {
        img
    } else {
        image::imageops::resize(&img, w, h, image::imageops::FilterType::Triangle)
    })
}

#[cfg(not(feature = "pdf"))]
fn pdf_pages(_: &[u8]) -> Result<usize, String> {
    Err("PDF support isn't built in (the `pdf` feature)".into())
}

#[cfg(not(feature = "pdf"))]
fn pdf_size_pt(_: &[u8], _: usize) -> Result<[f32; 2], String> {
    Err("PDF support isn't built in (the `pdf` feature)".into())
}

#[cfg(not(feature = "pdf"))]
fn pdf_render(_: &[u8], _: usize, _: u32, _: u32) -> Result<RgbaImage, String> {
    Err("PDF support isn't built in (the `pdf` feature)".into())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A 2 × 1 in badge: a red circle with a thin dark ring on clear.
    pub const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="192" height="96" viewBox="0 0 192 96">
  <rect x="4" y="4" width="184" height="88" rx="12" fill="#1e5ac8"/>
  <circle cx="96" cy="48" r="30" fill="#dc2832" stroke="#111" stroke-width="2"/>
</svg>"##;

    fn art() -> VectorArt {
        VectorArt::from_bytes(VectorKind::Svg, SVG.as_bytes().to_vec(), Path::new("t.svg")).unwrap()
    }

    #[test]
    fn svg_natural_size_and_raster() {
        let a = art();
        assert!((a.size_mm[0] - 50.8).abs() < 0.01 && (a.size_mm[1] - 25.4).abs() < 0.01);
        let img = a.rasterize(400).unwrap();
        assert_eq!(img.dimensions(), (400, 200));
        assert_eq!(
            img.get_pixel(0, 0).0[3],
            0,
            "corner outside the rounded rect"
        );
        let c = img.get_pixel(200, 100).0;
        assert!(c[0] > 200 && c[1] < 60 && c[3] == 255, "{c:?}");
    }

    /// Re-rasterizing for a bigger print keeps the edge sharp: the edge
    /// ramp stays about one pixel wide at every size (a bitmap scaled up
    /// would blur over several).
    #[test]
    fn svg_rerasterizes_sharp_at_any_size() {
        let a = art();
        assert_eq!(a.raster_width(50.8), 1200, "2 in at 600 dpi");
        assert_eq!(a.raster_width(1000.0), VECTOR_MAX_PX, "capped");
        for w in [300, 1200, 3000] {
            let img = a.rasterize(w).unwrap();
            let y = img.height() / 2;
            // Count partly covered pixels across the rect's left edge.
            let soft = (0..w / 10)
                .filter(|&x| {
                    let al = img.get_pixel(x, y).0[3];
                    al > 10 && al < 245
                })
                .count();
            assert!(soft <= 2, "{soft} soft pixels at {w} px");
        }
    }

    #[test]
    fn not_vector_and_bad_svg() {
        assert_eq!(kind_of(Path::new("a.PNG")), None);
        assert_eq!(kind_of(Path::new("a.Svg")), Some(VectorKind::Svg));
        assert_eq!(kind_of(Path::new("a.pdf")), Some(VectorKind::Pdf));
        assert!(
            VectorArt::from_bytes(VectorKind::Svg, b"nope".to_vec(), Path::new("x.svg")).is_err()
        );
    }

    /// A one-page PDF, 144 × 72 pt, with a filled red rectangle.
    pub fn tiny_pdf() -> Vec<u8> {
        pdf_pages_doc(1)
    }

    /// A PDF of `n` pages: page i is (144 + 36 i) × 72 pt with a red box.
    pub fn pdf_pages_doc(n: usize) -> Vec<u8> {
        let content = "1 0 0 rg 36 18 72 36 re f";
        let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 3 + 2 * i)).collect();
        let mut objs = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            format!("<< /Type /Pages /Kids [{}] /Count {n} >>", kids.join(" ")),
        ];
        for i in 0..n {
            objs.push(format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} 72] /Contents {} 0 R >>",
                144 + 36 * i,
                4 + 2 * i
            ));
            objs.push(format!(
                "<< /Length {} >>\nstream\n{content}\nendstream",
                content.len()
            ));
        }
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offs = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            offs.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
        }
        let xref = out.len();
        out.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes(),
        );
        for o in offs {
            out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                objs.len() + 1
            )
            .as_bytes(),
        );
        out
    }

    #[cfg(feature = "pdf")]
    #[test]
    fn pdf_first_page_rasterizes() {
        let a = VectorArt::from_bytes(VectorKind::Pdf, tiny_pdf(), Path::new("t.pdf")).unwrap();
        assert!((a.size_mm[0] - 50.8).abs() < 0.01 && (a.size_mm[1] - 25.4).abs() < 0.01);
        let img = a.rasterize(288).unwrap();
        assert_eq!(img.dimensions(), (288, 144));
        assert_eq!(img.get_pixel(5, 5).0[3], 0, "page background is clear");
        let c = img.get_pixel(144, 72).0;
        assert!(c[0] > 240 && c[1] < 20 && c[3] == 255, "{c:?}");
    }

    #[cfg(feature = "pdf")]
    #[test]
    fn pdf_pages_open_one_by_one() {
        let dir = std::env::temp_dir().join(format!("opendtf-pdfpages-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("three.pdf");
        std::fs::write(&path, pdf_pages_doc(3)).unwrap();
        assert_eq!(VectorArt::page_count(&path).unwrap(), 3);
        let p2 = VectorArt::open_page(&path, 2).unwrap().unwrap();
        assert_eq!(p2.page, 2);
        // Page 3 is 216 × 72 pt = 76.2 × 25.4 mm.
        assert!((p2.size_mm[0] - 76.2).abs() < 0.01, "{:?}", p2.size_mm);
        assert_eq!(p2.rasterize(300).unwrap().dimensions(), (300, 100));
        assert!(VectorArt::open_page(&path, 3).is_err());
        std::fs::remove_dir_all(dir).ok();
    }
}
