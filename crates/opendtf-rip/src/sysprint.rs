//! Printing through the computer's own printer driver: any printer on this
//! computer (system printers), for proofs, color prints, sublimation or
//! other transfer paper.
//!
//! The artwork comes from the export pipeline ([`crate::export::Canvas`]:
//! composite sRGB, halftones and knockouts baked in), so a design prints the
//! way it exports. This module turns it into pages:
//!
//! 1. **Layout** ([`plan`]): always at 100%, never scaled. The content sits at
//!    the page's top-left margin; content too big for the printable area is
//!    refused unless tiling is on, and content that fits only turned is
//!    turned a quarter (that's not scaling).
//! 2. **Render** ([`render_page`]): each page's piece of the canvas, clear
//!    pixels made paper white (a desktop printer has no white ink), mirrored
//!    for transfers, then through the output ICC profile if one is set.
//! 3. **File** ([`write_job`]): one PDF with exact page sizes ([`pdf`]), what
//!    CUPS prints, and what a dry run leaves to look at on every system.
//! 4. **Send** ([`os`]): `lp` with the PDF on macOS and Linux; on Windows the
//!    rendered pages go straight to the driver through GDI
//!    ([`opendtf_win::print`]); or a dry run that only says what it would do.

pub mod driver;
pub mod os;
pub mod pdf;

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use image::{RgbImage, imageops};
use opendtf_protocol::paper::Paper;

use crate::color::{ColorError, IccProfile, Intent, RgbOutput};
use crate::export::Canvas;

/// How a job goes onto paper.
#[derive(Clone)]
pub struct PageSetup {
    pub paper: Paper,
    /// The edge the driver can't print, inches (each side).
    pub margin_in: f32,
    /// Render resolution (300 by default; 600 and 720 for fine work).
    pub dpi: u32,
    /// Mirror the page (sublimation and other transfer paper).
    pub mirror: bool,
    /// Split content bigger than the page across pages instead of refusing.
    pub tile: bool,
    /// An RGB output profile and the intent to use with it. Without one the
    /// pages are sRGB.
    pub output: Option<(Arc<IccProfile>, Intent)>,
}

impl PageSetup {
    /// Sublimation on Letter: mirrored, 0.12 in margins, 300 dpi, no ICC.
    pub fn sublimation() -> Self {
        Self {
            paper: Paper::Letter,
            margin_in: 0.12,
            dpi: 300,
            mirror: true,
            tile: false,
            output: None,
        }
    }

    /// The printable area, inches.
    pub fn printable_in(&self) -> (f32, f32) {
        let (w, h) = self.paper.size_in();
        (
            (w - 2.0 * self.margin_in).max(0.0),
            (h - 2.0 * self.margin_in).max(0.0),
        )
    }

    /// The printable area in pixels at the setup's dpi (whole pixels, never
    /// rounded up past the margin).
    pub fn printable_px(&self) -> (u32, u32) {
        let (w, h) = self.printable_in();
        let px = |v: f32| (v as f64 * self.dpi as f64 + 1e-6).floor() as u32;
        (px(w), px(h))
    }
}

/// Why content can't go onto pages.
#[derive(Debug, Clone, PartialEq)]
pub enum LayoutError {
    /// Nothing to print.
    Empty,
    /// Bigger than the printable area, both ways round, and tiling is off.
    TooBig {
        content_in: (f32, f32),
        printable_in: (f32, f32),
    },
    /// The margins leave no printable area.
    NoArea,
}

impl std::fmt::Display for LayoutError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LayoutError::Empty => write!(f, "there's nothing to print"),
            LayoutError::NoArea => write!(f, "the margins leave no printable area"),
            LayoutError::TooBig {
                content_in: (cw, ch),
                printable_in: (pw, ph),
            } => write!(
                f,
                "the content is {cw:.2} × {ch:.2} in and the page prints {pw:.2} × {ph:.2} in: \
                 pick a bigger paper, or turn tiling on (OpenDTF never scales a print)"
            ),
        }
    }
}

impl std::error::Error for LayoutError {}

/// One page: which piece of the canvas, where it lands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Page {
    /// The piece of the canvas, canvas pixels.
    pub src_x: u32,
    pub src_y: u32,
    pub src_w: u32,
    pub src_h: u32,
    /// Column and row when tiled (0, 0 otherwise).
    pub col: u32,
    pub row: u32,
}

/// The pages for a canvas.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub pages: Vec<Page>,
    pub cols: u32,
    pub rows: u32,
    /// The content is turned a quarter clockwise to fit the page.
    pub turned: bool,
}

