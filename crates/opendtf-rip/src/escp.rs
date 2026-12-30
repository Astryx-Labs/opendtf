//! The RIP side of the `epson-escp` backend: an artwork through the RIP
//! with the printer profile's color settings, three drop sizes at 360 ×
//! 360, then [`opendtf_protocol::escp::encode`]. With a `[color] lut` the
//! 3D conversion gives the final ink (exact neutrals K only); without one,
//! the plain conversion and the tone curves. Nothing here touches the
//! M1630 path: its jobs never set [`JobOptions::tone`] or [`JobOptions::lut`].

use image::RgbaImage;
use opendtf_protocol::escp::{EscpProfile, JobInfo, Placement, encode};
use opendtf_protocol::job::Job;

use crate::job::{BuiltinColor, CmykDrops, JobOptions, build_job};

/// The RIP options for this printer: `width_mm` wide, not mirrored (the
/// first prints are on paper, read from the front), the profile's color.
pub fn job_options(prof: &EscpProfile, width_mm: f32, mirror: bool) -> JobOptions {
    let color = prof.file.color.as_ref();
    let lut = color.and_then(|c| match (c.lut_size, &c.lut, &c.gray_k) {
        (Some(n), Some(nodes), Some(gk)) => {
            // The profile stores K C M Y per node, as ColorLut does.
            crate::lut::ColorLut::new(n as usize, nodes.clone(), gk, c.gray_cm.as_deref())
                .map(std::sync::Arc::new)
        }
        _ => None,
    });
    JobOptions {
        dpi_x: 360,
        dpi_y: 360,
        passes: 2,
        width_mm,
        mirror,
        gcr: color.map_or(1.0, |c| c.gcr),
        ink_limit: color.map_or(180, |c| c.ink_limit),
        // The profile's limits and curves decide the ink: no extra cap.
        dot_max: 1.0,
        cmyk_drops: CmykDrops::ThreeDrops,
        builtin_color: BuiltinColor::Naive,
        // The LUT's ink is final; the curves only go with the plain conversion.
        tone: if lut.is_some() {
            None
        } else {
            color.map(|c| std::array::from_fn(|ch| c.table(ch)))
        },
        lut,
        ..Default::default()
    }
}

/// The whole ESC/P2 job for `img`, `width_mm` wide, placed on the paper.
pub fn build(
    img: &RgbaImage,
    prof: &EscpProfile,
    width_mm: f32,
    at: Placement,
    info: &JobInfo,
) -> Result<Vec<u8>, String> {
    let layer_a = build_job(img, &job_options(prof, width_mm, false));
    let job = Job::parse(&layer_a).map_err(|e| e.to_string())?;
    encode(&job, at, info, prof)
}

/// The paper's printable edge for this printer, inches: its own left
/// margin (the hard limit).
pub fn margin_in(prof: &EscpProfile) -> f32 {
    prof.page().left_offset as f32 / 360.0
}

/// The paper's size, inches (as the profile has it).
pub fn paper_in(prof: &EscpProfile) -> [f32; 2] {
    let p = prof.page();
    [p.width as f32 / 360.0, p.length as f32 / 360.0]
}

/// The edges no ink reaches (left, top, right, bottom), inches.
pub fn margins_in(prof: &EscpProfile) -> [f32; 4] {
    prof.page().margins.map(|m| m as f32 / 360.0)
}

/// A sheet on the paper: `canvas` is the whole page at 360 dpi (the profile's
/// paper size) with the designs where they sit, mirrored or not. Ink in the
/// margins is clipped; nothing moves. The whole job, checked.
pub fn page_job(
    canvas: &crate::export::Canvas,
    prof: &EscpProfile,
    mirror: bool,
    info: &JobInfo,
) -> Result<(Vec<u8>, opendtf_protocol::escp::Summary), String> {
    let page = prof.page();
    if canvas.dpi != 360 || canvas.width != page.width || canvas.height != page.length {
        return Err(format!(
            "the sheet is {} × {} at {} dpi, not the {} × {} page at 360",
            canvas.width, canvas.height, canvas.dpi, page.width, page.length
        ));
    }
    let [ml, mt, mr, mb] = page.margins;
    let (w, h) = (page.width - ml - mr, page.length - mt - mb);
    // Mirrored, paper column x shows canvas column width − 1 − x.
    let src_x = if mirror { mr } else { ml };
    let piece = crate::sysprint::crop(canvas, src_x, mt, w, h).render();
    let mut rgba = RgbaImage::from_fn(w, h, |x, y| {
        let q = piece.get_pixel(x, y).0;
        if q[3] == 0 {
            image::Rgba([255, 255, 255, 255])
        } else {
            image::Rgba([q[0], q[1], q[2], 255])
        }
    });
    if mirror {
        image::imageops::flip_horizontal_in_place(&mut rgba);
    }
    let bytes = build(
        &rgba,
        prof,
        w as f32 / 360.0 * 25.4,
        Placement { x: ml, y: mt },
        info,
    )?;
    let (sum, _) = opendtf_protocol::escp::check(&bytes, prof)?;
    Ok((bytes, sum))
}

