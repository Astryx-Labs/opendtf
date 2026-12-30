//! The OpenDTF profiling target: two 8 × 10 in pages at 360 ppi, our own
//! content, to fit a color conversion for a printer from its own prints.
//!
//! * **Page A, sRGB** (`target-a.png`): a 7 × 7 × 7 sRGB grid, a 21-step gray
//!   ramp, skin tones and memory colors, each patch twice (the second copy
//!   in reverse order, elsewhere on the page). Printed through the other
//!   driver (the look to match) at 100 %, no scaling.
//! * **Page B, ink** (`target-b.prn`, for an `epson-escp` printer): raw ink
//!   tones, the color conversion off and the profile's tone curves on: C, M
//!   and Y at 6 levels each (216), a K ramp, K over solids, single-ink and
//!   two-ink ramps, each twice. Printed by OpenDTF.
//!
//! Both pages have solid fiducials in the corners (the top-left one doubled
//! to show the orientation), small row and column numbers, and the same
//! grid. `patches.json` lists every patch (page, grid cell, rectangle in
//! page pixels, value) for the measuring tools.
//!
//!     cargo run --release -p opendtf-rip --example proftarget -- <out dir>
//!
//! Writes target-a.png, target-b.prn, target-b-preview.png and patches.json.
//!
//! With `raw` after the out dir, page B is **B2**: the tone curves off (the
//! inks' full range) and C, M, Y at 7 levels spaced for the strong inks (0,
//! 5, 12, 25, 45, 70, 100 %), patches over 240 % total ink left out; it
//! writes target-b2.prn, target-b2-preview.png and patches-b2.json.

use image::{Rgba, RgbaImage};
use opendtf_protocol::escp::{ET2800, JobInfo, Placement, check, check_profile, encode};
use opendtf_protocol::job::{JOB_HEADER_LEN, Job, JobHeader};
use opendtf_rip::Plane;
use opendtf_rip::halftone::diffuse;
use opendtf_rip::job::THREE_DROPS;

const PPI: u32 = 360;
const W: u32 = 8 * PPI;
const H: u32 = 10 * PPI;
/// The grid: 27 columns × 33 rows of 96 px cells (0.267 in), patches 84 px
/// (5.9 mm), from (LEFT, TOP).
const CELL: u32 = 96;
const PATCH: u32 = 84;
const COLS: u32 = 27;
const ROWS: u32 = 33;
const LEFT: u32 = 144;
const TOP: u32 = 264;
/// Page B2's total ink limit, in tone units (240 % of 255).
const MAX_RAW_INK: u32 = 612;
/// Fiducials: 0.25 in solid squares.
const FID: u32 = 90;

/// A patch's value: sRGB (page A) or ink tones K C M Y 0..=255 (page B).
#[derive(Clone, Copy)]
enum Value {
    Rgb([u8; 3]),
    Ink([u8; 4]),
}

fn glyph(c: char) -> [u8; 7] {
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
        'A' => [0x0e, 0x11, 0x11, 0x1f, 0x11, 0x11, 0x11],
        'B' => [0x1e, 0x11, 0x11, 0x1e, 0x11, 0x11, 0x1e],
        'C' => [0x0e, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0e],
        'D' => [0x1e, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1e],
        'E' => [0x1f, 0x10, 0x10, 0x1e, 0x10, 0x10, 0x1f],
        'F' => [0x1f, 0x10, 0x10, 0x1e, 0x10, 0x10, 0x10],
        'G' => [0x0e, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0f],
        'I' => [0x0e, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0e],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1f],
        'M' => [0x11, 0x1b, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0e, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0e],
        'P' => [0x1e, 0x11, 0x11, 0x1e, 0x10, 0x10, 0x10],
        'R' => [0x1e, 0x11, 0x11, 0x1e, 0x14, 0x12, 0x11],
        'S' => [0x0f, 0x10, 0x10, 0x0e, 0x01, 0x01, 0x1e],
        'T' => [0x1f, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0e],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0a, 0x04],
        'Y' => [0x11, 0x11, 0x0a, 0x04, 0x04, 0x04, 0x04],
        '-' => [0x00, 0x00, 0x00, 0x1f, 0x00, 0x00, 0x00],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x08],
        _ => [0; 7],
    }
}

