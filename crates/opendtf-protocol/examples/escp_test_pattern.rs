//! Dry run of the `epson-escp` backend: the 1 × 1 in test pattern as a
//! complete ESC/P2 job, written to a file and decoded back by the checker.
//! Nothing is sent anywhere.
//!
//! `cargo run -p opendtf-protocol --example escp_test_pattern -- <out dir> [test|calibration] [other job]`
//!
//! * `test`: the 1 × 1 in pattern (a K square, a label, C/M/Y bars in
//!   small / medium / large drops) 1 in from the paper's left and top.
//! * `calibration`: thin K lines to measure placement: crosshairs at 1.00
//!   and 4.00 in from the top and left edges, and rulers along the top and
//!   left (0.5–5 in, a tick every millimeter from the paper's edge, longer
//!   every 5 mm and numbered every 10 mm).
//!
//! Writes `<name>.prn` (the job), `<name>.txt` (the checker's summary),
//! `<name>-page.ppm` (the whole page at 1/4, paper edge in gray) and
//! `<name>-zoom.ppm`. With another job file, its summary goes to
//! `other.txt` for comparison.

use opendtf_protocol::escp::{
    CHANNELS, Decoded, ET2800, JobInfo, Placement, Summary, check, check_profile, encode,
};
use opendtf_protocol::job::{JOB_HEADER_LEN, Job, JobHeader};

