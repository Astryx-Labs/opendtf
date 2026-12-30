//! The `epson-escp` backend: OpenDTF's own ESC/P2 driver for Epson inkjets
//! (first the ET-2800 Series), from our own capture of the printer
//! (capture 020; our protocol notes, not vendor code or data).
//!
//! * [`encode`] turns a layer-A job ([`crate::job`], 2-bit K C M Y at
//!   360 × 360, our three-drop levels 0 / 1 / 2 / 3) into the whole ESC/P2
//!   job: the EJL reset and remote-mode set-up, the page set-up, the
//!   2-pass interleaved bands (feeds 3 / 113) with each color's head offset,
//!   2-bit dots in PackBits, then form feed and job end.
//! * [`check`] parses a job (ours or any) and refuses anything that isn't
//!   exactly one well-formed page inside the profile's bounds. Every send
//!   goes through it first.
//! * [`EscpProfile`] is the `backend = "epson-escp"` printer profile.
//! * [`parse_st2`] reads the printer's `@BDC ST2` status blocks.
//!
//! Units are 1/360 in throughout (the job sets `ESC ( U` to 1440/4 on every
//! axis). "Raw" rows and columns are the printer's coordinates; the
//! profile's `top_offset` and `left_offset` map paper positions to raw rows
//! and columns.

use serde::Deserialize;

use crate::job::{Job, pixel};
use crate::printers::Status;

/// The backend id in a profile's `[printer] backend`.
pub const BACKEND: &str = "epson-escp";

/// Channel order of the layer-A job: K C M Y (W unused for now).
pub const CHANNELS: [char; 4] = ['K', 'C', 'M', 'Y'];

// ── the profile ────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EscpProfileFile {
    pub printer: EscpPrinterSection,
    pub raster: RasterSection,
    pub head: HeadSection,
    pub weave: WeaveSection,
    pub page: PageSection,
    #[serde(default)]
    pub color: Option<ColorSection>,
    #[serde(default)]
    pub text: TextSection,
}

/// `[color]`: how sRGB becomes this printer's C M Y K, and the per-channel
/// tone curves applied to each channel's tone before screening (data
/// only; the RIP doesn't apply them yet).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColorSection {
    /// What this color set is for (the ink and how it was matched), shown
    /// in Details… › Color.
    #[serde(default)]
    pub name: String,
    /// `"naive"`: OpenDTF's plain conversion (1 − sRGB, gray replacement,
    /// total ink limit).
    pub conversion: String,
    /// Gray replacement, 0..=1.
    pub gcr: f32,
    /// Total ink limit, percent.
    pub ink_limit: u32,
    /// Tone curves, `[input, output]` tone pairs in 0..=1.
    pub curve_c: Vec<[f32; 2]>,
    pub curve_m: Vec<[f32; 2]>,
    pub curve_y: Vec<[f32; 2]>,
    pub curve_k: Vec<[f32; 2]>,
    /// A 3D conversion replacing the plain one (and the curves): sRGB →
    /// final K C M Y ink, `lut_size`³ nodes (red outermost, blue innermost)
    /// interpolated trilinearly.
    #[serde(default)]
    pub lut_size: Option<u32>,
    #[serde(default)]
    pub lut: Option<Vec<[f32; 4]>>,
    /// With the LUT: the K tone for each exact neutral (R = G = B) level.
    #[serde(default)]
    pub gray_k: Option<Vec<u8>>,
    /// With the LUT: the C and M tones added to each neutral level to print
    /// it neutral (none near black or at white). Absent: K only.
    #[serde(default)]
    pub gray_cm: Option<Vec<[u8; 2]>>,
}

impl ColorSection {
    /// The curves in K C M Y order.
    pub fn curves(&self) -> [&[[f32; 2]]; 4] {
        [&self.curve_k, &self.curve_c, &self.curve_m, &self.curve_y]
    }

