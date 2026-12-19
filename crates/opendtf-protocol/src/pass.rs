//! One print pass: buffer layout and the register values that arm it.
//!
//! Source: `tools/pass_analysis/PASS_SPEC.md` (capture 005; every formula here
//! matches 99/99 vendor passes unless noted). The board fires the buffer by
//! itself, column by column against the carriage encoder, while the carriage
//! crosses the fire window. The host only uploads data, arms and moves.

use crate::motion::{Direction, Profile};

/// Columns of head travel between the first (K) and last (Wb) head row.
pub const SPAN: u32 = 562;
/// Horizontal offset of each head row, in columns: K C M Wa Y Wb.
pub const ROW_OFFSET: [u32; 6] = [0, 64, 249, 498, 313, 562];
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

/// Drop size: the two nozzle planes of the XP600 (value 2 = small, 3 = large).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drop {
    Small,
    Large,
}

/// Print-move profile (table 1600, divider 16 058 228; all 99 passes).
pub const PROFILE_PRINT: Profile = Profile {
    table_len: 1600,
    divider: 16_058_228,
};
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
    /// Print start margin in encoder counts ([`DEFAULT_ORIGIN`] = 105 mm).
    pub origin: i32,
}

impl Pass {
    /// Buffer width in columns (`0x4134`): `X1 − X0 + 563`.
    pub fn columns(&self) -> u32 {
        self.x1 - self.x0 + SPAN + 1
    }

    /// Encoder count where firing starts (`0x4130`).
    pub fn fire_start(&self) -> i32 {
        match self.direction {
            Direction::Away => self.x0 as i32 + self.origin,
            // 574 = SPAN + 1 + the 11-count bidirectional offset (99/99 passes).
            Direction::Toward => self.x1 as i32 + self.origin + 574,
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
            Direction::Away => self.fire_start() - OVERRUN,
            Direction::Toward => self.fire_start() + OVERRUN,
        }
    }

    /// Where the print move ends (run-out point).
    pub fn run_out(&self) -> i32 {
        match self.direction {
            Direction::Away => self.fire_end() + OVERRUN,
            Direction::Toward => self.fire_end() - OVERRUN,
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
        let o = ROW_OFFSET[r as usize];
        match self.direction {
            Direction::Away => x - self.x0 + o,
            Direction::Toward => self.x1 - x + SPAN - o,
        }
    }

    pub fn empty_buffer(&self) -> Vec<u8> {
        vec![0; self.columns() as usize * COLUMN_BYTES]
    }

    /// Fire nozzle `q` of head row `r` at image column `x`.
    pub fn set_dot(&self, buf: &mut [u8], x: u32, r: HeadRow, q: u32, drop: Drop) {
        let col = self.column_of(x, r);
        // Plane 0 (q) carries value bit 1, plane 1 (q + 180) value bit 0;
        // small = 2 = plane 0 only, large = 3 = both.
        let planes: &[u32] = match drop {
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

    #[test]
    fn spec_example_single_dot_homeward() {
        // PASS_SPEC §8: X0 0, X1 21 → W 584, fire start 3571, pre-roll 4421, run-out 2137.
        let p = Pass {
            x0: 0,
            x1: 21,
            direction: Direction::Toward,
            origin: DEFAULT_ORIGIN,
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
}
