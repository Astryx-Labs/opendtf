//! One print pass: buffer layout and the register values that arm it.
//!
//! Source: `tools/pass_analysis/PASS_SPEC.md` (capture 005; every formula here
//! matches 99/99 vendor passes unless noted). The board fires the buffer by
//! itself, column by column against the carriage encoder, while the carriage
//! crosses the fire window. The host only uploads data, arms and moves.

use crate::motion::{Direction, Profile};

/// Columns of head travel between the first (K) and last (Wb) head row.
pub const SPAN: u32 = 562;
/// Horizontal offset of each head row, in columns: K C M Wa Y Wb (High).
pub const ROW_OFFSET: [u32; 6] = [0, 64, 249, 498, 313, 562];
/// Row offsets at Medium and Low: four rows sit 1–2 columns further
/// (CAPTURE011 §2.3, CAPTURE012 §1.2: every dot lands on ink with these).
pub const ROW_OFFSET_SLOW: [u32; 6] = [0, 65, 249, 499, 315, 564];

/// Colorbox's print speed (CAPTURE011, CAPTURE012). Only the move that
/// fires changes (its divider), plus the row offsets and the home-ward fire
/// start. Every other move, the feeds and the weave stay the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PrintSpeed {
    #[default]
    High,
    Medium,
    Low,
}

/// The only print-move dividers OpenDTF uses: exactly the captured ones.
pub const PRINT_DIVIDERS: [u32; 3] = [16_058_228, 23_738_412, 34_123_869];

impl PrintSpeed {
    pub const ALL: [PrintSpeed; 3] = [PrintSpeed::High, PrintSpeed::Medium, PrintSpeed::Low];

    /// Lower-case name, as used on the command line and in files.
    pub const fn name(self) -> &'static str {
        match self {
            PrintSpeed::High => "high",
            PrintSpeed::Medium => "medium",
            PrintSpeed::Low => "low",
        }
    }

    /// UI label.
    pub const fn label(self) -> &'static str {
        match self {
            PrintSpeed::High => "High",
            PrintSpeed::Medium => "Medium",
            PrintSpeed::Low => "Low",
        }
    }

    /// The profile of the move that fires (both directions). Table 1600 at
    /// every speed; the divider is one of [`PRINT_DIVIDERS`] (proven 50/50
    /// print moves per job, CAPTURE011 §2.1, CAPTURE012 check 1.3).
    pub const fn print_profile(self) -> Profile {
        Profile {
            table_len: 1600,
            divider: PRINT_DIVIDERS[self as usize],
        }
    }

    /// Head-row offsets ([`ROW_OFFSET`] at High, [`ROW_OFFSET_SLOW`] else).
    pub const fn row_offset(self) -> &'static [u32; 6] {
        match self {
            PrintSpeed::High => &ROW_OFFSET,
            PrintSpeed::Medium | PrintSpeed::Low => &ROW_OFFSET_SLOW,
        }
    }

    /// Home-ward fire start past X1 + origin: 574 / 572 / 570. High and Low are
    /// the vendor's (`0x4130` = X1 + 3550 / 3546, 25/25 passes each, CAPTURE012
    /// §1.1). The vendor's Medium, 563 (X1 + 3539), printed doubled vertical
    /// lines on our M1630 Pro; +9 (572) lined them up in a live test
    /// (2026-12-20). That puts Medium's home-minus-away offset at 10 counts,
    /// between High's 12 and Low's 8.
    pub const fn home_fire_bias(self) -> i32 {
        match self {
            PrintSpeed::High => 574,
            PrintSpeed::Medium => 572,
            PrintSpeed::Low => 570,
        }
    }

    /// The speed a print divider belongs to, if it's one of the captured ones.
    pub fn from_divider(divider: u32) -> Option<PrintSpeed> {
        PrintSpeed::ALL
            .into_iter()
            .find(|s| s.print_profile().divider == divider)
    }
}

impl std::str::FromStr for PrintSpeed {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "high" | "h" => Ok(PrintSpeed::High),
            "medium" | "med" | "m" => Ok(PrintSpeed::Medium),
            "low" | "l" => Ok(PrintSpeed::Low),
            _ => Err(format!("speed must be high, medium or low, not {s:?}")),
        }
    }
}