/// Is the text `t` (dot size `s`) inked at (x, y), drawn from (x0, y0)?
fn text_at(t: &str, s: u32, x0: u32, y0: u32, x: u32, y: u32) -> bool {
    if x < x0 || y < y0 || y >= y0 + 7 * s {
        return false;
    }
    let (gx, gy) = ((x - x0) / s, (y - y0) / s);
    let (i, col) = ((gx / 6) as usize, gx % 6);
    match t.chars().nth(i) {
        Some(c) if col < 5 => glyph(c)[gy as usize] & (0x10 >> col) != 0,
        _ => false,
    }
}

/// The patches of a page, in order, before the repeat.
fn page_a() -> Vec<Value> {
    let lv = |i: u32| (i * 255 / 6) as u8;
    let mut v = Vec::new();
    for r in 0..7 {
        for g in 0..7 {
            for b in 0..7 {
                v.push(Value::Rgb([lv(r), lv(g), lv(b)]));
            }
        }
    }
    for k in 0..21 {
        let g = 255 - (k * 255 / 20) as u8;
        v.push(Value::Rgb([g, g, g]));
    }
    for c in [
        [255, 231, 214],
        [246, 214, 190],
        [236, 192, 160],
        [224, 172, 140],
        [210, 156, 122],
        [198, 134, 100],
        [170, 110, 80],
        [141, 85, 60],
        [110, 66, 46],
        [74, 46, 34],
    ] {
        v.push(Value::Rgb(c));
    }
    // Memory colors: sky, foliage, grass, ocean, brand-like reds, oranges,
    // purples, pastels.
    for c in [
        [135, 206, 235],
        [70, 130, 180],
        [34, 139, 34],
        [107, 142, 35],
        [124, 252, 0],
        [0, 105, 148],
        [220, 20, 60],
        [255, 69, 0],
        [255, 165, 0],
        [128, 0, 128],
        [147, 112, 219],
        [255, 192, 203],
        [173, 216, 230],
        [240, 230, 140],
        [139, 69, 19],
        [64, 64, 64],
    ] {
        v.push(Value::Rgb(c));
    }
    v
}

/// Page B's C, M and Y grid levels (tones): 6 even steps, or with `raw` 7
/// steps dense at the light end.
fn b_levels(raw: bool) -> Vec<u8> {
    if raw {
        [0u32, 5, 12, 25, 45, 70, 100]
            .iter()
            .map(|p| (p * 255 / 100) as u8)
            .collect()
    } else {
        (0..6u32).map(|i| (i * 255 / 5) as u8).collect()
    }
}

fn page_b(raw: bool) -> Vec<Value> {
    let levels = b_levels(raw);
    let lv = |i: usize| levels[i];
    let pct = |p: u32| (p * 255 / 100) as u8;
    let mut v = Vec::new();
    let n = levels.len();
    for c in 0..n {
        for m in 0..n {
            for y in 0..n {
                v.push(Value::Ink([0, lv(c), lv(m), lv(y)]));
            }
        }
    }
    // K ramp (the neutrals are K only).
    for k in 0..=20 {
        v.push(Value::Ink([pct(k * 5), 0, 0, 0]));
    }
    // Single-ink and two-ink ramps, 10–100 %.
    for p in (10..=100).step_by(10) {
        let t = pct(p);
        v.push(Value::Ink([0, t, 0, 0]));
        v.push(Value::Ink([0, 0, t, 0]));
        v.push(Value::Ink([0, 0, 0, t]));
        v.push(Value::Ink([0, t, t, 0]));
        v.push(Value::Ink([0, t, 0, t]));
        v.push(Value::Ink([0, 0, t, t]));
    }
    // K 25 % and 50 % over the solids C M Y R G B.
    for k in [64u8, 128] {
        for (c, m, y) in [
            (255, 0, 0),
            (0, 255, 0),
            (0, 0, 255),
            (0, 255, 255),
            (255, 0, 255),
            (255, 255, 0),
        ] {
            v.push(Value::Ink([k, c, m, y]));
        }
    }
    // B2 prints raw ink: nothing over 240 % in total (plain paper).
    if raw {
        v.retain(|p| match p {
            Value::Ink(t) => t.iter().map(|&x| x as u32).sum::<u32>() <= MAX_RAW_INK,
            Value::Rgb(_) => true,
        });
    }
    v
}