    /// Channel `ch`'s (K C M Y) curve as a table over the 256 tones.
    pub fn table(&self, ch: usize) -> [u8; 256] {
        let pts = self.curves()[ch];
        std::array::from_fn(|i| {
            let v = i as f32 / 255.0;
            let y = match pts.windows(2).find(|w| v <= w[1][0]) {
                Some(w) => {
                    let ([x0, y0], [x1, y1]) = (w[0], w[1]);
                    y0 + (y1 - y0) * (v - x0) / (x1 - x0).max(1e-6)
                }
                None => pts.last().map_or(v, |p| p[1]),
            };
            (y * 255.0).round().clamp(0.0, 255.0) as u8
        })
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EscpPrinterSection {
    pub id: String,
    pub name: String,
    pub short_name: String,
    pub status: Status,
    pub backend: String,
    /// `"vvvv:pppp"`.
    pub usb: String,
    /// The name it announces on the network (mDNS / IPP).
    pub network_name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub tested_by: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RasterSection {
    pub dpi: u32,
    pub drops: u32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeadSection {
    /// Nozzles per color.
    pub nozzles: u32,
    /// Nozzle pitch in raw rows (1/360 in).
    pub nozzle_pitch: u32,
    /// Each color's row offset (K C M Y): a color's nozzle k on a pass at
    /// row p prints raw row `p + pitch·k − offset`.
    pub offsets: [u32; 4],
    /// The `ESC i` color codes (K C M Y).
    pub codes: [u8; 4],
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WeaveSection {
    /// The alternating feeds between passes, raw rows.
    pub feeds: [u32; 2],
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PageSection {
    /// The chosen paper's width and length, raw units (from [`Self::paper`]:
    /// the first, or [`EscpProfile::with_paper`]'s).
    #[serde(skip)]
    pub width: u32,
    #[serde(skip)]
    pub length: u32,
    /// The chosen paper's `ESC ( c` top and bottom (signed), raw rows.
    #[serde(skip)]
    pub top: i32,
    #[serde(skip)]
    pub bottom: i32,
    /// The papers this printer takes; the first is the default.
    pub paper: Vec<PaperSize>,
    /// A design at paper row y prints on raw row `y + top_offset`.
    pub top_offset: u32,
    /// Raw column 0 is this far in from the paper's left edge (the printer's
    /// own left margin): a design at paper column x goes to raw column
    /// `x − left_offset`, and nothing prints closer to the edge.
    pub left_offset: u32,
    /// The paper's edges no ink reaches, raw units: left, top, right,
    /// bottom. The left is at least `left_offset`.
    pub margins: [u32; 4],
    /// The largest job the checker lets through, bytes.
    pub max_job_bytes: u64,
}

/// One paper size, raw units (1/360 in).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaperSize {
    pub id: String,
    pub name: String,
    pub width: u32,
    pub length: u32,
    /// `ESC ( c` top and bottom (signed), raw rows.
    pub top: i32,
    pub bottom: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextSection {
    #[serde(default)]
    pub status: String,
}

/// A checked `epson-escp` profile.
#[derive(Debug, Clone, PartialEq)]
pub struct EscpProfile {
    pub id: String,
    pub name: String,
    pub status: Status,
    pub usb: (u16, u16),
    pub network_name: String,
    pub file: EscpProfileFile,
}

impl EscpProfile {
    pub fn head(&self) -> &HeadSection {
        &self.file.head
    }
    /// The papers this printer takes (the first is the default).
    pub fn papers(&self) -> &[PaperSize] {
        &self.file.page.paper
    }

    /// The chosen paper.
    pub fn paper(&self) -> &PaperSize {
        let p = &self.file.page;
        p.paper
            .iter()
            .find(|q| q.width == p.width && q.length == p.length)
            .unwrap_or(&p.paper[0])
    }

    /// This profile on paper `id` (one of [`Self::papers`]).
    pub fn with_paper(&self, id: &str) -> Option<EscpProfile> {
        let q = self.papers().iter().find(|q| q.id == id)?.clone();
        let mut out = self.clone();
        let p = &mut out.file.page;
        (p.width, p.length, p.top, p.bottom) = (q.width, q.length, q.top, q.bottom);
        Some(out)
    }

    pub fn page(&self) -> &PageSection {
        &self.file.page
    }
}

/// The built-in ET-2800 Series profile.
pub const ET2800: &str = include_str!("../../../profiles/epson-et2800.toml");

/// Parse and check a profile; the errors say what's wrong.
pub fn check_profile(text: &str) -> Result<EscpProfile, Vec<String>> {
    let f: EscpProfileFile = toml::from_str(text).map_err(|e| vec![e.to_string()])?;
    let mut errs = Vec::new();
    if f.printer.backend != BACKEND {
        errs.push(format!("printer.backend must be \"{BACKEND}\""));
    }
    let usb = f.printer.usb.split_once(':').and_then(|(v, p)| {
        Some((
            u16::from_str_radix(v, 16).ok()?,
            u16::from_str_radix(p, 16).ok()?,
        ))
    });
    if usb.is_none() {
        errs.push(format!(
            "printer.usb {:?}: use \"vvvv:pppp\"",
            f.printer.usb
        ));
    }
    if f.raster.dpi != 360 {
        errs.push(format!("raster.dpi {}: only 360 is decoded", f.raster.dpi));
    }
    if f.raster.drops != 3 {
        errs.push(format!(
            "raster.drops {}: only 3 is decoded",
            f.raster.drops
        ));
    }
    let h = &f.head;
    if !(1..=400).contains(&h.nozzles) || !(1..=8).contains(&h.nozzle_pitch) {
        errs.push("head.nozzles 1..=400, head.nozzle_pitch 1..=8".into());
    }
    if h.offsets.iter().any(|&o| o > 2_000) {
        errs.push("head.offsets: at most 2000".into());
    }
    if h.codes.iter().any(|&c| c > 0x7f) {
        errs.push("head.codes: 0..=127".into());
    }
    if f.weave.feeds.iter().any(|&d| d == 0 || d > 2_000) {
        errs.push("weave.feeds: 1..=2000".into());
    }
    let p = &f.page;
    if p.paper.is_empty() {
        errs.push("page.paper: at least one".into());
    }
    for (k, q) in p.paper.iter().enumerate() {
        if q.id.is_empty() || p.paper[..k].iter().any(|o| o.id == q.id) {
            errs.push(format!("page.paper {:?}: ids must be set and unique", q.id));
        }
        if !(1..=8_000).contains(&q.width) || !(1..=20_000).contains(&q.length) {
            errs.push(format!(
                "page.paper {:?}: width 1..=8000, length 1..=20000",
                q.id
            ));
        }
        if q.bottom <= q.top || q.bottom < q.length as i32 {
            errs.push(format!(
                "page.paper {:?}: bottom below the paper's end",
                q.id
            ));
        }
        if p.margins[0] + p.margins[2] >= q.width || p.margins[1] + p.margins[3] >= q.length {
            errs.push(format!("page.paper {:?}: the margins don't fit it", q.id));
        }
    }
    if p.top_offset > 2_000 || p.left_offset > 1_000 {
        errs.push("page: top_offset over 2000 or left_offset over 1000".into());
    }
    if p.margins[0] < p.left_offset || p.margins.iter().any(|&m| m > 1_000) {
        errs.push("page.margins: left at least left_offset, each at most 1000".into());
    }
    if !(1..=256 << 20).contains(&p.max_job_bytes) {
        errs.push("page.max_job_bytes 1..=256 MB".into());
    }
    if let Some(c) = &f.color {
        if c.conversion != "naive" {
            errs.push(format!(
                "color.conversion {:?}: only \"naive\"",
                c.conversion
            ));
        }
        if !(0.0..=1.0).contains(&c.gcr) || !(100..=400).contains(&c.ink_limit) {
            errs.push("color.gcr 0..=1, color.ink_limit 100..=400".into());
        }
        match (c.lut_size, &c.lut, &c.gray_k) {
            (None, None, None) => {}
            (Some(n), Some(lut), Some(gk)) => {
                let limit = c.ink_limit as f32 / 100.0 + 0.01;
                if !(2..=33).contains(&n) || lut.len() != (n * n * n) as usize {
                    errs.push(format!(
                        "color.lut: {} nodes for lut_size {n} (2..=33)",
                        lut.len()
                    ));
                }
                if lut.iter().any(|v| {
                    v.iter().any(|x| !(0.0..=1.0).contains(x)) || v.iter().sum::<f32>() > limit
                }) {
                    errs.push("color.lut: each value 0..=1, each node within the ink limit".into());
                }
                if gk.len() != 256 || gk.windows(2).any(|w| w[1] > w[0]) || gk[255] != 0 {
                    errs.push("color.gray_k: 256 tones, never rising, 0 for white".into());
                }
                if let Some(cm) = &c.gray_cm {
                    // A touch only: at most 10 %, none for black or white.
                    let ok = cm.len() == 256
                        && cm.iter().all(|v| v[0] <= 26 && v[1] <= 26)
                        && cm[0] == [0, 0]
                        && cm[255] == [0, 0];
                    if !ok {
                        errs.push(
                            "color.gray_cm: 256 [C, M] pairs, each at most 26, none for black or white"
                                .into(),
                        );
                    }
                }
            }
            _ => errs.push("color: lut_size, lut and gray_k go together".into()),
        }
        for (name, pts) in ["K", "C", "M", "Y"].iter().zip(c.curves()) {
            // From (0, 0) to input 1, inputs rising, outputs never falling.
            let ok = (2..=64).contains(&pts.len())
                && pts[0] == [0.0, 0.0]
                && pts.last().is_some_and(|p| p[0] == 1.0)
                && pts.iter().all(|p| (0.0..=1.0).contains(&p[1]))
                && pts
                    .windows(2)
                    .all(|w| w[1][0] > w[0][0] && w[1][1] >= w[0][1]);
            if !ok {
                errs.push(format!(
                    "color.curve_{}: 2..=64 points from [0, 0] to input 1, rising inputs, outputs 0..=1 never falling",
                    name.to_lowercase()
                ));
            }
        }
    }
    if !errs.is_empty() {
        return Err(errs);
    }
    let mut f = f;
    let q = f.page.paper[0].clone();
    let pg = &mut f.page;
    (pg.width, pg.length, pg.top, pg.bottom) = (q.width, q.length, q.top, q.bottom);
    Ok(EscpProfile {
        id: f.printer.id.clone(),
        name: f.printer.name.clone(),
        status: f.printer.status,
        usb: usb.unwrap_or_default(),
        network_name: f.printer.network_name.clone(),
        file: f,
    })
}

// ── the encoder ────────────────────────────────────────────────────────

/// What goes on the page: a layer-A job placed with its top-left corner
/// at (`x`, `y`) on the paper, raw units from the paper's left and top edges.
pub struct Placement {
    pub x: u32,
    pub y: u32,
}

/// The job's per-run values.
pub struct JobInfo {
    /// Local time: year, month, day, hour, minute, second.
    pub time: (u16, u8, u8, u8, u8, u8),
    /// The job id the printer reports back in its status while printing.
    pub id: [u8; 10],
}

const EJL_PREAMBLE: &[u8] = b"\x00\x00\x00\x1b\x01@EJL 1284.4\n@EJL     \n";

fn esc_paren(out: &mut Vec<u8>, c: u8, data: &[u8]) {
    out.extend_from_slice(&[0x1b, b'(', c]);
    out.extend_from_slice(&(data.len() as u16).to_le_bytes());
    out.extend_from_slice(data);
}

fn remote(out: &mut Vec<u8>, cmds: &[(&[u8; 2], &[u8])]) {
    esc_paren(out, b'R', b"\x00REMOTE1");
    for (name, data) in cmds {
        out.extend_from_slice(*name);
        out.extend_from_slice(&(data.len() as u16).to_le_bytes());
        out.extend_from_slice(data);
    }
    out.extend_from_slice(&[0x1b, 0, 0, 0]);
}

fn ti(t: (u16, u8, u8, u8, u8, u8)) -> [u8; 8] {
    let y = t.0.to_be_bytes();
    [0, y[0], y[1], t.1, t.2, t.3, t.4, t.5]
}

/// TIFF PackBits of one line.
pub fn packbits(src: &[u8], out: &mut Vec<u8>) {
    let mut i = 0;
    while i < src.len() {
        // A run of 3 or more repeats.
        let mut r = 1;
        while i + r < src.len() && src[i + r] == src[i] && r < 128 {
            r += 1;
        }
        if r >= 3 {
            out.push((257 - r) as u8);
            out.push(src[i]);
            i += r;
            continue;
        }
        // Literals until the next run of 3 (or 128 bytes).
        let start = i;
        while i < src.len() && i - start < 128 {
            if i + 2 < src.len() && src[i] == src[i + 1] && src[i] == src[i + 2] {
                break;
            }
            i += 1;
        }
        out.push((i - start - 1) as u8);
        out.extend_from_slice(&src[start..i]);
    }
}

/// Undo [`packbits`] for exactly `need` bytes.
pub fn unpackbits(src: &[u8], need: usize) -> Result<(Vec<u8>, usize), String> {
    let mut out = Vec::with_capacity(need);
    let mut j = 0;
    while out.len() < need {
        let n = *src.get(j).ok_or("PackBits data ends early")?;
        if n < 128 {
            let k = n as usize + 1;
            let lit = src
                .get(j + 1..j + 1 + k)
                .ok_or("PackBits literal runs past the data")?;
            out.extend_from_slice(lit);
            j += 1 + k;
        } else if n == 128 {
            j += 1;
        } else {
            let b = *src.get(j + 1).ok_or("PackBits run runs past the data")?;
            out.extend(std::iter::repeat_n(b, 257 - n as usize));
            j += 2;
        }
    }
    if out.len() != need {
        return Err(format!(
            "PackBits gives {} bytes, expected {need}",
            out.len()
        ));
    }
    Ok((out, j))
}

/// The passes' raw rows (nozzle 0's row): from `first`, alternating the
/// profile's feeds, until every color's rows down to `last` are covered.
fn pass_rows(prof: &EscpProfile, first: i64, last: i64) -> Vec<i64> {
    let h = prof.head();
    let span = (h.nozzles as i64 - 1) * h.nozzle_pitch as i64;
    let max_off = *h.offsets.iter().max().unwrap_or(&0) as i64;
    let [a, b] = prof.file.weave.feeds;
    let mut rows = vec![first];
    let mut p = first;
    let mut k = 0;
    // Until the color with the largest offset has passed the last row.
    while p + span - max_off < last + 2 * (a + b) as i64 {
        p += if k % 2 == 0 { a } else { b } as i64;
        rows.push(p);
        k += 1;
    }
    rows
}

/// The whole ESC/P2 job for a layer-A job at 360 × 360 (2 bits, three
/// drops), placed on the paper. The layer-A job must be K C M Y (W) with
/// levels 0..=3.
pub fn encode(
    job: &Job,
    at: Placement,
    info: &JobInfo,
    prof: &EscpProfile,
) -> Result<Vec<u8>, String> {
    let hd = job.header;
    if hd.dpi_x != 360 || hd.dpi_y != 360 || hd.bits != 2 || hd.channels < 4 {
        return Err(format!(
            "need a 360 × 360, 2-bit job with K C M Y; got {} × {}, {} bits, {} channels",
            hd.dpi_x, hd.dpi_y, hd.bits, hd.channels
        ));
    }
    let page = prof.page();
    let head = prof.head();
    let (w, h) = (hd.width_px, hd.rows);
    let Some(ax) = at.x.checked_sub(page.left_offset) else {
        return Err(format!(
            "the design starts {} from the paper's left edge, inside the printer's {} margin",
            at.x, page.left_offset
        ));
    };
    let [ml, mt, mr, mb] = page.margins;
    if at.x < ml || at.y < mt || at.x + w > page.width - mr || at.y + h > page.length - mb {
        return Err(format!(
            "the design ({w} × {h} at {}, {}) reaches into the paper's margins",
            at.x, at.y
        ));
    }
    if at.x + w > page.width || at.y + h > page.length {
        return Err(format!(
            "the design ({w} × {h} at {}, {}) doesn't fit the {} × {} page",
            at.x, at.y, page.width, page.length
        ));
    }
    let top = (at.y + page.top_offset) as i64;
    let mut out = Vec::new();

    // A. Job start: reset, remote mode (clock, job start and id), padding.
    out.extend_from_slice(EJL_PREAMBLE);
    out.extend_from_slice(b"\x1b@\x1b@");
    let t = ti(info.time);
    let mut jh = vec![0u8, 1];
    jh.extend_from_slice(&info.id);
    remote(
        &mut out,
        &[
            (b"TI", &t),
            (b"US", &[0, 8, 0]),
            (b"JS", &[0, 0, 0, 0]),
            (b"JH", &jh),
            (b"HD", &[0, 3, 2]),
        ],
    );
    for _ in 0..2 {
        esc_paren(&mut out, b'd', &[0u8; 0x7fff]);
    }

    // B. The page: reset, remote set-up, page set-up.
    out.extend_from_slice(EJL_PREAMBLE);
    out.extend_from_slice(b"\x1b@\x1b@");
    remote(
        &mut out,
        &[
            (b"TI", &t),
            (b"PM", &[0, 0]),
            (b"DP", &[0, 0]),
            (b"SN", &[0]),
            (b"MI", &[0, 1, 0, 1]),
            (b"US", &[0, 0, 1]),
            (b"US", &[0, 1, 0]),
            (b"US", &[0, 2, 0]),
            (b"US", &[0, 7, 0]),
            (b"US", &[0, 8, 0]),
            (b"FP", &[0, 0, 0]),
            (b"PP", &[0, 1, 0]),
        ],
    );
    esc_paren(&mut out, b'A', &[0; 9]);
    esc_paren(&mut out, b'G', &[1]);
    esc_paren(&mut out, b'U', &[4, 4, 4, 0xa0, 0x05]);
    out.extend_from_slice(&[0x1b, b'U', 0]);
    esc_paren(&mut out, b'i', &[0]);
    esc_paren(&mut out, b'C', &page.length.to_le_bytes());
    let mut c = page.top.to_le_bytes().to_vec();
    c.extend_from_slice(&page.bottom.to_le_bytes());
    esc_paren(&mut out, b'c', &c);
    let mut s = page.width.to_le_bytes().to_vec();
    s.extend_from_slice(&page.length.to_le_bytes());
    esc_paren(&mut out, b'S', &s);
    esc_paren(&mut out, b'K', &[0, 2]);
    esc_paren(&mut out, b'K', &[2, 2]);
    esc_paren(&mut out, b'D', &[0x40, 0x38, 0x50, 0x28]);
    esc_paren(&mut out, b'm', &[0x22]);
    esc_paren(&mut out, b'e', &[0, 0x14]);

    // Bands. Each raw row of each color goes to the first pass that
    // reaches it; rows before `top` and after the design are empty.
    let pitch = head.nozzle_pitch as i64;
    let n = head.nozzles as usize;
    let rows = pass_rows(prof, top - 4, top + h as i64 - 1);
    let mut done = vec![vec![false; h as usize]; 4];
    let mut at_row: i64 = 0;
    // Epson's band order: C, M, Y, K.
    const ORDER: [usize; 4] = [1, 2, 3, 0];
    for &p in &rows {
        let mut bands: Vec<(usize, u32, Vec<u8>)> = Vec::new();
        for &ch in &ORDER {
            let off = head.offsets[ch] as i64;
            // Image rows for nozzles 0..n, None where not this pass's.
            let mut lines: Vec<Option<u32>> = vec![None; n];
            let (mut x0, mut x1) = (u32::MAX, 0u32);
            for (k, line) in lines.iter_mut().enumerate() {
                let raw = p + pitch * k as i64 - off;
                let y = raw - top;
                if y < 0 || y >= h as i64 || done[ch][y as usize] {
                    continue;
                }
                done[ch][y as usize] = true;
                let src = job.row(ch as u32, y as u32);
                for x in 0..w {
                    if pixel(src, x, 2) != 0 {
                        x0 = x0.min(x);
                        x1 = x1.max(x);
                    }
                }
                *line = Some(y as u32);
            }
            if x0 > x1 {
                continue;
            }
            // Raw columns: start on a multiple of 16, a whole number of
            // byte pairs (as Epson's driver does).
            let rx0 = (ax + x0) / 16 * 16;
            let rx1 = ax + x1;
            let dots = (rx1 - rx0 + 1).div_ceil(8) * 8;
            let nb = dots / 4;
            let mut data = Vec::new();
            let mut line_buf = vec![0u8; nb as usize];
            for line in &lines {
                line_buf.fill(0);
                if let Some(y) = line {
                    let src = job.row(ch as u32, *y);
                    for d in 0..dots {
                        let rx = rx0 + d;
                        if rx < ax || rx - ax >= w {
                            continue;
                        }
                        let v = pixel(src, rx - ax, 2) & 3;
                        line_buf[(d / 4) as usize] |= v << (6 - 2 * (d % 4));
                    }
                }
                packbits(&line_buf, &mut data);
            }
            bands.push((ch, rx0, {
                let mut b = vec![head.codes[ch], 1, 2];
                b.extend_from_slice(&(nb as u16).to_le_bytes());
                b.extend_from_slice(&(n as u16).to_le_bytes());
                b.extend_from_slice(&data);
                b
            }));
        }
        if bands.is_empty() {
            continue;
        }
        let dy = p - at_row;
        if dy != 0 {
            esc_paren(&mut out, b'v', &(dy as i32).to_le_bytes());
            at_row = p;
        }
        for (_, rx0, b) in bands {
            esc_paren(&mut out, b'$', &rx0.to_le_bytes());
            out.extend_from_slice(&[0x1b, b'i']);
            out.extend_from_slice(&b);
            out.push(b'\r');
        }
    }
    if done.iter().any(|c| c.iter().any(|d| !d)) {
        return Err("the weave left rows unprinted".into());
    }

    // End: form feed, then load defaults and job end.
    out.push(0x0c);
    out.extend_from_slice(b"\x1b@");
    remote(&mut out, &[(b"LD", &[])]);
    out.extend_from_slice(b"\x1b@");
    remote(&mut out, &[(b"LD", &[]), (b"JE", &[0])]);
    Ok(out)
}

// ── the checker ────────────────────────────────────────────────────────

/// What a checked job does.
#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    pub bytes: usize,
    pub pages: usize,
    /// Passes that print (one `ESC ( v` position each).
    pub passes: usize,
    /// `ESC i` bands.
    pub bands: usize,
    /// Feeds between passes, in order.
    pub feeds: Vec<i32>,
    /// Inked bounds per channel K C M Y, raw units after the head offsets:
    /// (left, top, right, bottom), inclusive.
    pub ink: [Option<(u32, u32, u32, u32)>; 4],
    /// Dots per channel at levels 1, 2, 3.
    pub levels: [[u64; 3]; 4],
    /// The command sequence, with consecutive repeats folded (`ESC i ×4`).
    pub commands: Vec<String>,
    /// Byte offsets where a feed (`ESC ( v`) starts: places a send may stop
    /// between passes.
    pub cut_points: Vec<usize>,
    /// Byte offset of the form feed: from here the job ends the page
    /// (form feed, reset, job end).
    pub end_at: usize,
}

impl Summary {
    /// Where a send that was asked to stop at byte `sent` may stop: the
    /// next pass boundary at or after it (or the page's end).
    pub fn stop_at(&self, sent: usize) -> usize {
        self.cut_points
            .iter()
            .copied()
            .find(|&c| c >= sent)
            .unwrap_or(self.end_at)
            .min(self.end_at)
    }
}

/// The decoded page: each channel's levels on the raw grid, after the
/// head offsets (row-major, `width` × `height`).
pub struct Decoded {
    pub width: u32,
    pub height: u32,
    pub planes: [Vec<u8>; 4],
}

impl std::fmt::Debug for Decoded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Decoded({} × {})", self.width, self.height)
    }
}

fn le32(b: &[u8]) -> i32 {
    i32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

/// Parse a job and refuse anything that isn't exactly one well-formed page
/// within the profile's bounds. Also returns the decoded dots.
pub fn check(b: &[u8], prof: &EscpProfile) -> Result<(Summary, Decoded), String> {
    let page = prof.page();
    let head = prof.head();
    if b.len() as u64 > page.max_job_bytes {
        return Err(format!(
            "{} bytes: over the profile's {} byte limit",
            b.len(),
            page.max_job_bytes
        ));
    }
    if !b.starts_with(EJL_PREAMBLE) {
        return Err("doesn't start with the EJL reset".into());
    }
    // The grid fits the largest paper; ESC ( C / ESC ( S pick the job's,
    // which must be exactly one of the profile's.
    let max_w = prof
        .papers()
        .iter()
        .map(|q| q.width)
        .max()
        .unwrap_or(page.width);
    let max_l = prof
        .papers()
        .iter()
        .map(|q| q.length)
        .max()
        .unwrap_or(page.length);
    let (w, hgt) = (
        max_w,
        max_l + head.offsets.iter().max().copied().unwrap_or(0) + 400,
    );
    let mut paper: Option<&PaperSize> = None;
    let mut planes: [Vec<u8>; 4] = std::array::from_fn(|_| vec![0u8; (w * hgt) as usize]);
    let mut sum = Summary {
        bytes: b.len(),
        pages: 0,
        passes: 0,
        bands: 0,
        feeds: Vec::new(),
        ink: [None; 4],
        levels: [[0; 3]; 4],
        commands: Vec::new(),
        cut_points: Vec::new(),
        end_at: b.len(),
    };
    let push = |s: String, sum: &mut Summary| {
        if let Some(last) = sum.commands.last_mut() {
            let base = last.split(" ×").next().unwrap_or("").to_string();
            if base == s {
                let n: usize = last
                    .split(" ×")
                    .nth(1)
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(1);
                *last = format!("{s} ×{}", n + 1);
                return;
            }
        }
        sum.commands.push(s);
    };
    let (mut i, mut y, mut x) = (0usize, 0i64, 0u32);
    let mut graphics = false;
    let mut ended = false;
    let mut last_pass_y: Option<i64> = None;
    let need = |i: usize, n: usize| -> Result<(), String> {
        if i + n > b.len() {
            Err(format!("command at byte {i} runs past the end"))
        } else {
            Ok(())
        }
    };
    while i < b.len() {
        if ended {
            return Err(format!("data after the job end, at byte {i}"));
        }
        let c = b[i];
        if b[i..].starts_with(EJL_PREAMBLE) {
            push("EJL".into(), &mut sum);
            i += EJL_PREAMBLE.len();
            continue;
        }
        match c {
            0x1b => {
                need(i, 2)?;
                match b[i + 1] {
                    b'@' => {
                        push("ESC @".into(), &mut sum);
                        i += 2;
                    }
                    b'(' => {
                        need(i, 5)?;
                        let op = b[i + 2];
                        let n = u16::from_le_bytes([b[i + 3], b[i + 4]]) as usize;
                        need(i + 5, n)?;
                        let d = &b[i + 5..i + 5 + n];
                        if op == b'v' && sum.pages == 0 {
                            sum.cut_points.push(i);
                        }
                        i += 5 + n;
                        match op {
                            b'R' => {
                                if d != b"\x00REMOTE1" {
                                    return Err("unknown remote-mode header".into());
                                }
                                // Two-letter commands until ESC 00 00 00.
                                loop {
                                    need(i, 4)?;
                                    if b[i..i + 4] == [0x1b, 0, 0, 0] {
                                        i += 4;
                                        break;
                                    }
                                    let name = &b[i..i + 2];
                                    if !name.iter().all(|c| c.is_ascii_uppercase()) {
                                        return Err(format!("bad remote command at byte {i}"));
                                    }
                                    let m = u16::from_le_bytes([b[i + 2], b[i + 3]]) as usize;
                                    need(i + 4, m)?;
                                    let nm = String::from_utf8_lossy(name).to_string();
                                    if nm == "JE" {
                                        ended = true;
                                    }
                                    push(format!("RM {nm}"), &mut sum);
                                    i += 4 + m;
                                }
                                continue;
                            }
                            b'U' => {
                                if d != [4, 4, 4, 0xa0, 0x05] {
                                    return Err(format!("ESC ( U {d:02x?}: only 1/360 in units"));
                                }
                            }
                            b'D' => {
                                if d != [0x40, 0x38, 0x50, 0x28] {
                                    return Err(format!(
                                        "ESC ( D {d:02x?}: only 1/180 nozzles, 1/360 dots"
                                    ));
                                }
                            }
                            b'G' => graphics = true,
                            b'C' => {
                                let len = if n == 4 { le32(d) as u32 } else { 0 };
                                paper = prof.papers().iter().find(|q| q.length == len);
                                if paper.is_none() {
                                    return Err(
                                        "ESC ( C: page length isn't one of the profile's papers"
                                            .into(),
                                    );
                                }
                            }
                            b'c' => {
                                let q = paper.ok_or("ESC ( c before the page length")?;
                                if n != 8 || le32(d) != q.top || le32(&d[4..]) != q.bottom {
                                    return Err(format!(
                                        "ESC ( c: page format isn't the {}'s",
                                        q.name
                                    ));
                                }
                            }
                            b'S' => {
                                let q = paper.ok_or("ESC ( S before the page length")?;
                                if n != 8
                                    || le32(d) as u32 != q.width
                                    || le32(&d[4..]) as u32 != q.length
                                {
                                    return Err(format!(
                                        "ESC ( S: paper size isn't the {}'s",
                                        q.name
                                    ));
                                }
                            }
                            b'v' => {
                                if n != 4 {
                                    return Err("ESC ( v: bad length".into());
                                }
                                let dy = le32(d);
                                if dy <= 0 {
                                    return Err(format!(
                                        "ESC ( v {dy}: the paper only feeds forward"
                                    ));
                                }
                                y += dy as i64;
                                let bottom = paper.ok_or("a feed before the page size")?.bottom;
                                if y > bottom as i64 {
                                    return Err(format!("feed to row {y}: past the page bottom"));
                                }
                                if last_pass_y.is_some() {
                                    sum.feeds.push(dy);
                                }
                            }
                            b'$' => {
                                if n != 4 {
                                    return Err("ESC ( $: bad length".into());
                                }
                                x = le32(d) as u32;
                                if x >= paper.ok_or("a band before the page size")?.width {
                                    return Err(format!("ESC ( $ {x}: past the paper width"));
                                }
                            }
                            b'A' | b'i' | b'K' | b'm' | b'e' | b'd' => {}
                            _ => return Err(format!("unknown command ESC ( {}", op as char)),
                        }
                        // ESC ( $ is listed with its band.
                        if op != b'$' {
                            let name = match op {
                                b'v' => "ESC ( v".to_string(),
                                b'd' => format!("ESC ( d ({n} bytes)"),
                                _ => format!("ESC ( {} {:02x?}", op as char, &d[..d.len().min(8)]),
                            };
                            push(name, &mut sum);
                        }
                    }
                    b'U' => {
                        need(i, 3)?;
                        push(format!("ESC U {}", b[i + 2]), &mut sum);
                        i += 3;
                    }
                    b'i' => {
                        need(i, 9)?;
                        if !graphics {
                            return Err("ESC i before graphics mode".into());
                        }
                        let (r, comp, bits) = (b[i + 2], b[i + 3], b[i + 4]);
                        let nb = u16::from_le_bytes([b[i + 5], b[i + 6]]) as usize;
                        let m = u16::from_le_bytes([b[i + 7], b[i + 8]]) as usize;
                        let ch = head
                            .codes
                            .iter()
                            .position(|&c| c == r)
                            .ok_or(format!("ESC i color {r}: not on this head"))?;
                        if comp != 1 || bits != 2 || m != head.nozzles as usize {
                            return Err(format!(
                                "ESC i: compression {comp}, {bits} bits, {m} lines (want 1, 2, {})",
                                head.nozzles
                            ));
                        }
                        let pw = paper.ok_or("a band before the page size")?.width;
                        if x as usize + nb * 4 > pw as usize {
                            return Err(format!(
                                "band at {x}, {} dots: past the paper width",
                                nb * 4
                            ));
                        }
                        let (raw, used) = unpackbits(&b[i + 9..], nb * m)?;
                        i += 9 + used;
                        need(i, 1)?;
                        if b[i] != b'\r' {
                            return Err(format!("no CR after the band at byte {i}"));
                        }
                        i += 1;
                        if last_pass_y != Some(y) {
                            sum.passes += 1;
                            last_pass_y = Some(y);
                        }
                        sum.bands += 1;
                        let off = head.offsets[ch] as i64;
                        for k in 0..m {
                            let row = y + head.nozzle_pitch as i64 * k as i64 - off;
                            for (bi, &byte) in raw[k * nb..(k + 1) * nb].iter().enumerate() {
                                if byte == 0 {
                                    continue;
                                }
                                if row < 0 || row >= hgt as i64 {
                                    return Err(format!("ink on raw row {row}: off the page"));
                                }
                                for s in 0..4 {
                                    let v = (byte >> (6 - 2 * s)) & 3;
                                    if v == 0 {
                                        continue;
                                    }
                                    let col = x + (bi * 4 + s) as u32;
                                    let at = (row as u32 * w + col) as usize;
                                    if planes[ch][at] != 0 {
                                        return Err(format!("dot printed twice at {col}, {row}"));
                                    }
                                    planes[ch][at] = v;
                                    sum.levels[ch][v as usize - 1] += 1;
                                    let r = row as u32;
                                    sum.ink[ch] = Some(match sum.ink[ch] {
                                        None => (col, r, col, r),
                                        Some((a, bb, c, d)) => {
                                            (a.min(col), bb.min(r), c.max(col), d.max(r))
                                        }
                                    });
                                }
                            }
                        }
                        push("ESC ( $ + ESC i + CR".into(), &mut sum);
                    }
                    other => return Err(format!("unknown command ESC {other:#04x} at byte {i}")),
                }
            }
            0x0c => {
                if sum.pages == 0 {
                    sum.end_at = i;
                }
                sum.pages += 1;
                push("FF".into(), &mut sum);
                i += 1;
            }
            0x0d => {
                push("CR".into(), &mut sum);
                i += 1;
            }
            _ => return Err(format!("unexpected byte {c:#04x} at {i}")),
        }
    }
    if sum.pages != 1 {
        return Err(format!(
            "{} pages: a job must be exactly one page",
            sum.pages
        ));
    }
    if !ended {
        return Err("no job end (JE)".into());
    }
    if sum.bands == 0 {
        return Err("nothing printed".into());
    }
    Ok((
        sum,
        Decoded {
            width: w,
            height: hgt,
            planes,
        },
    ))
}

// ── status ─────────────────────────────────────────────────────────────

/// A `@BDC ST2` status block, as far as it's read.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct St2 {
    /// Field 01: 4 idle, 3 printing (others not seen yet).
    pub status: Option<u8>,
    /// Field 0F: (entry id, level %) per ink.
    pub inks: Vec<(u8, u8)>,
    /// Field 19: the job id while printing.
    pub job: Option<Vec<u8>>,
    /// Field 40: the serial number.
    pub serial: Option<String>,
}

impl St2 {
    pub fn printing(&self) -> bool {
        self.status == Some(3)
    }
    pub fn idle(&self) -> bool {
        self.status == Some(4)
    }
}

/// Read a status block (`@BDC ST2\r\n`, a 2-byte length, then fields of
/// id, length, data).
pub fn parse_st2(b: &[u8]) -> Option<St2> {
    let rest = b.strip_prefix(b"@BDC ST2\r\n")?;
    let n = u16::from_le_bytes([*rest.first()?, *rest.get(1)?]) as usize;
    let body = rest.get(2..2 + n.min(rest.len() - 2))?;
    let mut st = St2::default();
    let mut i = 0;
    while i + 2 <= body.len() {
        let (id, len) = (body[i], body[i + 1] as usize);
        let Some(d) = body.get(i + 2..i + 2 + len) else {
            break;
        };
        match id {
            0x01 if len >= 1 => st.status = Some(d[0]),
            0x0f if len >= 1 => {
                st.inks = d[1..]
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .map(|e| (e[0], e[2]))
                    .collect();
            }
            0x19 if len >= 1 && d[0] == 1 => st.job = Some(d[1..].to_vec()),
            0x40 => st.serial = Some(String::from_utf8_lossy(d).to_string()),
            _ => {}
        }
        i += 2 + len;
    }
    Some(st)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job::{JOB_HEADER_LEN, JobHeader};

    fn prof() -> EscpProfile {
        check_profile(ET2800).unwrap()
    }

    /// A layer-A job: K C M Y W, 2 bits, 360 × 360, filled by `f(ch, x, y)`.
    pub(crate) fn layer_a(w: u32, h: u32, f: impl Fn(usize, u32, u32) -> u8) -> Vec<u8> {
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
                    let v = f(ch, x, y) & 3;
                    out[start + (x / 4) as usize] |= v << (6 - 2 * (x % 4));
                }
            }
        }
        out
    }