impl std::fmt::Display for PrintSpeed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}
/// Bytes per buffer column (45 groups × 16 bytes).
pub const COLUMN_BYTES: usize = 720;

/// Head rows (byte pair inside each 16-byte group).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeadRow {
    K = 0,
    C = 1,
    M = 2,
    WhiteA = 3,
    Y = 4,
    WhiteB = 5,
}

impl HeadRow {
    /// Nozzles used on this row: color rows use q 90..180, white rows 0..90.
    pub fn nozzles(self) -> std::ops::Range<u32> {
        match self {
            HeadRow::WhiteA | HeadRow::WhiteB => 0..90,
            _ => 90..180,
        }
    }
}

/// Drop size: the two nozzle planes of the XP600 (value 2 = small, 3 =
/// large; 1 = the smallest, 2.5 pl, which only the three-drop mode uses:
/// Colorbox's SML jobs, capture 019, plane 1 alone).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drop {
    Tiny,
    Small,
    Large,
}

/// Print-move profile at High (table 1600, divider 16 058 228; all 99
/// passes). [`PrintSpeed::print_profile`] gives every speed's.
pub const PROFILE_PRINT: Profile = PrintSpeed::High.print_profile();
/// Pre-roll before the fire window and run-out after it, in encoder counts.
pub const OVERRUN: i32 = 850;

/// Encoder count where image column 0 fires on an away pass: the print start
/// margin. 2 976 counts = 105.0 mm from the home end = Colorbox's default
/// "Margin: 105.00mm" (720 counts per inch).
pub const DEFAULT_ORIGIN: i32 = 2976;

/// Print start margin in mm -> origin in encoder counts.
pub fn margin_mm_to_origin(mm: f64) -> i32 {
    (mm / 25.4 * 720.0).round() as i32
}

/// Geometry of one pass in image columns (720 dpi), as in the raster model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pass {
    /// Leftmost image column covered by the buffer.
    pub x0: u32,
    /// Right edge (exclusive-ish, as the vendor's X1) of the image columns.
    pub x1: u32,
    pub direction: Direction,
    /// Print start margin in encoder counts ([`DEFAULT_ORIGIN`] = 105 mm),
    /// before the printer's origin offset ([`Pass::print_origin`]).
    pub origin: i32,
    /// Print speed: the print move's divider, the row offsets and the
    /// home-ward fire start.
    pub speed: PrintSpeed,
    /// Two-way alignment: encoder counts added to the home-ward fire start
    /// only (a per-speed user calibration, clamped to ±[`HOME_ADJUST_MAX`]).
    /// It moves where the home-ward pass fires, never the buffer contents.
    pub home_adjust: i32,
    /// The printer model the pass is for: its print move's profile and
    /// overrun ([`crate::model::PrinterModel`]). The job code sets it from
    /// the printer it drives ([`Pass::with_model`]).
    pub model: crate::model::PrinterModel,
}

/// The largest two-way alignment adjustment, in encoder counts (1/720 in).
pub const HOME_ADJUST_MAX: i32 = 20;

/// A two-way alignment value clamped to ±[`HOME_ADJUST_MAX`].
pub const fn clamp_home_adjust(counts: i32) -> i32 {
    if counts > HOME_ADJUST_MAX {
        HOME_ADJUST_MAX
    } else if counts < -HOME_ADJUST_MAX {
        -HOME_ADJUST_MAX
    } else {
        counts
    }
}

impl Pass {
    /// Buffer width in columns (`0x4134`): `X1 − X0 + 563`.
    pub fn columns(&self) -> u32 {
        self.x1 - self.x0 + SPAN + 1
    }

    /// The print origin in encoder counts: the print start ([`Pass::origin`])
    /// plus the printer's origin offset, so a print start lands where the
    /// vendor software's does. Both directions, and so the pre-roll and
    /// run-out every bound check uses, start from it.
    pub fn print_origin(&self) -> i32 {
        self.origin + self.model.origin_offset()
    }

    /// Encoder count where firing starts (`0x4130`).
    pub fn fire_start(&self) -> i32 {
        match self.direction {
            Direction::Away => self.x0 as i32 + self.print_origin(),
            // High: 574 = SPAN + 1 + the 11-count bidirectional offset
            // (99/99 passes); Medium 572 (live-tested; the vendor's 563 printed
            // doubled), Low 570 (CAPTURE012 §1.1).
            Direction::Toward => {
                self.x1 as i32
                    + self.print_origin()
                    + self.model.home_fire_bias(self.speed)
                    + clamp_home_adjust(self.home_adjust)
            }
        }
    }

