//! Print modes: the resolution along the film and the weave's passes.
//!
//! Two-drop (ML, VSD 2) modes only: 720 × 1080 in 6 passes (the pattern
//! Wellprint prints the original M1630 with, ben-r4) and 720 × 1440 in 8
//! passes (the M1630 Pro's, every capture). Columns are always 720 dpi.

/// One print mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PrintMode {
    /// Rows per inch along the film.
    pub dpi_y: u32,
    /// Passes of the weave (one per row phase between two nozzles).
    pub passes: u32,
    /// Drop sizes the color uses: 2 (small and large, VSD 2) or 3 (adds the
    /// 2.5 pl drop, VSD 1: Colorbox's SML, capture 019). White is unchanged.
    pub drops: u8,
}

/// 720 × 1080 dpi, 6 passes.
pub const ML_720X1080: PrintMode = PrintMode {
    dpi_y: 1080,
    passes: 6,
    drops: 2,
};
/// 720 × 1080 dpi, 6 passes, three drop sizes (Colorbox SML720x1080).
pub const SML_720X1080: PrintMode = PrintMode {
    dpi_y: 1080,
    passes: 6,
    drops: 3,
};
/// 720 × 1440 dpi, 8 passes (the M1630 Pro's default).
pub const ML_720X1440: PrintMode = PrintMode {
    dpi_y: 1440,
    passes: 8,
    drops: 2,
};

/// Every mode OpenDTF can print.
pub const ALL: [PrintMode; 2] = [ML_720X1080, ML_720X1440];

impl Default for PrintMode {
    fn default() -> Self {
        ML_720X1440
    }
}

impl PrintMode {
    pub const DPI_X: u32 = 720;

    /// `"720x1080"` or `"720x1440"`.
    pub fn parse(s: &str) -> Option<Self> {
        ALL.into_iter().find(|m| m.key() == s.trim())
    }

    /// The stable key (`"720x1440"`).
    pub fn key(self) -> &'static str {
        match self.dpi_y {
            1080 => "720x1080",
            _ => "720x1440",
        }
    }

    /// How the UI shows it (`"720 × 1440"`).
    pub fn label(self) -> &'static str {
        match self.dpi_y {
            1080 => "720 × 1080",
            _ => "720 × 1440",
        }
    }

    /// The same resolution with `drops` drop sizes (2 or 3).
    pub const fn with_drops(mut self, drops: u8) -> Self {
        self.drops = if drops == 3 { 3 } else { 2 };
        self
    }

    /// The job header's VSD value: 1 with three drops, else 2.
    pub const fn vsd(self) -> u8 {
        if self.drops == 3 { 1 } else { 2 }
    }

    /// Rows between two nozzles of a head row (the nozzle pitch, 1/180 in).
    pub const fn nozzle_rows(self) -> i64 {
        (self.dpi_y / 180) as i64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_round_trip_and_the_pitch_is_one_pass_per_phase() {
        for m in ALL {
            assert_eq!(PrintMode::parse(m.key()), Some(m));
            assert_eq!(m.nozzle_rows(), m.passes as i64);
        }
        assert_eq!(PrintMode::parse("720x720"), None);
        assert_eq!(PrintMode::default(), ML_720X1440);
        assert_eq!(ML_720X1080.with_drops(3), SML_720X1080);
        assert_eq!((SML_720X1080.vsd(), ML_720X1080.vsd()), (1, 2));
        assert_eq!(PrintMode::parse("720x1080"), Some(ML_720X1080), "two drops");
    }
}