    fn info() -> JobInfo {
        JobInfo {
            time: (2026, 12, 29, 12, 0, 0),
            id: *b"OPENDTF001",
        }
    }

    #[test]
    fn the_profile_checks() {
        let p = prof();
        assert_eq!(p.usb, (0x04b8, 0x1187));
        assert_eq!(p.head().offsets, [0, 0, 120, 240]);
        assert_eq!(p.status, Status::Alpha);
        // The first print's measurements (2026-12-29).
        assert_eq!((p.page().top_offset, p.page().left_offset), (96, 65));
        assert!(check_profile(&ET2800.replace("dpi = 360", "dpi = 720")).is_err());
        assert!(check_profile(&ET2800.replace("epson-escp", "system")).is_err());
    }

    /// The tone curves fitted to Epson's driver (2026-12-29 scans) load as
    /// tables: 0 stays 0, tones never fall, and a broken curve is refused.
    #[test]
    fn the_tone_curves_load_and_are_checked() {
        let p = prof();
        let c = p.file.color.as_ref().unwrap();
        for ch in 0..4 {
            let t = c.table(ch);
            assert_eq!(t[0], 0);
            assert!(t.windows(2).all(|w| w[1] >= w[0]), "channel {ch}");
        }
        // K reaches full black; C at 100 % is Epson's light cyan.
        assert_eq!(c.table(0)[255], 255);
        assert!(c.table(1)[255] < 80);
        let bad = ET2800.replace(
            "curve_k = [[0.00, 0.000], [0.05, 0.010]",
            "curve_k = [[0.00, 0.000], [0.05, 0.900]",
        );
        assert!(check_profile(&bad).is_err());
    }