    /// Encoder count where the window ends.
    pub fn fire_end(&self) -> i32 {
        match self.direction {
            Direction::Away => self.fire_start() + self.columns() as i32,
            Direction::Toward => self.fire_start() - self.columns() as i32,
        }
    }

    /// Where the carriage must stand before the pass (pre-roll point).
    pub fn pre_roll(&self) -> i32 {
        match self.direction {
            Direction::Away => self.fire_start() - self.model.overrun(),
            Direction::Toward => self.fire_start() + self.model.overrun(),
        }
    }

    /// Where the print move ends (run-out point).
    pub fn run_out(&self) -> i32 {
        match self.direction {
            Direction::Away => self.fire_end() + self.model.overrun(),
            Direction::Toward => self.fire_end() - self.model.overrun(),
        }
    }

    /// `0x410B` direction value: bit 4 set for away passes.
    pub fn dir_bits(&self) -> u8 {
        match self.direction {
            Direction::Away => 0x10,
            Direction::Toward => 0x00,
        }
    }

    /// Buffer column for image column `x` on head row `r`.
    pub fn column_of(&self, x: u32, r: HeadRow) -> u32 {
        let o = self.speed.row_offset()[r as usize];
        // The same table, mirrored for home-ward passes (CAPTURE012 §1.2).
        let col = match self.direction {
            Direction::Away => x - self.x0 + o,
            Direction::Toward => self.x1 - x + SPAN - o,
        };
        debug_assert!(col < self.columns(), "column {col} outside the buffer");
        col
    }

    /// The print move's profile at this pass's speed.
    pub fn print_profile(&self) -> Profile {
        self.model.print_profile(self.speed)
    }

    /// The same pass for another printer model.
    pub const fn with_model(mut self, model: crate::model::PrinterModel) -> Self {
        self.model = model;
        self
    }

    pub fn empty_buffer(&self) -> Vec<u8> {
        vec![0; self.columns() as usize * COLUMN_BYTES]
    }

    /// Fire nozzle `q` of head row `r` at image column `x`.
    pub fn set_dot(&self, buf: &mut [u8], x: u32, r: HeadRow, q: u32, drop: Drop) {
        let col = self.column_of(x, r);
        // Plane 0 (q) carries value bit 1, plane 1 (q + 180) value bit 0;
        // tiny = 1 = plane 1 only, small = 2 = plane 0 only, large = 3 = both.
        let planes: &[u32] = match drop {
            Drop::Tiny => &[q + 180],
            Drop::Small => &[q],
            Drop::Large => &[q, q + 180],
        };
        for &qq in planes {
            let s = qq >> 3;
            let b = (s + col) & 1;
            // g = s − b may be −1 (odd column, s = 0): lands in the previous
            // column's pad group, exactly as the raster model says.
            let i = col as i64 * COLUMN_BYTES as i64
                + 16 * (s as i64 - b as i64)
                + 2 * r as i64
                + b as i64;
            buf[i as usize] |= 1 << (qq & 7);
        }
    }

    /// Fire-window registers: `0x4130..33` = fire start, `0x4134..37` = columns.
    pub fn window_writes(&self) -> Vec<(u16, u8)> {
        let mut w: Vec<(u16, u8)> = (self.fire_start() as u32)
            .to_le_bytes()
            .iter()
            .enumerate()
            .map(|(i, b)| (0x4130 + i as u16, *b))
            .collect();
        w.extend(
            self.columns()
                .to_le_bytes()
                .iter()
                .enumerate()
                .map(|(i, b)| (0x4134 + i as u16, *b)),
        );
        w
    }
}

/// A solid test block on one head row: `width` image columns starting at 0,
/// every nozzle of the row (a 1/180-inch line pattern, 0.5 in tall).
pub fn test_block(width: u32, row: HeadRow, drop: Drop, direction: Direction) -> (Pass, Vec<u8>) {
    let pass = Pass {
        x0: 0,
        x1: width,
        direction,
        origin: DEFAULT_ORIGIN,
        speed: PrintSpeed::High,
        home_adjust: 0,
        model: crate::model::PrinterModel::Pro,
    };
    let mut buf = pass.empty_buffer();
    for x in 0..width {
        for q in row.nozzles() {
            pass.set_dot(&mut buf, x, row, q, drop);
        }
    }
    (pass, buf)
}