/// The test page: rulers along the top and left edges (a tick every
/// millimeter from the paper's edge, numbered every 10 mm), crosshairs at
/// 1 and 4 in, solid C M Y K R G B patches and a gray ramp, from 0.25 in to
/// 5.25 in each way. Returned as an sRGB image placed on the paper.
pub fn test_page() -> (image::RgbaImage, Placement) {
    const IN: u32 = 360;
    let (o, n) = (90u32, 1800u32);
    let mm = |m: u32| (m as f64 * 360.0 / 25.4).round() as u32;
    let glyph = |c: char| -> [u8; 7] {
        match c {
            '0' => [0x0e, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0e],
            '1' => [0x04, 0x0c, 0x04, 0x04, 0x04, 0x04, 0x0e],
            '2' => [0x0e, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1f],
            '3' => [0x1f, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0e],
            '4' => [0x02, 0x06, 0x0a, 0x12, 0x1f, 0x02, 0x02],
            '5' => [0x1f, 0x10, 0x1e, 0x01, 0x01, 0x11, 0x0e],
            '6' => [0x06, 0x08, 0x10, 0x1e, 0x11, 0x11, 0x0e],
            '7' => [0x1f, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
            '8' => [0x0e, 0x11, 0x11, 0x0e, 0x11, 0x11, 0x0e],
            '9' => [0x0e, 0x11, 0x11, 0x0f, 0x01, 0x02, 0x0c],
            _ => [0; 7],
        }
    };
    let text = |t: &str, x0: u32, y0: u32, x: u32, y: u32| -> bool {
        if y < y0 || y >= y0 + 14 || x < x0 {
            return false;
        }
        let (gx, gy) = ((x - x0) / 2, (y - y0) / 2);
        let (i, col) = ((gx / 6) as usize, gx % 6);
        matches!(t.chars().nth(i), Some(c) if col < 5 && glyph(c)[gy as usize] & (0x10 >> col) != 0)
    };
    let black = |x: u32, y: u32| -> bool {
        for c in [IN, 4 * IN] {
            if (c..c + 2).contains(&y) && x + IN / 4 >= c && x < c + IN / 4 {
                return true;
            }
            if (c..c + 2).contains(&x) && y + IN / 4 >= c && y < c + IN / 4 {
                return true;
            }
        }
        let (lo, hi) = (IN / 2, 5 * IN);
        if ((lo..hi).contains(&x) && (lo..lo + 2).contains(&y))
            || ((lo..hi).contains(&y) && (lo..lo + 2).contains(&x))
        {
            return true;
        }
        (15..=127u32).any(|m| {
            let at = mm(m);
            let len = if m % 10 == 0 {
                60
            } else if m % 5 == 0 {
                40
            } else {
                24
            };
            at < hi
                && (((at..at + 2).contains(&x) && (lo..lo + len).contains(&y))
                    || ((at..at + 2).contains(&y) && (lo..lo + len).contains(&x))
                    || (m % 10 == 0
                        && (text(
                            &m.to_string(),
                            at.saturating_sub(m.to_string().len() as u32 * 6),
                            lo + 66,
                            x,
                            y,
                        ) || text(&m.to_string(), lo + 66, at.saturating_sub(7), x, y))))
        })
    };
    // Patches: a row of solids and a gray ramp at 2 in, 0.4 in tall.
    const SOLIDS: [[u8; 3]; 7] = [
        [0, 255, 255],
        [255, 0, 255],
        [255, 255, 0],
        [0, 0, 0],
        [255, 0, 0],
        [0, 255, 0],
        [0, 0, 255],
    ];
    let patch = |x: u32, y: u32| -> Option<[u8; 3]> {
        let (px, py) = (x.checked_sub(IN + IN / 2)?, y.checked_sub(2 * IN)?);
        if py >= 144 {
            if (180..288).contains(&py) && px < 2700 - IN {
                let g = 255 - (px * 255 / (2700 - IN)).min(255) as u8;
                return Some([g, g, g]);
            }
            return None;
        }
        let i = (px / 162) as usize;
        (i < SOLIDS.len() && px % 162 < 144).then(|| SOLIDS[i])
    };
    let img = image::RgbaImage::from_fn(n, n, |x, y| {
        let (px, py) = (x + o, y + o);
        if black(px, py) {
            image::Rgba([0, 0, 0, 255])
        } else if let Some(c) = patch(px, py) {
            image::Rgba([c[0], c[1], c[2], 255])
        } else {
            image::Rgba([255, 255, 255, 255])
        }
    });
    (img, Placement { x: o, y: o })
}

/// The test page as a whole job.
pub fn test_page_job(prof: &EscpProfile, info: &JobInfo) -> Result<Vec<u8>, String> {
    let (img, at) = test_page();
    build(&img, prof, img.width() as f32 / 360.0 * 25.4, at, info)
}

#[cfg(test)]
mod tests {
    use super::*;
    use opendtf_protocol::escp::{ET2800, check, check_profile};

    fn info() -> JobInfo {
        JobInfo {
            time: (2026, 12, 29, 12, 0, 0),
            id: *b"OPENDTF003",
        }
    }

    /// A flat sRGB color, 0.5 in square, through the profile's options.
    fn dots(rgb: [u8; 3], prof: &EscpProfile) -> [[u64; 3]; 4] {
        let img = RgbaImage::from_pixel(180, 180, image::Rgba([rgb[0], rgb[1], rgb[2], 255]));
        let b = build(&img, prof, 12.7, Placement { x: 360, y: 360 }, &info()).unwrap();
        check(&b, prof).unwrap().0.levels
    }

    /// The profile's curves reach the screening: pure cyan prints Epson's
    /// light cyan (small drops only, about a quarter of the ink), and
    /// without a [color] section the tones are as before.
    #[test]
    fn the_profiles_curves_set_the_ink() {
        // The curves alone (the LUT taken out).
        let mut prof = check_profile(ET2800).unwrap();
        if let Some(c) = prof.file.color.as_mut() {
            (c.lut_size, c.lut, c.gray_k) = (None, None, None);
        }
        let curved = dots([0, 255, 255], &prof);
        let mut plain = prof.clone();
        plain.file.color = None;
        let raw = dots([0, 255, 255], &plain);
        // Without curves: all large cyan drops.
        assert_eq!(raw[1][0] + raw[1][1], 0);
        assert!(raw[1][2] > 30_000);
        // With them: no large or medium cyan, and much less ink.
        assert_eq!(curved[1][1] + curved[1][2], 0);
        let ink = |l: [u64; 3]| l[0] as f64 / 3.0 + l[1] as f64 * 2.0 / 3.0 + l[2] as f64;
        let share = ink(curved[1]) / ink(raw[1]);
        assert!((0.18..0.28).contains(&share), "{share}");
        // K-only black stays full.
        assert_eq!(dots([0, 0, 0], &prof)[0], dots([0, 0, 0], &plain)[0]);
    }

    /// With the profile's LUT: black and near-black print K only, mid gray K
    /// plus a touch of cyan, blue gets mostly cyan (Epson's look, not the plain
    /// conversion's equal C + M), and no node goes over the ink limit.
    #[test]
    fn the_profiles_lut_sets_the_ink() {
        let prof = check_profile(ET2800).unwrap();
        let o = job_options(&prof, 10.0, false);
        assert!(o.lut.is_some() && o.tone.is_none());
        let ink = |l: [u64; 3]| l[0] as f64 / 3.0 + l[1] as f64 * 2.0 / 3.0 + l[2] as f64;
        let black = dots([0, 0, 0], &prof);
        assert!(black[0][2] > 30_000);
        let gray = dots([128, 128, 128], &prof);
        let dark = dots([20, 20, 20], &prof);
        assert!(
            black[1..].iter().all(|l| *l == [0, 0, 0]),
            "black: no color ink"
        );
        assert!(
            dark[1..].iter().all(|l| *l == [0, 0, 0]),
            "near-black: K only"
        );
        // Mid gray: K plus a touch of cyan (to print neutral: under 6 % of
        // the patch area in large-drop ink), no M or Y.
        assert!(
            ink(gray[1]) > 0.0 && ink(gray[1]) < 0.06 * 180.0 * 180.0,
            "{gray:?}"
        );
        assert!(gray[2..].iter().all(|l| *l == [0, 0, 0]));
        let blue = dots([0, 0, 255], &prof);
        assert!(
            ink(blue[1]) > 1.5 * ink(blue[2]),
            "cyan over magenta: {blue:?}"
        );
    }

    /// The test page as one checked page.
    #[test]
    fn the_test_page_makes_a_checked_job() {
        let prof = check_profile(ET2800).unwrap();
        let b = test_page_job(&prof, &info()).unwrap();
        let (s, _) = check(&b, &prof).unwrap();
        assert_eq!(s.pages, 1);
        // K reaches from 0.5 in; the color patches have C, M and Y.
        assert!(s.ink[0].is_some() && s.ink[1].is_some() && s.ink[3].is_some());
    }

    /// A design placed at (1.00, 1.00) in on Letter prints 1.00 in from the
    /// paper's left and top edges: raw column 360 − left_offset, raw row
    /// 360 + top_offset (the profile's paper-to-printer mapping). Mirrored,
    /// it lands 1.00 in from the right edge. Ink in the margins is clipped
    /// and the rest keeps its place; a canvas that isn't the page is refused.
    #[test]
    fn designs_print_where_they_sit_on_the_paper() {
        let prof = check_profile(ET2800).unwrap();
        let pg = prof.page().clone();
        let square = |x: i64, y: i64| {
            let mut c = crate::export::Canvas::new(pg.width, pg.length, 360);
            c.items.push(crate::export::Placement {
                image: std::sync::Arc::new(RgbaImage::from_pixel(
                    180,
                    180,
                    image::Rgba([0, 0, 0, 255]),
                )),
                x,
                y,
                w: 180,
                h: 180,
                dots: false,
            });
            c
        };
        // K's first and last inked raw column and row.
        let k_box = |bytes: &[u8]| {
            let (_, d) = check(bytes, &prof).unwrap();
            let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
            for y in 0..d.height {
                for x in 0..d.width {
                    if d.planes[0][(y * d.width + x) as usize] > 0 {
                        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
                    }
                }
            }
            (x0, y0, x1, y1)
        };
        let (b, _) = page_job(&square(360, 360), &prof, false, &info()).unwrap();
        let (x0, y0, x1, y1) = k_box(&b);
        assert_eq!((x0, y0), (360 - pg.left_offset, 360 + pg.top_offset));
        assert_eq!((x1 - x0 + 1, y1 - y0 + 1), (180, 180));
        // Mirrored: 1.00 in from the right edge.
        let (b, _) = page_job(&square(360, 360), &prof, true, &info()).unwrap();
        let (x0, _, x1, _) = k_box(&b);
        assert_eq!(x1 + pg.left_offset + 1, pg.width - 360);
        assert_eq!(x1 - x0 + 1, 180);
        // Half in the left margin: clipped at it, nothing moved.
        let (b, _) = page_job(&square(-90, 360), &prof, false, &info()).unwrap();
        let (x0, _, x1, _) = k_box(&b);
        assert_eq!(x0 + pg.left_offset, pg.margins[0]);
        assert_eq!(x1 + pg.left_offset + 1, 90);
        // Not the page: refused.
        let small = crate::export::Canvas::new(360, 360, 360);
        assert!(page_job(&small, &prof, false, &info()).is_err());
        // A4: the canvas is A4, and a design at (1.00, 1.00) in lands the
        // same way; near A4's bottom (past Letter's) too.
        let a4 = prof.with_paper("a4").unwrap();
        let pa = a4.page().clone();
        let on_a4 = |x: i64, y: i64| {
            let mut c = crate::export::Canvas::new(pa.width, pa.length, 360);
            c.items.push(crate::export::Placement {
                image: std::sync::Arc::new(RgbaImage::from_pixel(
                    180,
                    180,
                    image::Rgba([0, 0, 0, 255]),
                )),
                x,
                y,
                w: 180,
                h: 180,
                dots: false,
            });
            c
        };
        let k_box_a4 = |bytes: &[u8]| {
            let (_, d) = check(bytes, &a4).unwrap();
            let (mut x0, mut y0) = (u32::MAX, u32::MAX);
            for y in 0..d.height {
                for x in 0..d.width {
                    if d.planes[0][(y * d.width + x) as usize] > 0 {
                        (x0, y0) = (x0.min(x), y0.min(y));
                    }
                }
            }
            (x0, y0)
        };
        let (b, _) = page_job(&on_a4(360, 360), &a4, false, &info()).unwrap();
        assert_eq!(k_box_a4(&b), (360 - pa.left_offset, 360 + pa.top_offset));
        let (b, _) = page_job(&on_a4(360, 3900), &a4, false, &info()).unwrap();
        assert_eq!(k_box_a4(&b), (360 - pa.left_offset, 3900 + pa.top_offset));
        // A Letter canvas isn't an A4 page.
        assert!(page_job(&square(360, 360), &a4, false, &info()).is_err());
    }
}