    /// The 3D conversion loads and is checked: 9³ nodes within the ink
    /// limit, pure black is full K and white no ink.
    #[test]
    fn the_lut_loads_and_is_checked() {
        let p = prof();
        let c = p.file.color.as_ref().unwrap();
        assert_eq!(c.lut_size, Some(9));
        assert_eq!(c.lut.as_ref().unwrap().len(), 729);
        let gk = c.gray_k.as_ref().unwrap();
        assert_eq!((gk[0], gk[255]), (255, 0));
        // Black text stays K only; mid grays get a touch of C.
        let cm = c.gray_cm.as_ref().unwrap();
        assert_eq!(cm[0], [0, 0]);
        assert!(cm[128][0] > 0 && cm[128][0] <= 26);
        assert!(check_profile(&ET2800.replace("gray_cm = [[0, 0]", "gray_cm = [[5, 0]")).is_err());
        // A size that doesn't match the nodes, or a gray table that rises.
        assert!(check_profile(&ET2800.replace("lut_size = 9", "lut_size = 8")).is_err());
        assert!(check_profile(&ET2800.replace("gray_k = [255,", "gray_k = [254, 255,")).is_err());
    }

    #[test]
    fn packbits_round_trips() {
        for src in [
            vec![],
            vec![0u8; 300],
            (0..=255u8).collect::<Vec<_>>(),
            vec![1, 1, 2, 2, 2, 3, 4, 4, 4, 4, 5],
        ] {
            let mut c = Vec::new();
            packbits(&src, &mut c);
            assert_eq!(unpackbits(&c, src.len()).unwrap(), (src.clone(), c.len()));
        }
    }

