//! Printhead geometry and pass planning.
//!
//! Numbers here come from public Epson XP600 information and must be checked
//! against the machine (see docs/hardware.md). The wire order of channels is
//! a protocol question and is deliberately left out of this crate.

/// Ink a nozzle row carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Ink {
    Cyan,
    Magenta,
    Yellow,
    Black,
    White,
}

/// Static description of a printhead.
#[derive(Debug, Clone)]
pub struct HeadGeometry {
    pub name: &'static str,
    pub rows: usize,
    pub nozzles_per_row: usize,
    /// Nozzle pitch along the paper-feed axis, nozzles per inch.
    pub row_npi: u32,
}

/// Epson XP600 (DX11): 6 rows × 180 nozzles at 180 npi. (verify)
pub const XP600: HeadGeometry = HeadGeometry {
    name: "Epson XP600",
    rows: 6,
    nozzles_per_row: 180,
    row_npi: 180,
};

/// Which ink each head row carries on this machine.
#[derive(Debug, Clone)]
pub struct ChannelMap(pub Vec<Ink>);

impl ChannelMap {
    /// Common single-head DTF layout: C M Y K W W. (verify on the M1630)
    pub fn dtf_cmykww() -> Self {
        use Ink::*;
        Self(vec![Cyan, Magenta, Yellow, Black, White, White])
    }

    pub fn rows_for(&self, ink: Ink) -> impl Iterator<Item = usize> + '_ {
        self.0
            .iter()
            .enumerate()
            .filter(move |(_, i)| **i == ink)
            .map(|(r, _)| r)
    }
}

/// A print mode: target resolution and how many passes build each line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrintMode {
    pub dpi_x: u32,
    pub dpi_y: u32,
    pub passes: u32,
}

impl PrintMode {
    /// Number of interleaved feed positions needed to reach `dpi_y` from
    /// the head's native row pitch (e.g. 1440 / 180 = 8).
    pub fn y_interleave(&self, head: &HeadGeometry) -> Option<u32> {
        self.dpi_y
            .is_multiple_of(head.row_npi)
            .then(|| self.dpi_y / head.row_npi)
    }

    /// Paper advance per pass in output pixel rows (simple uniform weave).
    /// Real weave tables are a phase 4 deliverable; this is only the baseline.
    pub fn feed_rows_per_pass(&self, head: &HeadGeometry) -> Option<u32> {
        let interleave = self.y_interleave(head)?;
        let band_rows = head.nozzles_per_row as u32 * interleave;
        band_rows
            .is_multiple_of(self.passes)
            .then(|| band_rows / self.passes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xp600_nozzle_count() {
        assert_eq!(XP600.rows * XP600.nozzles_per_row, 1080);
    }

    #[test]
    fn white_uses_two_rows() {
        let map = ChannelMap::dtf_cmykww();
        assert_eq!(map.rows_for(Ink::White).collect::<Vec<_>>(), vec![4, 5]);
    }

    #[test]
    fn interleave_and_feed() {
        let m = PrintMode {
            dpi_x: 720,
            dpi_y: 1440,
            passes: 8,
        };
        assert_eq!(m.y_interleave(&XP600), Some(8));
        assert_eq!(m.feed_rows_per_pass(&XP600), Some(180));
        let bad = PrintMode {
            dpi_x: 720,
            dpi_y: 1000,
            passes: 4,
        };
        assert_eq!(bad.y_interleave(&XP600), None);
    }
}
