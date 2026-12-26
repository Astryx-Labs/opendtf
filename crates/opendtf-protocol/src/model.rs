//! Printer models: one profile per printer OpenDTF drives. Several printers
//! use the same controller board and look alike over USB (04b4:00f1,
//! "WLYNBSOFT / WLY" on both the M1630 Pro and the original M1630), so the
//! model is the user's choice, and everything that differs between models
//! is read from here. Adding a printer is adding a variant.
//!
//! The original M1630's values come from a USB capture of the vendor's
//! Wellprint software on a user's printer (2026-12-26): its pump bit, its
//! print-move profile and overrun. Its cutter is untested, so it stays off.

use crate::motion::Profile;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PrinterModel {
    /// Lancelot M1630 Pro: everything in OpenDTF is tested on it.
    #[default]
    Pro,
    /// The original (non-Pro) M1630 (beta).
    Original,
}

/// The original M1630's print move (both directions, every speed for now):
/// table 3202, divider 22 717 570, as Wellprint drives it.
pub const ORIGINAL_PRINT_PROFILE: Profile = Profile {
    table_len: 3202,
    divider: 22_717_570,
};

/// The original M1630's pre-roll and run-out, in encoder counts: the ramp of
/// its longer table (3202 steps ≈ 1700 counts), as Wellprint leaves.
pub const ORIGINAL_OVERRUN: i32 = 1_700;

impl PrinterModel {
    pub const ALL: [PrinterModel; 2] = [PrinterModel::Pro, PrinterModel::Original];

    /// Stable key (settings files, scenes, logs).
    pub const fn key(self) -> &'static str {
        match self {
            PrinterModel::Pro => "m1630-pro",
            PrinterModel::Original => "m1630",
        }
    }

    pub fn from_key(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.key() == s)
    }

    /// The printer's name ("M1630 Pro ready").
    pub const fn label(self) -> &'static str {
        match self {
            PrinterModel::Pro => "M1630 Pro",
            PrinterModel::Original => "M1630",
        }
    }

    /// Not fully tested by us yet.
    pub const fn beta(self) -> bool {
        matches!(self, PrinterModel::Original)
    }

    /// `0x401E` bit that runs the cap pump. Writing `0x00` stops it on both.
    pub const fn pump_bit(self) -> u8 {
        match self {
            PrinterModel::Pro => 0x02,
            PrinterModel::Original => 0x08,
        }
    }

    /// Every `0x401E` bit any model uses for its pump (the off check).
    pub const ANY_PUMP_BITS: u8 = 0x02 | 0x08;

    /// Whether OpenDTF drives this printer's film cutter.
    pub const fn has_cutter(self) -> bool {
        matches!(self, PrinterModel::Pro)
    }

    /// Default print start from home, mm (Colorbox's 105 on the Pro,
    /// Wellprint's 92 on the original).
    pub const fn default_margin_mm(self) -> f32 {
        match self {
            PrinterModel::Pro => 105.0,
            PrinterModel::Original => 92.0,
        }
    }

    /// The print move's profile at `speed`.
    pub const fn print_profile(self, speed: crate::pass::PrintSpeed) -> Profile {
        match self {
            PrinterModel::Pro => speed.print_profile(),
            PrinterModel::Original => ORIGINAL_PRINT_PROFILE,
        }
    }

    /// Pre-roll and run-out of a print move, in encoder counts.
    pub const fn overrun(self) -> i32 {
        match self {
            PrinterModel::Pro => crate::pass::OVERRUN,
            PrinterModel::Original => ORIGINAL_OVERRUN,
        }
    }

    /// One speed only for now (the original's other speeds aren't decoded).
    pub const fn has_speeds(self) -> bool {
        matches!(self, PrinterModel::Pro)
    }

    /// Whether `(table, divider)` is one of this model's print moves.
    pub fn is_print_profile(self, table: u16, divider: u32) -> bool {
        match self {
            PrinterModel::Pro => {
                table == 1600 && crate::pass::PrintSpeed::from_divider(divider).is_some()
            }
            PrinterModel::Original => {
                table == ORIGINAL_PRINT_PROFILE.table_len
                    && divider == ORIGINAL_PRINT_PROFILE.divider
            }
        }
    }

    /// Short lines for the Connection page and the model question.
    pub const fn motion_text(self) -> &'static str {
        match self {
            PrinterModel::Pro => "Pro speeds (High / Medium / Low)",
            PrinterModel::Original => "Wellprint's speed (one speed for now)",
        }
    }

    pub const fn pump_text(self) -> &'static str {
        match self {
            PrinterModel::Pro => "Pro pump",
            PrinterModel::Original => "Its own pump switch, Wellprint's timings",
        }
    }

    pub const fn cutter_text(self) -> &'static str {
        match self {
            PrinterModel::Pro => "Automatic cutter",
            PrinterModel::Original => "Off until tested (cut by hand)",
        }
    }
}

impl std::fmt::Display for PrinterModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pass::PrintSpeed;

    #[test]
    fn the_pro_keeps_its_values() {
        let m = PrinterModel::Pro;
        assert_eq!(m.pump_bit(), 0x02);
        assert!(m.has_cutter());
        assert_eq!(m.overrun(), 850);
        for s in PrintSpeed::ALL {
            assert_eq!(m.print_profile(s), s.print_profile());
        }
        assert_eq!(PrinterModel::default(), PrinterModel::Pro);
    }

    #[test]
    fn the_original_uses_its_captured_values() {
        let m = PrinterModel::Original;
        assert_eq!(m.pump_bit(), 0x08);
        assert!(!m.has_cutter());
        assert_eq!(m.overrun(), 1_700);
        assert_eq!(m.default_margin_mm(), 92.0);
        for s in PrintSpeed::ALL {
            assert_eq!(m.print_profile(s), ORIGINAL_PRINT_PROFILE);
        }
        assert!(m.is_print_profile(3202, 22_717_570));
        assert!(!m.is_print_profile(1600, 16_058_228));
        assert!(PrinterModel::Pro.is_print_profile(1600, 16_058_228));
        // The ramp fits the overrun, as on the Pro (1600 steps ≈ 850 counts).
        let ramp_counts = 3202.0 / crate::motion::X_STEPS_PER_COUNT;
        assert!(
            ramp_counts <= ORIGINAL_OVERRUN as f64 + 5.0,
            "{ramp_counts}"
        );
    }

    #[test]
    fn keys_round_trip() {
        for m in PrinterModel::ALL {
            assert_eq!(PrinterModel::from_key(m.key()), Some(m));
        }
        assert_eq!(PrinterModel::from_key("x"), None);
    }
}