    /// Every dot of every channel comes back where it was placed (after the
    /// head offsets), each printed once, in one page that the checker takes.
    #[test]
    fn encode_then_check_gives_the_same_dots() {
        let p = prof();
        let (w, h) = (200, 150);
        let f = |ch: usize, x: u32, y: u32| ((x * 7 + y * 3 + ch as u32 * 5) % 5).min(3) as u8;
        let bytes = layer_a(w, h, f);
        let job = Job::parse(&bytes).unwrap();
        let out = encode(&job, Placement { x: 360, y: 360 }, &info(), &p).unwrap();
        let (s, d) = check(&out, &p).unwrap();
        assert_eq!(s.pages, 1);
        let top = 360 + p.page().top_offset;
        for ch in 0..4 {
            for y in 0..h {
                for x in 0..w {
                    let left = 360 - p.page().left_offset;
                    let got = d.planes[ch][((top + y) * d.width + left + x) as usize];
                    assert_eq!(got, f(ch, x, y), "ch {ch} at {x}, {y}");
                }
            }
        }
        assert_eq!(
            s.feeds.iter().filter(|&&f| f != 3 && f != 113).count(),
            0,
            "{:?}",
            s.feeds
        );
    }

    /// A4 beside Letter: the encoder writes the chosen paper's page
    /// commands, the checker takes exactly the profile's sizes and refuses
    /// a page that mixes them or isn't one of them.
    #[test]
    fn a4_encodes_and_checks_and_odd_sizes_are_refused() {
        let p = prof();
        assert_eq!(
            p.papers().iter().map(|q| q.id.as_str()).collect::<Vec<_>>(),
            ["letter", "a4"]
        );
        assert_eq!(p.paper().id, "letter", "Letter is the default");
        let a4 = p.with_paper("a4").unwrap();
        assert_eq!((a4.page().width, a4.page().length), (2976, 4209));
        assert_eq!((a4.page().top, a4.page().bottom), (-358, 4209 + 198));
        assert!(p.with_paper("legal").is_none());
        let la = layer_a(100, 80, |_, _, _| 2);
        let job = Job::parse(&la).unwrap();
        let out = encode(&job, Placement { x: 360, y: 4000 }, &info(), &a4).unwrap();
        let find = |b: &[u8], op: u8| {
            let i = b.windows(3).position(|w| w == [0x1b, b'(', op]).unwrap();
            let n = u16::from_le_bytes([b[i + 3], b[i + 4]]) as usize;
            b[i + 5..i + 5 + n].to_vec()
        };
        assert_eq!(find(&out, b'C'), 4209u32.to_le_bytes());
        let mut s = 2976u32.to_le_bytes().to_vec();
        s.extend_from_slice(&4209u32.to_le_bytes());
        assert_eq!(find(&out, b'S'), s);
        // The checker takes it with either paper chosen (it reads the job's).
        assert_eq!(check(&out, &a4).unwrap().0.pages, 1);
        assert_eq!(check(&out, &p).unwrap().0.pages, 1);
        // Row 4000 is past Letter's end: refused there.
        assert!(encode(&job, Placement { x: 360, y: 4000 }, &info(), &p).is_err());
        // A page length that isn't a profile paper, or A4 length with
        // Letter's width: refused.
        let swap = |b: &[u8], op: u8, from: &[u8], to: &[u8]| {
            let mut v = b.to_vec();
            let i = v.windows(3).position(|w| w == [0x1b, b'(', op]).unwrap() + 5;
            assert_eq!(&v[i..i + from.len()], from);
            v[i..i + to.len()].copy_from_slice(to);
            v
        };
        let odd = swap(&out, b'C', &4209u32.to_le_bytes(), &5040u32.to_le_bytes());
        assert!(check(&odd, &p).unwrap_err().contains("papers"));
        let mixed = swap(&out, b'S', &2976u32.to_le_bytes(), &3060u32.to_le_bytes());
        assert!(check(&mixed, &p).unwrap_err().contains("A4"));
        // A profile with no paper or a repeated id is refused.
        assert!(check_profile(&ET2800.replace("id = \"a4\"", "id = \"letter\"")).is_err());
    }

