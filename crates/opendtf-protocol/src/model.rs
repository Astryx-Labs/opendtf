//! Printer models: which printer profile OpenDTF drives. Several printers
//! use the same controller board and look alike over USB (04b4:00f1,
//! "WLYNBSOFT / WLY" on both the M1630 Pro and the original M1630), so the
//! model is the user's choice. Everything that differs between printers is
//! data in a profile ([`crate::printers`]); this is the small, copyable handle
//! the rest of the code passes around.

use crate::motion::Profile;
use crate::printers::{self, Printer, Status};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PrinterModel {
    /// Lancelot M1630 Pro (built-in profile `m1630-pro`).
    #[default]
    Pro,
    /// The original (non-Pro) M1630 (built-in profile `m1630`).
    Original,
    /// A profile loaded from a file this session (index into
    /// [`printers::loaded_all`]); always Alpha.
    Loaded(u16),
}

impl PrinterModel {
    /// The built-in printers, in the order they're offered.
    pub const ALL: [PrinterModel; 2] = [PrinterModel::Pro, PrinterModel::Original];

    /// Every `0x401E` bit any profile may use for its pump (the off check).
    pub const ANY_PUMP_BITS: u8 = printers::ANY_PUMP_BITS;

    /// Built-in and loaded printers.
    pub fn available() -> Vec<PrinterModel> {
        let mut v = Self::ALL.to_vec();
        v.extend((0..printers::loaded_all().len()).map(|i| PrinterModel::Loaded(i as u16)));
        v
    }