/// Diagnostic "staircase": four 12-column dashes (at 0, 120, 240, 348) on one
/// head row, each firing a different 16-nozzle group with large drops.
/// If firing follows the carriage, four dashes step diagonally 1/6 in apart;
/// if every column fires at the same place, they form one dashed line.
pub fn staircase(row: HeadRow, direction: Direction) -> (Pass, Vec<u8>) {
    let pass = Pass {
        x0: 0,
        x1: 360,
        direction,
        origin: DEFAULT_ORIGIN,
        speed: PrintSpeed::High,
        home_adjust: 0,
        model: crate::model::PrinterModel::Pro,
    };
    let mut buf = pass.empty_buffer();
    let base = row.nozzles().start;
    // Each dash: 12 columns wide, 16 nozzles tall, large drops (visible on
    // film; one column of small drops was not).
    for (i, x0) in [0u32, 120, 240, 348].into_iter().enumerate() {
        let q0 = base + 4 + 22 * i as u32;
        for x in x0..x0 + 12 {
            for q in q0..q0 + 16 {
                pass.set_dot(&mut buf, x, row, q, Drop::Large);
            }
        }
    }
    (pass, buf)
}

/// Nozzle check: one AWAY pass testing all 180 nozzles of every head row
/// (layout after the vendor's, MAINT_SPEC §3; our own bits). Blocks at
/// image x = 12 + 1051·i for Wb, Wa, Y, M, C, K. Each block: a 57-column
/// label bar (with i+1 notches so the rows can be told apart), a 10-step
/// staircase where nozzle q prints an 85-column dash at s+57+85·(q mod 10),
/// and four 1-column alignment lines. Large drops. ≈ 221 × 25 mm.
pub fn nozzle_check() -> (Pass, Vec<u8>) {
    const ORDER: [HeadRow; 6] = [
        HeadRow::WhiteB,
        HeadRow::WhiteA,
        HeadRow::Y,
        HeadRow::M,
        HeadRow::C,
        HeadRow::K,
    ];
    // W = 6880 columns like the vendor's (x1 = 6880 - 563).
    let pass = Pass {
        x0: 0,
        x1: 6880 - 563,
        direction: Direction::Away,
        origin: DEFAULT_ORIGIN,
        speed: PrintSpeed::High,
        home_adjust: 0,
        model: crate::model::PrinterModel::Pro,
    };
    let mut buf = pass.empty_buffer();
    for (i, &row) in ORDER.iter().enumerate() {
        let s = 12 + 1051 * i as u32;
        for q in 0..180u32 {
            // Label bar with i+1 notches (4 columns each) near its top.
            for x in s..s + 57 {
                let notch = q < 24 && (x - s) % 10 < 4 && (x - s) / 10 <= i as u32;
                if !notch {
                    pass.set_dot(&mut buf, x, row, q, Drop::Large);
                }
            }
            let d = s + 57 + 85 * (q % 10);
            for x in d..d + 85 {
                pass.set_dot(&mut buf, x, row, q, Drop::Large);
            }
            for x in [s + 935, s + 964, s + 993, s + 1022] {
                pass.set_dot(&mut buf, x, row, q, Drop::Large);
            }
        }
    }
    (pass, buf)
}

/// The two-way alignment test: offsets −[`ALIGN_RANGE`]..=+ALIGN_RANGE.
pub const ALIGN_RANGE: i32 = 10;
/// Columns between blocks (8 mm at 720 dpi).
const ALIGN_PITCH: u32 = 227;
/// Columns before the first block.
const ALIGN_LEFT: u32 = 40;
/// Line spacing within a block (1 mm) and each line's width (0.1 mm).
const ALIGN_LINE_GAP: u32 = 28;
const ALIGN_LINE_W: u32 = 3;
/// Nozzles that print the labels (7 per glyph row, ≈ 5 mm tall), the top
/// lines and the bottom lines (68 each, ≈ 9.6 mm).
const ALIGN_LABEL_Q: std::ops::Range<u32> = 0..35;
const ALIGN_TOP_Q: std::ops::Range<u32> = 40..108;
const ALIGN_BOTTOM_Q: std::ops::Range<u32> = 108..176;
/// Label glyph cell: columns per glyph column, nozzles per glyph row, and
/// the advance per character.
const GLYPH_COL: u32 = 6;
const GLYPH_ROW: u32 = 7;
const GLYPH_ADVANCE: u32 = 24;