    #[test]
    fn the_checker_refuses_broken_or_oversized_jobs() {
        let p = prof();
        let bytes = layer_a(40, 40, |_, _, _| 3);
        let job = Job::parse(&bytes).unwrap();
        let good = encode(&job, Placement { x: 360, y: 360 }, &info(), &p).unwrap();
        assert!(check(&good, &p).is_ok());
        // No preamble, two pages, cut short, raw image bytes.
        assert!(check(&good[4..], &p).is_err());
        let ff = good.iter().rposition(|&b| b == 0x0c).unwrap();
        let mut two = good.clone();
        two.insert(ff, 0x0c);
        assert!(check(&two, &p).unwrap_err().contains("pages"));
        assert!(check(&good[..good.len() - 10], &p).is_err());
        assert!(check(b"\x89PNG\r\n\x1a\n....", &p).is_err());
        // Over the size limit.
        let small =
            check_profile(&ET2800.replace("max_job_bytes = 16777216", "max_job_bytes = 1000"))
                .unwrap();
        assert!(check(&good, &small).unwrap_err().contains("limit"));
        // A design that doesn't fit the page, or starts inside the printer's
        // left margin, isn't encoded.
        assert!(encode(&job, Placement { x: 3050, y: 0 }, &info(), &p).is_err());
        assert!(encode(&job, Placement { x: 30, y: 360 }, &info(), &p).is_err());
    }

    #[test]
    fn st2_status_reads() {
        let mut b = b"@BDC ST2\r\n".to_vec();
        let body = [
            0x01, 0x01, 0x03, 0x0f, 0x0d, 0x03, 0x01, 0x00, 0x48, 0x05, 0x03, 0x56, 0x04, 0x02,
            0x56, 0x03, 0x01, 0x57, 0x40, 0x03, b'A', b'B', b'C',
        ];
        b.extend_from_slice(&(body.len() as u16).to_le_bytes());
        b.extend_from_slice(&body);
        let s = parse_st2(&b).unwrap();
        assert!(s.printing());
        assert_eq!(s.inks, vec![(1, 0x48), (5, 0x56), (4, 0x56), (3, 0x57)]);
        assert_eq!(s.serial.as_deref(), Some("ABC"));
        assert!(parse_st2(b"garbage").is_none());
    }
}