/// Lay a `w × h` px canvas out on pages, at 100%.
pub fn plan(w: u32, h: u32, setup: &PageSetup) -> Result<Plan, LayoutError> {
    if w == 0 || h == 0 {
        return Err(LayoutError::Empty);
    }
    let (pw, ph) = setup.printable_px();
    if pw == 0 || ph == 0 {
        return Err(LayoutError::NoArea);
    }
    let one = |turned: bool, w: u32, h: u32| Plan {
        pages: vec![Page {
            src_x: 0,
            src_y: 0,
            src_w: w,
            src_h: h,
            col: 0,
            row: 0,
        }],
        cols: 1,
        rows: 1,
        turned,
    };
    if w <= pw && h <= ph {
        return Ok(one(false, w, h));
    }
    if h <= pw && w <= ph {
        // In canvas pixels the page piece is still the whole canvas.
        return Ok(one(true, w, h));
    }
    if !setup.tile {
        let d = setup.dpi as f32;
        return Err(LayoutError::TooBig {
            content_in: (w as f32 / d, h as f32 / d),
            printable_in: setup.printable_in(),
        });
    }
    // Tile upright, in reading order (the tiles butt edge to edge).
    let (cols, rows) = (w.div_ceil(pw), h.div_ceil(ph));
    let mut pages = Vec::new();
    for row in 0..rows {
        for col in 0..cols {
            let (x, y) = (col * pw, row * ph);
            pages.push(Page {
                src_x: x,
                src_y: y,
                src_w: pw.min(w - x),
                src_h: ph.min(h - y),
                col,
                row,
            });
        }
    }
    Ok(Plan {
        pages,
        cols,
        rows,
        turned: false,
    })
}

/// A page ready for a file: the printed piece and where it sits on the
/// page, inches from the page's top-left corner.
pub struct PageImage {
    pub image: RgbImage,
    pub dpi: u32,
    pub x_in: f32,
    pub y_in: f32,
}

impl PageImage {
    /// The printed piece's physical size, inches.
    pub fn size_in(&self) -> (f32, f32) {
        (
            self.image.width() as f32 / self.dpi as f32,
            self.image.height() as f32 / self.dpi as f32,
        )
    }
}

/// The output transform for a setup (`None` without a profile).
pub fn output_transform(setup: &PageSetup) -> Result<Option<RgbOutput>, ColorError> {
    setup
        .output
        .as_ref()
        .map(|(icc, intent)| RgbOutput::new(icc, *intent))
        .transpose()
}

/// Render page `page` of `plan`: clear → paper white, turned if the plan
/// turns, mirrored if the setup mirrors, then the output profile. `canvas`
/// must be at `setup.dpi`.
pub fn render_page(
    canvas: &Canvas,
    plan: &Plan,
    page: &Page,
    setup: &PageSetup,
    xf: Option<&RgbOutput>,
) -> PageImage {
    debug_assert_eq!(canvas.dpi, setup.dpi);
    let piece = crop(canvas, page.src_x, page.src_y, page.src_w, page.src_h).render();
    let mut rgb = RgbImage::new(piece.width(), piece.height());
    for (o, p) in rgb.pixels_mut().zip(piece.pixels()) {
        // The canvas is fully opaque or fully clear.
        o.0 = if p.0[3] == 0 {
            [255, 255, 255]
        } else {
            [p.0[0], p.0[1], p.0[2]]
        };
    }
    if plan.turned {
        rgb = imageops::rotate90(&rgb);
    }
    if setup.mirror {
        imageops::flip_horizontal_in_place(&mut rgb);
    }
    if let Some(xf) = xf {
        let row = rgb.width() as usize * 3;
        let buf: &mut [u8] = &mut rgb;
        crate::par::rows_mut(buf, row, |_, r| {
            let px: &mut [[u8; 3]] = bytemuck_rgb(r);
            xf.apply(px);
        });
    }
    let (page_w, _) = setup.paper.size_in();
    let w_in = rgb.width() as f32 / setup.dpi as f32;
    // Mirrored, the content mirrors with the page: it sits at the right.
    let x_in = if setup.mirror {
        page_w - setup.margin_in - w_in
    } else {
        setup.margin_in
    };
    PageImage {
        image: rgb,
        dpi: setup.dpi,
        x_in,
        y_in: setup.margin_in,
    }
}