/// 5 × 7 glyphs for the label.
fn glyph(c: char) -> [u8; 7] {
    match c {
        'O' => [0x0e, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0e],
        'P' => [0x1e, 0x11, 0x11, 0x1e, 0x10, 0x10, 0x10],
        'E' => [0x1f, 0x10, 0x10, 0x1e, 0x10, 0x10, 0x1f],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'D' => [0x1e, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1e],
        'T' => [0x1f, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'F' => [0x1f, 0x10, 0x10, 0x1e, 0x10, 0x10, 0x10],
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
}

/// The pattern's level for channel `ch` (K C M Y) at (x, y), 360 ppi, 1 in.
fn pattern(ch: usize, x: u32, y: u32) -> u8 {
    // K: a 0.5 in square at the top left, large drops.
    if ch == 0 && x < 180 && y < 180 {
        return 3;
    }
    // K: "OPENDTF" to the right of the square, 3 px dots.
    if ch == 0 && (195..360).contains(&x) && (70..91).contains(&y) {
        let (gx, gy) = ((x - 195) / 3, (y - 70) / 3);
        let (i, col) = ((gx / 6) as usize, gx % 6);
        if let Some(c) = "OPENDTF".chars().nth(i)
            && col < 5
            && glyph(c)[gy as usize] & (0x10 >> col) != 0
        {
            return 3;
        }
    }
    // C, M, Y bars below, 0.1 in tall, 0.1 in apart, each in thirds:
    // small, medium, large drops.
    let bar = |row: u32| y >= row && y < row + 36;
    let level = 1 + (x * 3 / 360) as u8;
    match ch {
        1 if bar(216) => level,
        2 if bar(270) => level,
        3 if bar(324) => level,
        _ => 0,
    }
}

/// The calibration page in paper units (1/360 in from the paper's left and
/// top edges): is (x, y) inked? K only, large drops.
fn calibration(x: u32, y: u32) -> bool {
    const IN: u32 = 360;
    let mm = |m: u32| (m as f64 * 360.0 / 25.4).round() as u32;
    let text = |s: &str, x0: u32, y0: u32| -> bool {
        // 5 × 7 glyphs at 2 units a dot, 12 units apart.
        if y < y0 || y >= y0 + 14 || x < x0 {
            return false;
        }
        let (gx, gy) = ((x - x0) / 2, (y - y0) / 2);
        let (i, col) = ((gx / 6) as usize, gx % 6);
        match s.chars().nth(i) {
            Some(c) if col < 5 => glyph(c)[gy as usize] & (0x10 >> col) != 0,
            _ => false,
        }
    };
    // Crosshairs: 2-unit lines whose top / left edge is exactly on the inch,
    // 0.5 in long each way.
    for c in [IN, 4 * IN] {
        if (c..c + 2).contains(&y) && x + IN / 4 >= c && x < c + IN / 4 {
            return true;
        }
        if (c..c + 2).contains(&x) && y + IN / 4 >= c && y < c + IN / 4 {
            return true;
        }
    }
    let (lo, hi) = (IN / 2, 5 * IN);
    // Rulers: a 2-unit baseline at 0.5 in, along the top and the left.
    if (lo..hi).contains(&x) && (lo..lo + 2).contains(&y) {
        return true;
    }
    if (lo..hi).contains(&y) && (lo..lo + 2).contains(&x) {
        return true;
    }
    // A tick every millimeter from the paper's edge (its left / top edge on
    // the millimeter), longer every 5 mm, numbered every 10 mm.
    for m in 15..=127u32 {
        let at = mm(m);
        if at >= hi {
            break;
        }
        let len = if m % 10 == 0 {
            60
        } else if m % 5 == 0 {
            40
        } else {
            24
        };
        if (at..at + 2).contains(&x) && (lo..lo + len).contains(&y) {
            return true;
        }
        if (at..at + 2).contains(&y) && (lo..lo + len).contains(&x) {
            return true;
        }
        if m % 10 == 0 {
            let n = m.to_string();
            let wpx = n.len() as u32 * 12;
            if text(&n, at.saturating_sub(wpx / 2), lo + 66) {
                return true;
            }
            if text(&n, lo + 66, at.saturating_sub(7)) {
                return true;
            }
        }
    }
    false
}

fn layer_a(w: u32, h: u32, f: impl Fn(usize, u32, u32) -> u8) -> Vec<u8> {
    let row_bytes = JobHeader::row_bytes_for(w, 2);
    let hd = JobHeader {
        dpi_x: 360,
        dpi_y: 360,
        row_bytes,
        rows: h,
        width_px: w,
        width_m: (w as f64 / 360.0 * 0.0254) as f32,
        channels: 5,
        bits: 2,
        passes: 2,
        vsd: 1,
    };
    let mut out = vec![0u8; JOB_HEADER_LEN + hd.data_len() as usize];
    out[..JOB_HEADER_LEN].copy_from_slice(&hd.encode());
    for y in 0..h {
        for ch in 0..4 {
            let start = JOB_HEADER_LEN + ((y * 5 + ch as u32) * row_bytes) as usize;
            for x in 0..w {
                out[start + (x / 4) as usize] |= f(ch, x, y) << (6 - 2 * (x % 4));
            }
        }
    }
    out
}

fn describe(s: &Summary, top_offset: u32, left_offset: u32) -> String {
    let mut t = format!(
        "bytes {}\npages {}\npasses {}\nbands {}\nfeeds {:?}\n",
        s.bytes, s.pages, s.passes, s.bands, s.feeds
    );
    for (ch, b) in s.ink.iter().enumerate() {
        let l = s.levels[ch];
        match b {
            Some((x0, y0, x1, y1)) => {
                t += &format!(
                    "{}: x {:.3}-{:.3} in, raw rows {y0}-{y1} (paper y {:.3}-{:.3} in), dots small {} medium {} large {}\n",
                    CHANNELS[ch],
                    (*x0 + left_offset) as f64 / 360.0,
                    (*x1 + 1 + left_offset) as f64 / 360.0,
                    (*y0 as f64 - top_offset as f64) / 360.0,
                    (*y1 as f64 + 1.0 - top_offset as f64) / 360.0,
                    l[0],
                    l[1],
                    l[2]
                )
            }
            None => t += &format!("{}: no ink\n", CHANNELS[ch]),
        }
    }
    t += "commands:\n";
    for c in &s.commands {
        t += &format!("  {c}\n");
    }
    t
}

/// The decoded dots as RGB (each level a third of the ink), the region
/// (x, y, w, h) of the raw grid, `scale` × larger.
fn ppm(
    d: &Decoded,
    (rx, ry, rw, rh): (u32, u32, u32, u32),
    scale: u32,
    step: u32,
    (left, top): (u32, u32),
) -> Vec<u8> {
    let (w, h) = (rw * scale / step, rh * scale / step);
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    for py in 0..h {
        for px in 0..w {
            // Paper position -> the decoded (raw) grid.
            let (x, y) = (rx + px * step / scale, ry + py * step / scale);
            let at = x
                .checked_sub(left)
                .filter(|&x| x < d.width)
                .map(|x| ((y + top) * d.width + x) as usize);
            let v =
                |ch: usize| at.and_then(|a| d.planes[ch].get(a).copied()).unwrap_or(0) as f32 / 3.0;
            let (k, c, m, yy) = (v(0), v(1), v(2), v(3));
            // The region's edge in gray (the paper's edge on the page view).
            if px == 0 || py == 0 || px + 1 == w || py + 1 == h {
                out.extend_from_slice(&[160, 160, 160]);
                continue;
            }
            for ink in [c, m, yy] {
                out.push((255.0 * (1.0 - ink) * (1.0 - k)) as u8);
            }
        }
    }
    out
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dir = std::path::PathBuf::from(args.get(1).expect("out dir"));
    let which = args.get(2).map(String::as_str).unwrap_or("test");
    let prof = check_profile(ET2800).unwrap();
    let (name, a, at, zoom) = match which {
        "calibration" => {
            // The page from 0.25 in to 5.25 in each way.
            let (o, n) = (90u32, 1800u32);
            let a = layer_a(n, n, |ch, x, y| {
                if ch == 0 && calibration(x + o, y + o) {
                    3
                } else {
                    0
                }
            });
            ("calibration", a, Placement { x: o, y: o }, (0, 0, 540, 540))
        }
        _ => (
            "test-pattern",
            layer_a(360, 360, pattern),
            // 1 in from the paper's left and top edges.
            Placement { x: 360, y: 360 },
            (342, 342, 396, 396),
        ),
    };
    let job = Job::parse(&a).unwrap();
    let info = JobInfo {
        time: (2026, 12, 29, 12, 0, 0),
        id: *b"OPENDTF001",
    };
    let bytes = encode(&job, at, &info, &prof).unwrap();
    std::fs::write(dir.join(format!("{name}.prn")), &bytes).unwrap();
    let (s, d) = check(&bytes, &prof).expect("our own job passes the checker");
    let pg = prof.page();
    let offs = (pg.left_offset, pg.top_offset);
    let text = describe(&s, pg.top_offset, pg.left_offset);
    std::fs::write(dir.join(format!("{name}.txt")), &text).unwrap();
    // The whole page at 1/4 size (paper coordinates), and a close-up at 2×.
    let page = (0, 0, pg.width, pg.length);
    std::fs::write(
        dir.join(format!("{name}-page.ppm")),
        ppm(&d, page, 1, 4, offs),
    )
    .unwrap();
    std::fs::write(
        dir.join(format!("{name}-zoom.ppm")),
        ppm(&d, zoom, 2, 1, offs),
    )
    .unwrap();
    println!("{text}");
    if let Some(other) = args.get(3) {
        let b = std::fs::read(other).unwrap();
        match check(&b, &prof) {
            Ok((s2, _)) => {
                let t2 = describe(&s2, pg.top_offset, pg.left_offset);
                std::fs::write(dir.join("other.txt"), t2).unwrap();
                println!("other job: passes the checker ({} bytes)", s2.bytes);
            }
            Err(e) => println!("other job: refused: {e}"),
        }
    }
}