/// 3×5 digits and a minus sign, rows top to bottom, bit 2 = left column.
const GLYPHS: [(char, [u8; 5]); 12] = [
    ('0', [7, 5, 5, 5, 7]),
    ('1', [2, 6, 2, 2, 7]),
    ('2', [7, 1, 7, 4, 7]),
    ('3', [7, 1, 7, 1, 7]),
    ('4', [5, 5, 7, 1, 1]),
    ('5', [7, 4, 7, 1, 7]),
    ('6', [7, 4, 7, 5, 7]),
    ('7', [7, 1, 1, 1, 1]),
    ('8', [7, 5, 7, 5, 7]),
    ('9', [7, 5, 7, 1, 7]),
    ('-', [0, 0, 7, 0, 0]),
    ('+', [0, 2, 7, 2, 0]),
];

/// A block's label, as the app shows it: "−3", "0", "+4".
pub fn align_label(v: i32) -> String {
    match v {
        0 => "0".into(),
        v if v > 0 => format!("+{v}"),
        v => format!("-{}", -v),
    }
}

/// The two-way alignment test at `speed`: two passes over the same band of
/// film with no feed between, both on the K row. The AWAY pass prints each
/// block's label and the top half of its three lines (nozzles 32–89); the
/// TOWARD pass, with `home_adjust` = the current setting `current`, prints
/// the bottom halves (nozzles 90–147), block `d` shifted `d` columns, so a
/// block prints straight where `current + d` is the right setting. Blocks
/// are labelled with that value, `current − 10` … `current + 10`, so the
/// one to pick is the one to set. ≈ 172 × 25 mm.
pub fn align_test(speed: PrintSpeed, current: i32) -> Vec<(Pass, Vec<u8>)> {
    let current = clamp_home_adjust(current);
    let blocks = (2 * ALIGN_RANGE + 1) as u32;
    // Room past the last block for its shifted lines.
    let width = ALIGN_LEFT + blocks * ALIGN_PITCH + ALIGN_RANGE as u32 + 40;
    let geometry = |direction| Pass {
        x0: 0,
        x1: width,
        direction,
        origin: DEFAULT_ORIGIN,
        speed,
        home_adjust: if direction == Direction::Toward {
            current
        } else {
            0
        },
        model: crate::model::PrinterModel::Pro,
    };
    let away = geometry(Direction::Away);
    let toward = geometry(Direction::Toward);
    let mut a = away.empty_buffer();
    let mut b = toward.empty_buffer();
    for i in 0..blocks {
        let d = i as i32 - ALIGN_RANGE;
        let s = ALIGN_LEFT + i * ALIGN_PITCH + ALIGN_RANGE as u32;
        for line in 0..3 {
            for w in 0..ALIGN_LINE_W {
                let x = s + line * ALIGN_LINE_GAP + w;
                for q in ALIGN_TOP_Q {
                    away.set_dot(&mut a, x, HeadRow::K, q, Drop::Large);
                }
                let xb = (x as i32 + d) as u32;
                for q in ALIGN_BOTTOM_Q {
                    toward.set_dot(&mut b, xb, HeadRow::K, q, Drop::Large);
                }
            }
        }
        // The label above the block: 3×5 glyphs, each cell GLYPH_COL columns
        // × GLYPH_ROW nozzles.
        let label = align_label(current + d);
        let mut gx = s;
        for ch in label.chars() {
            let Some((_, rows)) = GLYPHS.iter().find(|g| g.0 == ch) else {
                continue;
            };
            for (r, bits) in rows.iter().enumerate() {
                for c in 0..3u32 {
                    if bits & (4 >> c) == 0 {
                        continue;
                    }
                    for dx in 0..GLYPH_COL {
                        for dq in 0..GLYPH_ROW {
                            let q = ALIGN_LABEL_Q.start + r as u32 * GLYPH_ROW + dq;
                            away.set_dot(
                                &mut a,
                                gx + c * GLYPH_COL + dx,
                                HeadRow::K,
                                q,
                                Drop::Large,
                            );
                        }
                    }
                }
            }
            gx += GLYPH_ADVANCE;
        }
    }
    vec![(away, a), (toward, b)]
}