/// `r` (RGB bytes) as pixels, without unsafe code.
fn bytemuck_rgb(r: &mut [u8]) -> &mut [[u8; 3]] {
    let (px, rest) = r.as_chunks_mut::<3>();
    debug_assert!(rest.is_empty());
    px
}

/// The piece `x, y, w, h` of a canvas, as a canvas of its own.
pub fn crop(c: &Canvas, x: u32, y: u32, w: u32, h: u32) -> Canvas {
    let mut out = Canvas::new(w, h, c.dpi);
    out.threshold = c.threshold;
    for p in &c.items {
        let mut q = p.clone();
        q.x -= x as i64;
        q.y -= y as i64;
        if q.x < w as i64 && q.y < h as i64 && q.x + q.w as i64 > 0 && q.y + q.h as i64 > 0 {
            out.items.push(q);
        }
    }
    out
}

/// Lay out and render every page, one in memory at a time:
/// `f(index, page)`.
pub fn each_page(
    canvas: &Canvas,
    setup: &PageSetup,
    mut f: impl FnMut(usize, &PageImage) -> Result<(), String>,
) -> Result<usize, String> {
    if canvas.dpi != setup.dpi {
        return Err(format!(
            "the canvas is at {} dpi and the page setup at {}",
            canvas.dpi, setup.dpi
        ));
    }
    let plan = plan(canvas.width, canvas.height, setup).map_err(|e| e.to_string())?;
    let xf = output_transform(setup).map_err(|e| e.to_string())?;
    for (i, page) in plan.pages.iter().enumerate() {
        let img = render_page(canvas, &plan, page, setup, xf.as_ref());
        f(i, &img)?;
    }
    Ok(plan.pages.len())
}

/// A small picture of each page of `plan` (made at `setup.dpi`): white
/// paper, a gray line around the printable area, and the page's piece where
/// it lands, turned and mirrored as it prints (no output profile). `lo` is
/// the same artwork as a canvas at `lo.dpi` (a low resolution, 12 to 30).
pub fn thumbnails(plan: &Plan, lo: &Canvas, setup: &PageSetup) -> Vec<RgbImage> {
    let d = lo.dpi.max(1);
    let k = d as f64 / setup.dpi.max(1) as f64;
    let sc = |v: u32| (v as f64 * k).round() as u32;
    let small = PageSetup {
        dpi: d,
        output: None,
        ..setup.clone()
    };
    let (pw, ph) = setup.paper.size_in();
    let (tw, th) = (
        ((pw * d as f32).round() as u32).max(1),
        ((ph * d as f32).round() as u32).max(1),
    );
    let m = (setup.margin_in * d as f32).round() as u32;
    plan.pages
        .iter()
        .map(|g| {
            let mut out = RgbImage::from_pixel(tw, th, image::Rgb([255, 255, 255]));
            let piece = Page {
                src_x: sc(g.src_x),
                src_y: sc(g.src_y),
                src_w: sc(g.src_w).max(1),
                src_h: sc(g.src_h).max(1),
                ..*g
            };
            let img = render_page(lo, plan, &piece, &small, None);
            let (x0, y0) = (
                (img.x_in * d as f32).round() as i64,
                (img.y_in * d as f32).round() as i64,
            );
            imageops::replace(&mut out, &img.image, x0, y0);
            // The printable area's edge.
            let edge = image::Rgb([190, 194, 200]);
            if m > 0 && tw > 2 * m && th > 2 * m {
                for x in m..tw - m {
                    out.put_pixel(x, m - 1, edge);
                    out.put_pixel(x, th - m, edge);
                }
                for y in m..th - m {
                    out.put_pixel(m - 1, y, edge);
                    out.put_pixel(tw - m, y, edge);
                }
            }
            out
        })
        .collect()
}

/// A rendered job's file.
#[derive(Debug, Clone, PartialEq)]
pub struct JobFiles {
    /// One PDF with every page, at the paper's exact size.
    pub pdf: PathBuf,
    pub pages: usize,
}

/// Lay out, render and write a job as `dir/stem.pdf`.
pub fn write_job(
    canvas: &Canvas,
    setup: &PageSetup,
    dir: &Path,
    stem: &str,
) -> Result<JobFiles, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join(format!("{stem}.pdf"));
    let f = std::fs::File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut w = pdf::Writer::new(io::BufWriter::new(f)).map_err(|e| e.to_string())?;
    let (pw, ph) = setup.paper.size_pt();
    let pages = each_page(canvas, setup, |_, img| {
        w.page(pw, ph, img).map_err(|e| e.to_string())
    })?;
    w.finish().map_err(|e| e.to_string())?;
    Ok(JobFiles { pdf: path, pages })
}

