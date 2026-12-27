//! Media: a film roll (fixed width, auto or fixed length, no length cap) or a
//! cut sheet (fixed width × height, portrait or landscape).

use opendtf_protocol::pass::margin_mm_to_origin;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaKind {
    Roll,
    Sheet,
}

/// Roll width presets (mm); the last entry is "Custom".
pub const ROLL_WIDTHS: [(&str, f32); 5] = [
    ("13 in · 330 mm", 330.2),
    ("300 mm", 300.0),
    ("24 in · 610 mm", 609.6),
    ("600 mm", 600.0),
    ("Custom", 0.0),
];

/// Sheet presets, portrait W × H in mm; the last entry is "Custom".
pub const SHEETS: [(&str, f32, f32); 7] = [
    ("A4", 210.0, 297.0),
    ("A3", 297.0, 420.0),
    ("A3+", 329.0, 483.0),
    ("Letter", 215.9, 279.4),
    ("Tabloid 11 × 17", 279.4, 431.8),
    ("13 × 19 in", 330.2, 482.6),
    ("Custom", 0.0, 0.0),
];

pub const CUSTOM_ROLL: usize = ROLL_WIDTHS.len() - 1;
pub const CUSTOM_SHEET: usize = SHEETS.len() - 1;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Media {
    pub kind: MediaKind,
    /// Roll width preset (index into [`ROLL_WIDTHS`]).
    pub roll_preset: usize,
    pub roll_custom_mm: f32,
    /// Fixed roll length; `None` = auto (fit to content).
    pub roll_length_mm: Option<f32>,
    /// Sheet preset (index into [`SHEETS`]).
    pub sheet_preset: usize,
    /// Custom sheet W × H (portrait), mm.
    pub sheet_custom: [f32; 2],
    pub landscape: bool,
}

impl Default for Media {
    fn default() -> Self {
        Self {
            kind: MediaKind::Roll,
            roll_preset: 0,
            roll_custom_mm: 330.2,
            roll_length_mm: None,
            sheet_preset: 1,
            sheet_custom: [300.0, 400.0],
            landscape: false,
        }
    }
}

impl Media {
    /// Width across the carriage, mm.
    pub fn width_mm(&self) -> f32 {
        match self.kind {
            MediaKind::Roll => match self.roll_preset {
                CUSTOM_ROLL => self.roll_custom_mm,
                i => ROLL_WIDTHS[i.min(CUSTOM_ROLL)].1,
            },
            MediaKind::Sheet => self.sheet_size()[0],
        }
    }

    /// Sheet W × H as placed (landscape swaps), mm.
    pub fn sheet_size(&self) -> [f32; 2] {
        let [w, h] = match self.sheet_preset {
            CUSTOM_SHEET => self.sheet_custom,
            i => {
                let (_, w, h) = SHEETS[i.min(CUSTOM_SHEET)];
                [w, h]
            }
        };
        if self.landscape { [h, w] } else { [w, h] }
    }

    /// The fixed length, if the media has one (sheets always do).
    pub fn fixed_length_mm(&self) -> Option<f32> {
        match self.kind {
            MediaKind::Roll => self.roll_length_mm,
            MediaKind::Sheet => Some(self.sheet_size()[1]),
        }
    }

    pub fn describe(&self) -> String {
        match self.kind {
            MediaKind::Roll => match self.roll_preset {
                CUSTOM_ROLL => "Roll · custom".into(),
                i => format!("Roll · {}", ROLL_WIDTHS[i].0),
            },
            MediaKind::Sheet => format!(
                "Sheet · {} {}",
                SHEETS[self.sheet_preset.min(CUSTOM_SHEET)].0,
                if self.landscape {
                    "landscape"
                } else {
                    "portrait"
                }
            ),
        }
    }
}

/// How far from the carriage's home end ink can land on `model`, mm: the
/// toward-home pre-roll (X1 + origin + the printer's origin offset + the
/// fire bias + its overrun, in counts at 720 dpi) must stay within the
/// carriage limit.
pub fn printable_width_mm(
    margin_mm: f32,
    max_travel: i32,
    model: opendtf_protocol::model::PrinterModel,
) -> f32 {
    let origin = margin_mm_to_origin(margin_mm as f64) + model.origin_offset();
    let max_travel = opendtf_protocol::motion::print_limits(max_travel).max_target;
    let bias = opendtf_protocol::pass::PrintSpeed::High.home_fire_bias();
    let counts = (max_travel - origin - bias - model.overrun()).max(0);
    counts as f32 / 720.0 * 25.4
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_and_orientation() {
        let mut m = Media::default();
        assert_eq!(m.width_mm(), 330.2);
        assert_eq!(m.fixed_length_mm(), None, "rolls default to auto length");
        m.kind = MediaKind::Sheet;
        m.sheet_preset = 0;
        assert_eq!(m.sheet_size(), [210.0, 297.0]);
        m.landscape = true;
        assert_eq!(m.width_mm(), 297.0);
        assert_eq!(m.fixed_length_mm(), Some(210.0));
        m.sheet_preset = CUSTOM_SHEET;
        m.sheet_custom = [100.0, 150.0];
        assert_eq!(m.sheet_size(), [150.0, 100.0]);
    }

    #[test]
    fn printable_width_is_about_eleven_point_nine_inches_at_the_default_margin() {
        use opendtf_protocol::model::PrinterModel::Pro;
        let w = printable_width_mm(105.0, opendtf_protocol::motion::PROVEN_MAX_TRAVEL, Pro) / 25.4;
        assert!((w - 11.9).abs() < 0.1, "{w}");
        assert!(printable_width_mm(50.0, 13_000, Pro) > printable_width_mm(105.0, 13_000, Pro));
        // After a 13\" travel calibration (13 786) the full 13\" fits.
        assert!(printable_width_mm(105.0, 13_786, Pro) / 25.4 >= 12.99);
        // The default travel (13 600) covers the 12.75 in the user prints in Colorbox.
        let d = printable_width_mm(105.0, opendtf_protocol::motion::DEFAULT_MAX_TRAVEL, Pro) / 25.4;
        assert!(d >= 12.75, "{d}");
    }

    /// The original M1630: its own overrun (1 700) and origin offset (720)
    /// shorten the width at its 92 mm print start; it matches the pass math.
    #[test]
    fn printable_width_uses_the_printers_overrun_and_origin_offset() {
        use opendtf_protocol::model::PrinterModel::{Original, Pro};
        let travel = opendtf_protocol::motion::DEFAULT_MAX_TRAVEL;
        let pro = printable_width_mm(92.0, travel, Pro);
        let orig = printable_width_mm(92.0, travel, Original);
        // 720 + (1 700 − 850) counts less = 1 570 counts ≈ 55.4 mm.
        assert!(
            ((pro - orig) - 1570.0 / 720.0 * 25.4).abs() < 0.01,
            "{pro} {orig}"
        );
        // The widest art that fits: its home-ward pre-roll lands on the limit.
        let limit = opendtf_protocol::motion::print_limits(travel).max_target;
        let cols = (orig / 25.4 * 720.0).round() as u32;
        let p = opendtf_protocol::pass::Pass {
            x0: 0,
            x1: cols,
            direction: opendtf_protocol::motion::Direction::Toward,
            origin: margin_mm_to_origin(92.0),
            speed: opendtf_protocol::pass::PrintSpeed::High,
            home_adjust: 0,
            model: Original,
        };
        assert!(
            (p.pre_roll() - limit).abs() <= 1,
            "{} vs {limit}",
            p.pre_roll()
        );
    }
}