/// Head-board constants, identical in all 15 captured jobs (meaning unknown).
pub const HEAD_CONSTANTS: [(u16, u8); 18] = [
    (0x4120, 0x34),
    (0x4121, 0x62),
    (0x4124, 0x24),
    (0x4125, 0x00),
    (0x4126, 0x24),
    (0x4127, 0x00),
    (0x4150, 0x87),
    (0x4151, 0xF9),
    (0x4152, 0x23),
    (0x4153, 0xFF),
    (0x4154, 0x00),
    (0x4155, 0x52),
    (0x4156, 0x00),
    (0x4157, 0x81),
    (0x4158, 0x00),
    (0x4159, 0x53),
    (0x415A, 0x00),
    (0x415B, 0x80),
];

/// `0x4060..0x406F` = 0x7FFFFFFF × 4 (written around every pass).
pub fn limit_writes() -> Vec<(u16, u8)> {
    (0..16u16)
        .map(|i| (0x4060 + i, if i % 4 == 3 { 0x7F } else { 0xFF }))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The three drop sizes on the wire (capture 019's SML job): tiny = value
    /// 1 = plane 1 (q + 180) alone, small = plane 0 alone, large = both.
    #[test]
    fn a_tiny_drop_is_plane_one_alone() {
        let p = Pass {
            x0: 0,
            x1: 64,
            direction: Direction::Away,
            origin: DEFAULT_ORIGIN,
            speed: PrintSpeed::High,
            home_adjust: 0,
            model: crate::model::PrinterModel::Pro,
        };
        let bits = |d: Drop| {
            let mut buf = p.empty_buffer();
            p.set_dot(&mut buf, 10, HeadRow::C, 100, d);
            buf
        };
        let (t, s, l) = (bits(Drop::Tiny), bits(Drop::Small), bits(Drop::Large));
        let ones = |b: &[u8]| b.iter().map(|v| v.count_ones()).sum::<u32>();
        assert_eq!((ones(&t), ones(&s), ones(&l)), (1, 1, 2));
        // Large = tiny | small, and tiny and small never share a bit.
        assert!(t.iter().zip(&s).all(|(a, b)| a & b == 0));
        assert!(
            l.iter()
                .zip(t.iter().zip(&s))
                .all(|(l, (a, b))| *l == a | b)
        );
    }

    /// The origin offset moves both directions' fire start (and so the
    /// pre-roll and run-out every bound check uses). Both M1630s have none:
    /// Wellprint fires sheet column c at 2 608 + c for its 92 mm (ben-r5). Its
    /// home-ward pass of 8 500 columns from sheet column 720 starts at
    /// 11 836: the original's fire bias of 571.
    #[test]
    fn the_original_fires_where_wellprint_does() {
        use crate::model::PrinterModel::{Original, Pro};
        let at = |model, direction| Pass {
            x0: 100,
            x1: 2_000,
            direction,
            origin: margin_mm_to_origin(92.0),
            speed: PrintSpeed::High,
            home_adjust: 0,
            model,
        };
        assert_eq!(margin_mm_to_origin(92.0), 2_608);
        let (pa, oa) = (at(Pro, Direction::Away), at(Original, Direction::Away));
        assert_eq!(pa.fire_start(), 100 + 2_608);
        assert_eq!(oa.fire_start(), 100 + 2_608, "no offset");
        let (pt, ot) = (at(Pro, Direction::Toward), at(Original, Direction::Toward));
        // Home-ward: each printer's own fire bias (the Pro's 574 at High).
        assert_eq!(pt.fire_start(), 2_000 + 2_608 + 574);
        assert_eq!(ot.fire_start(), 2_000 + 2_608 + 571);
        // Wellprint's pass: the design's left edge 720 columns in.
        let wellprint = Pass {
            x0: 0,
            x1: 8_500 - 563,
            origin: 2_608 + 720,
            ..at(Original, Direction::Toward)
        };
        assert_eq!(wellprint.fire_start(), 11_836);
        // Pre-roll and run-out follow, with each printer's overrun.
        assert_eq!(oa.pre_roll(), oa.fire_start() - 1_700);
        assert_eq!(ot.pre_roll(), ot.fire_start() + 1_700);
        assert_eq!(oa.run_out(), oa.fire_end() + 1_700);
        assert_eq!(ot.run_out(), ot.fire_end() - 1_700);
    }

    #[test]
    fn spec_example_single_dot_homeward() {
        // PASS_SPEC §8: X0 0, X1 21 → W 584, fire start 3571, pre-roll 4421, run-out 2137.
        let p = Pass {
            x0: 0,
            x1: 21,
            direction: Direction::Toward,
            origin: DEFAULT_ORIGIN,
            speed: PrintSpeed::High,
            home_adjust: 0,
            model: crate::model::PrinterModel::Pro,
        };
        assert_eq!(p.columns(), 584);
        assert_eq!(p.fire_start(), 3571);
        assert_eq!(p.pre_roll(), 4421);
        assert_eq!(p.run_out(), 2137);
        assert_eq!(
            p.window_writes()[..4],
            [(0x4130, 0xF3), (0x4131, 0x0D), (0x4132, 0), (0x4133, 0)]
        );
        assert_eq!(p.window_writes()[4..6], [(0x4134, 0x48), (0x4135, 0x02)]);
    }

    #[test]
    fn staircase_has_four_groups() {
        let (_, buf) = staircase(HeadRow::K, Direction::Toward);
        assert_eq!(
            buf.iter().map(|b| b.count_ones()).sum::<u32>(),
            4 * 12 * 16 * 2
        );
    }

    #[test]
    fn nozzle_check_geometry() {
        let (p, buf) = nozzle_check();
        assert_eq!(p.columns(), 6880);
        assert_eq!(p.fire_start(), 2976);
        assert_eq!(p.run_out(), 2976 + 6880 + 850); // 10 706, as the vendor
        assert_eq!(buf.len(), 6880 * 720);
        assert!(buf.iter().any(|b| *b != 0));
    }

    #[test]
    fn away_formula() {
        let p = Pass {
            x0: 64,
            x1: 117,
            direction: Direction::Away,
            origin: DEFAULT_ORIGIN,
            speed: PrintSpeed::High,
            home_adjust: 0,
            model: crate::model::PrinterModel::Pro,
        };
        assert_eq!(p.fire_start(), 64 + 2976);
        assert_eq!(p.fire_end(), 64 + 2976 + (117 - 64 + 563));
    }

    #[test]
    fn dots_land_inside_the_buffer_on_the_right_row() {
        for dir in [Direction::Away, Direction::Toward] {
            let (p, buf) = test_block(360, HeadRow::K, Drop::Large, dir);
            assert_eq!(buf.len(), p.columns() as usize * 720);
            // 360 columns × 90 nozzles × 2 planes, each a distinct bit.
            let bits: u32 = buf.iter().map(|b| b.count_ones()).sum();
            assert_eq!(bits, 360 * 90 * 2);
            // Only K bytes (byte pair 0,1 of each 16-byte group) are used.
            assert!(buf.iter().enumerate().all(|(i, b)| *b == 0 || i % 16 < 2));
        }
    }

    #[test]
    fn align_test_shifts_each_block_and_labels_the_value_to_set() {
        let passes = align_test(PrintSpeed::High, -3);
        assert_eq!(passes.len(), 2);
        let (away, a) = &passes[0];
        let (toward, b) = &passes[1];
        assert_eq!(away.direction, Direction::Away);
        assert_eq!(toward.direction, Direction::Toward);
        assert_eq!(
            toward.home_adjust, -3,
            "the return pass carries the current setting"
        );
        assert_eq!(away.home_adjust, 0);
        // Only the K row prints, in both passes.
        assert!(
            a.iter()
                .chain(b.iter())
                .enumerate()
                .all(|(i, v)| *v == 0 || i % 16 < 2)
        );
        // 21 blocks × 3 lines × 3 columns × 68 nozzles × 2 planes coming back.
        let bits: u32 = b.iter().map(|v| v.count_ones()).sum();
        assert_eq!(bits, 21 * 3 * 3 * 68 * 2);
        assert_eq!(align_label(-3 - 10), "-13");
        assert_eq!(align_label(7), "+7");
        assert_eq!(align_label(0), "0");
        // Narrow enough for any printer's travel.
        assert!(away.columns() < 6880);
    }
}