/// The cells the patches go to: every grid cell except those under the
/// fiducials; the second copy in reverse order from the end.
fn layout(n: usize) -> Vec<(u32, u32)> {
    let free: Vec<(u32, u32)> = (0..ROWS)
        .flat_map(|r| (0..COLS).map(move |c| (c, r)))
        .filter(|&(c, r)| (1..COLS - 1).contains(&c) || (1..ROWS - 1).contains(&r))
        .collect();
    assert!(
        2 * n <= free.len(),
        "{} patches, {} cells",
        2 * n,
        free.len()
    );
    let mut cells = free[..n].to_vec();
    cells.extend(free[free.len() - n..].iter().rev());
    cells
}

fn cell_rect((c, r): (u32, u32)) -> (u32, u32) {
    (
        LEFT + c * CELL + (CELL - PATCH) / 2,
        TOP + r * CELL + (CELL - PATCH) / 2,
    )
}

/// Fiducials and labels, black, at page pixel (x, y)?
fn marks(page: &str, x: u32, y: u32) -> bool {
    let fid = |fx: u32, fy: u32| x >= fx && x < fx + FID && y >= fy && y < fy + FID;
    let (x0, y0) = (LEFT - FID - 12, TOP - FID - 12);
    let (x1, y1) = (LEFT + COLS * CELL + 12, TOP + ROWS * CELL + 12);
    if fid(x0, y0) || fid(x0 + FID + 12, y0) || fid(x1, y0) || fid(x0, y1) || fid(x1, y1) {
        return true;
    }
    let title = format!("OPENDTF PROFILE TARGET {page} V1");
    if text_at(&title, 3, LEFT + 2 * FID, 60, x, y) {
        return true;
    }
    // Column numbers above, row numbers on the left.
    for c in (0..COLS).step_by(2) {
        if text_at(
            &format!("{}", c + 1),
            2,
            LEFT + c * CELL + 30,
            TOP - 22,
            x,
            y,
        ) {
            return true;
        }
    }
    for r in (0..ROWS).step_by(2) {
        if text_at(
            &format!("{}", r + 1),
            2,
            LEFT - 40,
            TOP + r * CELL + 40,
            x,
            y,
        ) {
            return true;
        }
    }
    false
}

fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("out dir"));
    let raw = std::env::args().nth(2).as_deref() == Some("raw");
    let (bname, bid) = if raw {
        ("B2", *b"OPENDTFTB2")
    } else {
        ("B", *b"OPENDTFTGB")
    };
    let suffix = if raw { "b2" } else { "b" };
    let a = page_a();
    let b = page_b(raw);
    let mut json = String::from("{\"ppi\": 360, \"patch\": 84, \"pages\": {\n");

    // Page A: an sRGB image, transparent where nothing is drawn.
    let ca = layout(a.len());
    let mut img = RgbaImage::new(W, H);
    for y in 0..H {
        for x in 0..W {
            if marks("A", x, y) {
                img.put_pixel(x, y, Rgba([0, 0, 0, 255]));
            }
        }
    }
    json += "\"A\": [";
    for (i, cell) in ca.iter().enumerate() {
        let Value::Rgb(c) = a[i % a.len()] else {
            unreachable!()
        };
        let (px, py) = cell_rect(*cell);
        for y in py..py + PATCH {
            for x in px..px + PATCH {
                img.put_pixel(x, y, Rgba([c[0], c[1], c[2], 255]));
            }
        }
        json += &format!(
            "{}{{\"i\": {}, \"cell\": [{}, {}], \"rect\": [{px}, {py}, {PATCH}, {PATCH}], \"rgb\": [{}, {}, {}]}}",
            if i > 0 { ",\n" } else { "\n" },
            i % a.len(),
            cell.0,
            cell.1,
            c[0],
            c[1],
            c[2]
        );
    }
    json += "],\n";
    let mut e = png::Encoder::new(
        std::io::BufWriter::new(std::fs::File::create(dir.join("target-a.png")).unwrap()),
        W,
        H,
    );
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    e.set_pixel_dims(Some(png::PixelDimensions {
        xppu: (PPI as f64 / 0.0254).round() as u32,
        yppu: (PPI as f64 / 0.0254).round() as u32,
        unit: png::Unit::Meter,
    }));
    e.write_header()
        .unwrap()
        .write_image_data(img.as_raw())
        .unwrap();

    // Page B: ink tones, the profile's curves on, then three-drop screening.
    let prof = check_profile(ET2800).unwrap();
    let color = prof
        .file
        .color
        .clone()
        .expect("the profile's [color] curves");
    // B2: the curves off.
    let tables: [[u8; 256]; 4] = std::array::from_fn(|ch| {
        if raw {
            opendtf_rip::halftone::IDENTITY
        } else {
            color.table(ch)
        }
    });
    let cb = layout(b.len());
    let mut planes: [Plane; 4] = std::array::from_fn(|_| Plane::new(W as usize, H as usize));
    for y in 0..H {
        for x in 0..W {
            if marks(bname, x, y) {
                planes[0].data[(y * W + x) as usize] = 255;
            }
        }
    }
    json += "\"B\": [";
    for (i, cell) in cb.iter().enumerate() {
        let Value::Ink(k) = b[i % b.len()] else {
            unreachable!()
        };
        let (px, py) = cell_rect(*cell);
        for (ch, p) in planes.iter_mut().enumerate() {
            for y in py..py + PATCH {
                for x in px..px + PATCH {
                    p.data[(y * W + x) as usize] = k[ch];
                }
            }
        }
        json += &format!(
            "{}{{\"i\": {}, \"cell\": [{}, {}], \"rect\": [{px}, {py}, {PATCH}, {PATCH}], \"kcmy\": [{}, {}, {}, {}]}}",
            if i > 0 { ",\n" } else { "\n" },
            i % b.len(),
            cell.0,
            cell.1,
            k[0],
            k[1],
            k[2],
            k[3]
        );
    }
    json += "]\n}}\n";
    let pj = if raw {
        "patches-b2.json"
    } else {
        "patches.json"
    };
    std::fs::write(
        dir.join(pj),
        json.replace("\"B\": [", &format!("\"{bname}\": [")),
    )
    .unwrap();
    // Curves, then screening; pack into a layer-A job (K C M Y W, 2 bits).
    let levels: Vec<Plane> = planes
        .iter()
        .enumerate()
        .map(|(ch, p)| {
            let mut t = p.clone();
            t.data.iter_mut().for_each(|v| *v = tables[ch][*v as usize]);
            diffuse(&t, &THREE_DROPS)
        })
        .collect();
    let row_bytes = JobHeader::row_bytes_for(W, 2);
    let hd = JobHeader {
        dpi_x: 360,
        dpi_y: 360,
        row_bytes,
        rows: H,
        width_px: W,
        width_m: (W as f64 / 360.0 * 0.0254) as f32,
        channels: 5,
        bits: 2,
        passes: 2,
        vsd: 1,
    };
    let mut la = vec![0u8; JOB_HEADER_LEN + hd.data_len() as usize];
    la[..JOB_HEADER_LEN].copy_from_slice(&hd.encode());
    for y in 0..H {
        for (ch, lv) in levels.iter().enumerate() {
            let start = JOB_HEADER_LEN + ((y * 5 + ch as u32) * row_bytes) as usize;
            for x in 0..W {
                let v = lv.data[(y * W + x) as usize] & 3;
                la[start + (x / 4) as usize] |= v << (6 - 2 * (x % 4));
            }
        }
    }
    let job = Job::parse(&la).unwrap();
    let info = JobInfo {
        time: (2026, 12, 30, 12, 0, 0),
        id: bid,
    };
    // On the paper like the test chart: 0.25 in from the left, 0.50 in from
    // the top.
    let bytes = encode(&job, Placement { x: 90, y: 180 }, &info, &prof).unwrap();
    let (s, d) = check(&bytes, &prof).expect("passes the checker");
    std::fs::write(dir.join(format!("target-{suffix}.prn")), &bytes).unwrap();
    // A preview of page B's decoded dots (each level a third of the ink).
    let pg = prof.page();
    let prev = RgbaImage::from_fn(W, H, |x, y| {
        let rx = x + 90 - pg.left_offset;
        let at = ((y + 180 + pg.top_offset) * d.width + rx) as usize;
        let v = |ch: usize| d.planes[ch][at] as f32 / 3.0;
        let (k, c, m, yy) = (v(0), v(1), v(2), v(3));
        let f = |i: f32| (255.0 * (1.0 - i) * (1.0 - k)) as u8;
        Rgba([f(c), f(m), f(yy), 255])
    });
    prev.save(dir.join(format!("target-{suffix}-preview.png")))
        .unwrap();
    eprintln!(
        "page A: {} patches ({} unique); page B: {} patches ({} unique), {} bytes, {} passes, {} bands",
        ca.len(),
        a.len(),
        cb.len(),
        b.len(),
        s.bytes,
        s.passes,
        s.bands
    );
}