    /// The profile behind this model.
    pub fn printer(self) -> &'static Printer {
        let b = printers::built_in();
        match self {
            PrinterModel::Pro => &b[0],
            PrinterModel::Original => &b[1],
            // A handle only exists for a loaded profile; fall back to the
            // safest built-in if a stale one ever turns up.
            PrinterModel::Loaded(i) => printers::loaded_at(i as usize).unwrap_or(&b[1]),
        }
    }

    /// Stable key (settings files, scenes, logs).
    pub fn key(self) -> &'static str {
        self.printer().key.as_str()
    }

    /// A built-in key, or `file:<id>` of a profile already loaded.
    pub fn from_key(s: &str) -> Option<Self> {
        Self::available().into_iter().find(|m| m.key() == s)
    }

    /// The printer's short name ("M1630 Pro ready").
    pub fn label(self) -> &'static str {
        self.printer().short_name.as_str()
    }

    pub fn status(self) -> Status {
        self.printer().status
    }

    /// Not tested by the OpenDTF team (Alpha or Beta).
    pub fn untested(self) -> bool {
        self.status() != Status::Stable
    }

    /// The status as a chip ("STABLE", "BETA", "ALPHA").
    pub fn status_tag(self) -> &'static str {
        match self.status() {
            Status::Stable => "STABLE",
            Status::Beta => "BETA",
            Status::Alpha => "ALPHA",
        }
    }

    /// `0x401E` bit that runs the cap pump. Writing `0x00` stops it on all.
    pub fn pump_bit(self) -> u8 {
        self.printer().pump.bit
    }

    /// Whether OpenDTF drives this printer's film cutter.
    pub fn has_cutter(self) -> bool {
        self.printer().cutter
    }

    /// Film between its home-side edge and the print start, mm (the
    /// profile's film guard).
    pub fn film_edge_mm(self) -> f32 {
        self.printer().film_edge_mm
    }

    /// Film the far-side guard covers, mm (the profile's).
    pub fn far_guard_mm(self) -> f32 {
        self.printer().far_guard_mm
    }

    /// Default print start from home, mm.
    pub fn default_margin_mm(self) -> f32 {
        self.printer().print_start_mm
    }

    /// Where a home-ward pass starts firing at `speed`, counts past X1 +
    /// the origin (the profile's `[carriage] home_fire_bias`).
    pub fn home_fire_bias(self, speed: crate::pass::PrintSpeed) -> i32 {
        self.printer().home_fire_bias[speed as usize]
    }

    /// Feed motor steps per nozzle (1/180 in) as `(numerator, denominator)`
    /// (the profile's `[feed] steps_per_nozzle`).
    pub fn feed(self) -> (u32, u32) {
        self.printer().feed
    }

    /// Feed motor steps per millimetre of film.
    pub fn y_steps_per_mm(self) -> f64 {
        let (n, d) = self.feed();
        n as f64 / d as f64 * 180.0 / 25.4
    }

    /// Whether OpenDTF turns the white-ink circulation on for this printer
    /// (the profile's `[pump] white_circulation`).
    pub fn white_circulation(self) -> bool {
        self.printer().pump.white_circulation
    }

    /// The station's moves and the job-start spit (the profile's
    /// `[maintenance]` and its motion moves).
    pub fn maintenance(self) -> crate::printers::Maintenance {
        self.printer().maintenance
    }

    /// 0 or 180: the job turned half a turn for this printer's frame.
    pub fn image_rotation(self) -> u32 {
        self.printer().image_rotation
    }

    /// The built-in color model used without a profile package.
    pub fn color_builtin(self) -> crate::printers::ColorBuiltin {
        self.printer().color_builtin
    }

    /// Encoder counts added to every print origin (see
    /// [`crate::printers::CarriageSection::origin_offset_counts`]).
    pub fn origin_offset(self) -> i32 {
        self.printer().origin_offset_counts
    }

    /// The print move's profile at `speed`.
    pub fn print_profile(self, speed: crate::pass::PrintSpeed) -> Profile {
        self.printer().print_profile(speed)
    }

    /// Pre-roll and run-out of a print move, in encoder counts.
    pub fn overrun(self) -> i32 {
        self.printer().overrun
    }

    /// High / Medium / Low (else one speed).
    pub fn has_speeds(self) -> bool {
        self.printer().speeds
    }

    /// The fast return move for one-way printing (else the slow profile).
    pub fn fast_return(self) -> bool {
        self.printer().fast_return
    }

    /// Whether `(table, divider)` is one of this model's print moves.
    pub fn is_print_profile(self, table: u16, divider: u32) -> bool {
        self.printer().is_print_profile(table, divider)
    }

    /// Short lines for the Connection page and the model question.
    pub fn motion_text(self) -> &'static str {
        self.printer().motion_text.as_str()
    }

    pub fn pump_text(self) -> &'static str {
        self.printer().pump_text.as_str()
    }

    pub fn cutter_text(self) -> &'static str {
        self.printer().cutter_text.as_str()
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
        assert!(m.has_cutter() && m.has_speeds() && m.fast_return());
        assert_eq!(m.overrun(), 850);
        assert_eq!(m.default_margin_mm(), 105.0);
        for s in PrintSpeed::ALL {
            assert_eq!(m.print_profile(s), s.print_profile());
        }
        assert_eq!(PrinterModel::default(), PrinterModel::Pro);
        assert!(!m.untested());
    }

    #[test]
    fn the_original_uses_its_captured_values() {
        let m = PrinterModel::Original;
        assert_eq!(m.pump_bit(), 0x08);
        assert!(!m.has_cutter() && !m.has_speeds() && !m.fast_return());
        assert_eq!(m.overrun(), 1_700);
        assert_eq!(m.default_margin_mm(), 92.0);
        let one = Profile {
            table_len: 3202,
            divider: 22_717_570,
        };
        for s in PrintSpeed::ALL {
            assert_eq!(m.print_profile(s), one);
        }
        assert!(m.is_print_profile(3202, 22_717_570));
        assert!(!m.is_print_profile(1600, 16_058_228));
        assert!(PrinterModel::Pro.is_print_profile(1600, 16_058_228));
        assert!(m.untested());
        assert_eq!(m.status_tag(), "ALPHA");
    }

    #[test]
    fn keys_round_trip() {
        for m in PrinterModel::ALL {
            assert_eq!(PrinterModel::from_key(m.key()), Some(m));
        }
        assert_eq!(PrinterModel::Pro.key(), "m1630-pro");
        assert_eq!(PrinterModel::Original.key(), "m1630");
        assert_eq!(PrinterModel::from_key("x"), None);
    }
}