/// A ruler test: a `side_mm` square outline with 10 mm ticks and a 1 mm
/// cross at its center, at `dpi`, to measure that a print came out at 100%.
pub fn ruler_square(side_mm: f32, dpi: u32) -> Canvas {
    use image::{Rgba, RgbaImage};
    let px = |mm: f32| (mm as f64 / 25.4 * dpi as f64).round() as u32;
    let n = px(side_mm).max(8);
    let line = px(0.3).max(1);
    let tick = px(3.0).max(2);
    let mut img = RgbaImage::new(n, n);
    let black = Rgba([0, 0, 0, 255]);
    for y in 0..n {
        for x in 0..n {
            let edge = x < line || y < line || x >= n - line || y >= n - line;
            if edge {
                img.put_pixel(x, y, black);
            }
        }
    }
    // Ticks every 10 mm along the top and left edges.
    let mut mm = 10.0;
    while mm < side_mm - 0.01 {
        let t = px(mm).min(n - 1);
        for a in 0..tick {
            for b in 0..line {
                let c = (t + b).min(n - 1);
                img.put_pixel(c, a, black);
                img.put_pixel(a, c, black);
            }
        }
        mm += 10.0;
    }
    // A cross at the center.
    let c = n / 2;
    let arm = px(5.0);
    for d in 0..arm {
        for b in 0..line {
            img.put_pixel((c - arm / 2 + d).min(n - 1), (c + b).min(n - 1), black);
            img.put_pixel((c + b).min(n - 1), (c - arm / 2 + d).min(n - 1), black);
        }
    }
    let mut cv = Canvas::new(n, n, dpi);
    cv.items.push(crate::export::Placement {
        image: Arc::new(img),
        x: 0,
        y: 0,
        w: n,
        h: n,
        dots: false,
    });
    cv
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(paper: Paper) -> PageSetup {
        PageSetup {
            paper,
            ..PageSetup::sublimation()
        }
    }

    #[test]
    fn letter_printable_area_at_300_dpi() {
        // 8.5 − 0.24 = 8.26 in → 2478 px; 11 − 0.24 = 10.76 in → 3228 px.
        assert_eq!(setup(Paper::Letter).printable_px(), (2478, 3228));
    }

    #[test]
    fn content_that_fits_is_one_page_at_100_percent() {
        let p = plan(1200, 1200, &setup(Paper::Letter)).unwrap();
        assert_eq!(p.pages.len(), 1);
        assert!(!p.turned);
        assert_eq!((p.pages[0].src_w, p.pages[0].src_h), (1200, 1200));
    }

    #[test]
    fn wide_content_is_turned_not_scaled() {
        // 10 × 8 in at 300 dpi fits Letter only turned.
        let p = plan(3000, 2400, &setup(Paper::Letter)).unwrap();
        assert!(p.turned);
        assert_eq!(p.pages.len(), 1);
    }

    #[test]
    fn too_big_is_refused_unless_tiling() {
        let s = setup(Paper::Letter);
        let e = plan(4000, 4000, &s).unwrap_err();
        assert!(matches!(e, LayoutError::TooBig { .. }));
        assert!(e.to_string().contains("never scales"), "{e}");
        let t = PageSetup { tile: true, ..s };
        let p = plan(4000, 4000, &t).unwrap();
        assert_eq!((p.cols, p.rows), (2, 2));
        assert_eq!(p.pages.len(), 4);
        // The tiles cover the canvas exactly.
        let area: u64 = p
            .pages
            .iter()
            .map(|g| g.src_w as u64 * g.src_h as u64)
            .sum();
        assert_eq!(area, 4000 * 4000);
        assert_eq!(p.pages[3].src_x, 2478);
        assert_eq!(p.pages[3].src_w, 4000 - 2478);
    }

    #[test]
    fn rendered_pages_are_white_where_clear_and_mirrored() {
        use image::{Rgba, RgbaImage};
        // A red left half on a 100 × 50 px canvas.
        let mut img = RgbaImage::new(100, 50);
        for y in 0..50 {
            for x in 0..50 {
                img.put_pixel(x, y, Rgba([200, 10, 10, 255]));
            }
        }
        let mut c = Canvas::new(100, 50, 300);
        c.items.push(crate::export::Placement {
            image: Arc::new(img),
            x: 0,
            y: 0,
            w: 100,
            h: 50,
            dots: false,
        });
        let s = setup(Paper::Letter);
        let p = plan(100, 50, &s).unwrap();
        let pg = render_page(&c, &p, &p.pages[0], &s, None);
        assert_eq!(pg.image.dimensions(), (100, 50));
        // Mirrored: red is now on the right, white on the left.
        assert_eq!(pg.image.get_pixel(5, 5).0, [255, 255, 255]);
        assert_eq!(pg.image.get_pixel(95, 5).0, [200, 10, 10]);
        // And the piece sits against the right margin.
        assert!((pg.x_in - (8.5 - 0.12 - 100.0 / 300.0)).abs() < 1e-4);
        assert!((pg.y_in - 0.12).abs() < 1e-6);
        let flat = PageSetup {
            mirror: false,
            ..s.clone()
        };
        let pg = render_page(&c, &p, &p.pages[0], &flat, None);
        assert_eq!(pg.image.get_pixel(5, 5).0, [200, 10, 10]);
        assert!((pg.x_in - 0.12).abs() < 1e-6);
    }

    #[test]
    fn the_output_profile_changes_colors() {
        let icc = crate::color::Builtin::AdobeRgb.profile();
        let s = PageSetup {
            output: Some((icc, Intent::RelativeColorimetric)),
            ..setup(Paper::Letter)
        };
        let c = ruler_square(10.0, 300);
        let mut c2 = c.clone();
        // A saturated green fills the square.
        c2.items[0].image = Arc::new(image::RgbaImage::from_pixel(
            c.width,
            c.height,
            image::Rgba([0, 255, 0, 255]),
        ));
        let p = plan(c.width, c.height, &s).unwrap();
        let xf = output_transform(&s).unwrap();
        let pg = render_page(&c2, &p, &p.pages[0], &s, xf.as_ref());
        let g = pg.image.get_pixel(10, 10).0;
        assert_ne!(g, [0, 255, 0], "sRGB green is inside Adobe RGB");
        // A CMYK profile is refused.
        let cmyk =
            IccProfile::from_bytes(crate::color::synthetic::generic_cmyk_icc(), "cmyk").unwrap();
        assert!(RgbOutput::new(&cmyk, Intent::Perceptual).is_err());
    }

    #[test]
    fn a_100_mm_square_is_exactly_its_size() {
        for dpi in [300, 600, 720] {
            let c = ruler_square(100.0, dpi);
            let want = (100.0f64 / 25.4 * dpi as f64).round() as u32;
            assert_eq!((c.width, c.height), (want, want), "{dpi}");
        }
    }

    #[test]
    fn thumbnails_show_each_page_on_its_paper() {
        let s = PageSetup {
            tile: true,
            ..setup(Paper::Letter)
        };
        let c = ruler_square(250.0, 300);
        let p = plan(c.width, c.height, &s).unwrap();
        let lo = ruler_square(250.0, 20);
        let t = thumbnails(&p, &lo, &s);
        assert_eq!(t.len(), p.pages.len());
        assert_eq!(t[0].dimensions(), (170, 220));
        // Ink lands inside the printable area, none in the margin.
        assert_eq!(t[0].get_pixel(0, 0).0, [255, 255, 255]);
        assert!(t[0].pixels().any(|q| q.0 == [0, 0, 0]));
    }

    #[test]
    fn a_job_writes_a_pdf() {
        let dir = std::env::temp_dir().join(format!("opendtf-sysprint-{}", std::process::id()));
        let c = ruler_square(100.0, 300);
        let files = write_job(&c, &setup(Paper::Letter), &dir, "ruler").unwrap();
        assert_eq!(files.pages, 1);
        let pdf = std::fs::read(&files.pdf).unwrap();
        assert!(pdf.starts_with(b"%PDF-1.4"));
        let has = |n: &[u8]| pdf.windows(n.len()).any(|w| w == n);
        assert!(has(b"/MediaBox [0 0 612 792]"));
        // 1181 px at 300 dpi = 283.44 pt, mirrored against the right margin:
        // x = 612 − 8.64 − 283.44 = 319.92; y = 792 − 8.64 − 283.44 = 499.92.
        assert!(has(b"/Width 1181 /Height 1181"));
        assert!(has(b"283.44 0 0 283.44 319.92 499.92 cm"));
        // Another PDF reader opens it.
        #[cfg(feature = "pdf")]
        {
            let doc = hayro::hayro_syntax::Pdf::new(pdf.clone()).expect("hayro reads it");
            assert_eq!(doc.pages().len(), 1);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
